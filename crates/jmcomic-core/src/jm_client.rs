//! JM 上游 API 客户端、登录与请求签名。

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::app::AppHandle;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, KeyInit};
use aes::Aes256;
use base64::engine::general_purpose;
use base64::Engine;
use bytes::Bytes;
use eyre::{eyre, OptionExt, WrapErr};
use image::ImageFormat;
use parking_lot::RwLock;
use reqwest::cookie::Jar;
use reqwest::StatusCode;
use reqwest_middleware::ClientWithMiddleware;
use reqwest_retry::policies::ExponentialBackoff;
use reqwest_retry::{Jitter, RetryTransientMiddleware};
use serde_json::{json, Value};
use tracing::instrument;

use crate::api_failover::{ApiFailover, ApiResponse};
use crate::extensions::{AppHandleExt, EyreReportToMessage};
use crate::responses::{
    ComicInSearchRespData, GetChapterRespData, GetComicRespData, GetFavoriteRespData,
    GetUserProfileRespData, GetWeeklyInfoRespData, GetWeeklyRespData, PromoteSectionRespData,
    RedirectRespData, SearchResp, SearchRespData, ToggleFavoriteRespData,
};
use crate::types::{
    FavoriteSort, ProxyMode, RankingCategory, RankingPeriod, SearchScope, SearchSort, SearchTime,
};
use crate::utils;

/// JM 图片 CDN 的默认域名。
pub const IMAGE_DOMAIN: &str = "cdn-msp2.jmapiproxy2.cc";

/// 图片 CDN 基础地址。
///
/// 默认走内置图片域名；启用 `test-support` 特性后可以被测试改写成
/// 本地桩服务地址，这样下载链路的测试不会访问真实站点。
pub fn image_base() -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(base) = TEST_IMAGE_BASE.get().and_then(|slot| slot.read().clone()) {
        return base;
    }
    format!("https://{IMAGE_DOMAIN}")
}

/// 漫画封面在 CDN 上的地址。
pub(crate) fn cover_url(comic_id: i64) -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(base) = TEST_IMAGE_BASE.get().and_then(|slot| slot.read().clone()) {
        return format!("{base}/media/albums/{comic_id}.jpg");
    }
    format!("https://cdn-msp3.18comic.vip/media/albums/{comic_id}.jpg")
}

/// 测试辅助：把图片 CDN 指向本地桩服务；传 `None` 恢复默认域名。
#[cfg(any(test, feature = "test-support"))]
pub fn set_test_image_base(base: Option<&str>) {
    let slot = TEST_IMAGE_BASE.get_or_init(|| parking_lot::RwLock::new(None));
    *slot.write() = base.map(str::to_string);
}

/// 测试辅助：保存被改写的图片 CDN 地址。
#[cfg(any(test, feature = "test-support"))]
static TEST_IMAGE_BASE: std::sync::OnceLock<parking_lot::RwLock<Option<String>>> =
    std::sync::OnceLock::new();

/// 测试辅助：按 JM 的规则加密一段 JSON，供本地桩服务返回合法响应。
#[cfg(any(test, feature = "test-support"))]
pub fn encrypt_jm_payload(ts: u64, plaintext: &str) -> String {
    use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};

    let key = utils::md5_hex(&format!("{ts}{APP_DATA_SECRET}"));
    let mut buffer = plaintext.as_bytes().to_vec();
    let padding = 16 - buffer.len() % 16;
    buffer.extend(std::iter::repeat_n(padding as u8, padding));
    let cipher = Aes256::new(GenericArray::from_slice(key.as_bytes()));
    for chunk in buffer.as_chunks_mut::<16>().0 {
        cipher.encrypt_block(GenericArray::from_mut_slice(chunk));
    }
    general_purpose::STANDARD.encode(buffer)
}

/// 把配置里的域名转换为带协议的基础地址。
///
/// 自带协议的地址（自建 http 反代、本地桩服务）原样使用，只有裸域名才补 `https://`。
pub(crate) fn api_base(domain: &str) -> String {
    let domain = domain.trim().trim_end_matches('/');
    if domain.starts_with("http://") || domain.starts_with("https://") {
        domain.to_string()
    } else {
        format!("https://{domain}")
    }
}

/// JM App 接口的令牌签名密钥。
const APP_TOKEN_SECRET: &str = "18comicAPP";
/// JM App 内容接口的令牌签名密钥。
const APP_TOKEN_SECRET_2: &str = "18comicAPPContent";
/// JM App 数据解密密钥。
const APP_DATA_SECRET: &str = "185Hcomic3PAPP7R";
/// 模拟客户端版本号，参与接口令牌计算。
const APP_VERSION: &str = "2.0.13";

/// JM 上游接口路径枚举，统一维护各接口的相对地址。
#[derive(Debug, Clone, PartialEq)]
enum ApiPath {
    Login,
    GetUserProfile,
    Search,
    GetComic,
    GetChapter,
    GetScrambleId,
    GetFavoriteFolder,
    GetWeeklyInfo,
    GetWeekly,
    Promote,
    CategoriesFilter,
}
impl ApiPath {
    /// 返回枚举对应的上游字符串值。
    fn as_str(&self) -> &'static str {
        match self {
            // 没错，就是这么奇葩，获取用户信息也是用的/login
            // 带AVS去请求/login，就能获取用户信息，而不需要用户名密码
            // 如果AVS无效或过期，就走正常的登录流程
            ApiPath::Login | ApiPath::GetUserProfile => "/login",
            ApiPath::Search => "/search",
            ApiPath::GetComic => "/album",
            ApiPath::GetChapter => "/chapter",
            ApiPath::GetScrambleId => "/chapter_view_template",
            ApiPath::GetFavoriteFolder => "/favorite",
            ApiPath::GetWeeklyInfo => "/week",
            ApiPath::GetWeekly => "/week/filter",
            ApiPath::Promote => "/promote",
            ApiPath::CategoriesFilter => "/categories/filter",
        }
    }
}

/// 构造搜索请求的查询参数。
fn build_search_query(
    keyword: &str,
    page: i64,
    sort: SearchSort,
    scope: SearchScope,
    time: SearchTime,
) -> Value {
    json!({
        "main_tag": scope.as_i64(),
        "search_query": keyword,
        "page": page,
        "o": sort.as_str(),
        "t": time.as_str(),
    })
}

/// 构造排行榜请求的查询参数。
fn build_ranking_query(period: RankingPeriod, page: i64, category: RankingCategory) -> Value {
    json!({
        "page": page,
        "order": "",
        "c": category.as_str(),
        "o": period.order(),
    })
}

/// 把 `/promote` 的多个推荐分区合并成一页结果，同一个漫画按 id 去重。
fn build_promote_search_resp(sections: Vec<PromoteSectionRespData>) -> SearchRespData {
    let mut seen_ids = HashSet::new();
    let content = sections
        .into_iter()
        .flat_map(|section| section.content)
        .filter(|comic| seen_ids.insert(comic.id.clone()))
        .map(ComicInSearchRespData::from)
        .collect::<Vec<_>>();
    let total = content.len() as i64;

    SearchRespData {
        search_query: String::new(),
        total,
        content,
    }
}

/// JM 上游 HTTP 客户端，维护 Cookie、登录态和请求签名。
#[derive(Clone)]
pub struct JmClient {
    app: AppHandle,
    api_client: Arc<RwLock<ClientWithMiddleware>>,
    api_jar: Arc<RwLock<Arc<Jar>>>,
    api_failover: Arc<ApiFailover>,
    img_client: Arc<RwLock<ClientWithMiddleware>>,
}

impl JmClient {
    /// 创建客户端并初始化 API/图片 HTTP 栈。
    pub fn new(app: AppHandle) -> Self {
        let api_jar = Arc::new(Jar::default());
        let api_client = create_api_client(&app, &api_jar);
        let api_client = Arc::new(RwLock::new(api_client));
        let api_jar = Arc::new(RwLock::new(api_jar));

        let img_client = create_img_client(&app);
        let img_client = Arc::new(RwLock::new(img_client));

        Self {
            app,
            api_client,
            api_jar,
            api_failover: Arc::new(ApiFailover::default()),
            img_client,
        }
    }

    /// 配置变更后重建 HTTP 客户端，保留登录 Cookie。
    pub fn reload_client(&self) {
        // 代理模式等配置变化只重建客户端，沿用现有 Cookie Jar，保留 JM 登录状态。
        // 持有 Jar 读锁直到新客户端装好，避免与清除会话并发时把旧客户端写回去。
        let jar = self.api_jar.read();
        let api_client = create_api_client(&self.app, &jar);
        *self.api_client.write() = api_client;
        drop(jar);
        self.api_failover.reset();
        let img_client = create_img_client(&self.app);
        *self.img_client.write() = img_client;
    }

    /// 清除 JM 登录会话：换一个空的 Cookie Jar 并重建 API 客户端。
    ///
    /// reqwest 的 `Jar` 不支持删除单个 Cookie，所以只能整体替换。
    pub fn clear_session(&self) {
        // 持写锁完成“换 Jar + 换客户端”，与 reload_client 的读锁互斥。
        let mut jar_slot = self.api_jar.write();
        let jar = Arc::new(Jar::default());
        let api_client = create_api_client(&self.app, &jar);
        *self.api_client.write() = api_client;
        *jar_slot = jar;
        self.api_failover.reset();
    }

    /// 发送带域名故障转移的 JM 请求。
    async fn jm_request(
        &self,
        method: reqwest::Method,
        path: ApiPath,
        query: Option<serde_json::Value>,
        form: Option<serde_json::Value>,
        ts: u64,
    ) -> eyre::Result<ApiResponse> {
        let tokenparam = format!("{ts},{APP_VERSION}");
        let token = if path == ApiPath::GetScrambleId {
            utils::md5_hex(&format!("{ts}{APP_TOKEN_SECRET_2}"))
        } else {
            utils::md5_hex(&format!("{ts}{APP_TOKEN_SECRET}"))
        };

        let domains: Vec<String> = self
            .app
            .get_config()
            .read()
            .get_api_domains()
            .into_iter()
            .map(|domain| api_base(&domain))
            .collect();
        // A favorite toggle may already have taken effect even if its response was lost.
        let allow_failover =
            !(method == reqwest::Method::POST && path == ApiPath::GetFavoriteFolder);
        let api_domain = &domains[0];
        let path = path.as_str();
        let request = self
            .api_client
            .read()
            .request(method, format!("{api_domain}{path}").as_str())
            .header("token", token)
            .header("tokenparam", tokenparam)
            .header("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36");

        let request = match form {
            Some(payload) => request.query(&query).form(&payload),
            None => request.query(&query),
        };
        self.api_failover
            .send(request, &domains, allow_failover)
            .await
    }

    /// 发送 JM GET 请求。
    async fn jm_get(
        &self,
        path: ApiPath,
        query: Option<serde_json::Value>,
        ts: u64,
    ) -> eyre::Result<ApiResponse> {
        self.jm_request(reqwest::Method::GET, path, query, None, ts)
            .await
    }

    /// 发送 JM POST 请求。
    async fn jm_post(
        &self,
        path: ApiPath,
        query: Option<serde_json::Value>,
        payload: Option<serde_json::Value>,
        ts: u64,
    ) -> eyre::Result<ApiResponse> {
        self.jm_request(reqwest::Method::POST, path, query, payload, ts)
            .await
    }

    /// 使用用户名和密码登录 JM，成功后可选择记住凭据。
    #[instrument(level = "error", skip_all)]
    pub async fn login(
        &self,
        username: &str,
        password: &str,
    ) -> eyre::Result<GetUserProfileRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let form = json!({
            "username": username,
            "password": password,
        });
        // 发送登录请求
        let http_resp = self.jm_post(ApiPath::Login, None, Some(form), ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "使用账号密码登录失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("使用账号密码登录失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp.data.as_str().ok_or_eyre(format!(
            "使用账号密码登录失败，data字段不是字符串: {jm_resp:?}"
        ))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetUserProfileRespData
        let mut user_profile = serde_json::from_str::<GetUserProfileRespData>(&data).wrap_err(
            format!("将解密后的data字段解析为GetUserProfileRespData失败: {data}"),
        )?;
        user_profile.photo = format!("{}/media/users/{}", image_base(), user_profile.photo);

        Ok(user_profile)
    }

    /// 获取当前登录用户资料。
    #[instrument(level = "error", skip_all)]
    pub async fn get_user_profile(&self) -> eyre::Result<GetUserProfileRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        // 发送获取用户信息请求
        let http_resp = self
            .jm_post(ApiPath::GetUserProfile, None, None, ts)
            .await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(eyre!("获取用户信息失败，Cookie无效或已过期，请重新登录"));
        } else if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "获取用户信息失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取用户信息失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("获取用户信息失败，data字段不是字符串: {jm_resp:?}"))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetUserProfileRespData
        let mut user_profile = serde_json::from_str::<GetUserProfileRespData>(&data).wrap_err(
            format!("将解密后的data字段解析为GetUserProfileRespData失败: {data}"),
        )?;
        user_profile.photo = format!("{}/media/users/{}", image_base(), user_profile.photo);

        Ok(user_profile)
    }

    /// 按关键词、范围、排序和时间搜索漫画。
    #[instrument(
        level = "error",
        skip_all,
        fields(keyword = keyword, page = page, sort = ?sort)
    )]
    /// 按关键词和筛选条件搜索漫画。
    pub async fn search(
        &self,
        keyword: &str,
        page: i64,
        sort: SearchSort,
        scope: SearchScope,
        time: SearchTime,
    ) -> eyre::Result<SearchResp> {
        // 服务端的 /search 在关键词为空时已不再返回列表，改为展示 /promote 的推荐内容
        if keyword.trim().is_empty() {
            let resp_data = self.get_promote_search_resp().await?;
            return Ok(SearchResp::SearchRespData(resp_data));
        }
        let query = build_search_query(keyword, page, sort, scope, time);
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        // 发送搜索请求
        let http_resp = self.jm_get(ApiPath::Search, Some(query), ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!("搜索失败，预料之外的状态码({status}): {body}"));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("搜索失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("搜索失败，data字段不是字符串: {jm_resp:?}"))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的数据解析为 RedirectRespData
        if let Ok(redirect_resp_data) = serde_json::from_str::<RedirectRespData>(&data) {
            let comic_resp_data = self.get_comic(redirect_resp_data.redirect_aid).await?;
            return Ok(SearchResp::ComicRespData(Box::new(comic_resp_data)));
        }
        // 尝试将解密后的data字段解析为 SearchRespData
        if let Ok(search_resp_data) = serde_json::from_str::<SearchRespData>(&data) {
            return Ok(SearchResp::SearchRespData(search_resp_data));
        }
        Err(eyre!(
            "将解密后的数据解析为SearchRespData或RedirectRespData失败: {data}"
        ))
    }

    /// 首页推荐：`/promote` 不支持分页，把各分区的推荐漫画按 id 去重后整页返回。
    pub async fn get_recommend(&self) -> eyre::Result<SearchRespData> {
        self.get_promote_search_resp().await
    }

    // 空关键词搜索与推荐页共用同一份 /promote 结果
    /// 获取首页推广位并合并去重。
    async fn get_promote_search_resp(&self) -> eyre::Result<SearchRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        // 发送获取推荐列表请求
        let http_resp = self.jm_get(ApiPath::Promote, None, ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "获取推荐列表失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取推荐列表失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("获取推荐列表失败，data字段不是字符串: {jm_resp:?}"))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 将解密后的数据解析为推荐分区数组
        let sections = serde_json::from_str::<Vec<PromoteSectionRespData>>(&data).wrap_err(
            format!("将解密后的数据解析为Vec<PromoteSectionRespData>失败: {data}"),
        )?;

        Ok(build_promote_search_resp(sections))
    }

    /// 热门排行，底层与分类筛选共用 `/categories/filter`。
    /// 获取排行榜。
    #[instrument(level = "error", skip_all, fields(period = ?period, page = page, category = ?category))]
    pub async fn get_ranking(
        &self,
        period: RankingPeriod,
        page: i64,
        category: RankingCategory,
    ) -> eyre::Result<SearchRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let query = build_ranking_query(period, page, category);
        let http_resp = self
            .jm_get(ApiPath::CategoriesFilter, Some(query), ts)
            .await?;
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "获取热门排行失败，预料之外的状态码({status}): {body}"
            ));
        }
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        if jm_resp.code != 200 {
            return Err(eyre!("获取热门排行失败，预料之外的code: {jm_resp:?}"));
        }
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("获取热门排行失败，data字段不是字符串: {jm_resp:?}"))?;
        let data = decrypt_data(ts, data)?;
        serde_json::from_str::<SearchRespData>(&data)
            .wrap_err(format!("将解密后的数据解析为SearchRespData失败: {data}"))
    }

    /// 获取漫画详情和章节列表。
    #[instrument(level = "error", skip_all, fields(aid = aid))]
    pub async fn get_comic(&self, aid: i64) -> eyre::Result<GetComicRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let query = json!({"id": aid,});
        // 发送获取漫画请求
        let http_resp = self.jm_get(ApiPath::GetComic, Some(query), ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!("获取漫画失败，预料之外的状态码({status}): {body}"));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取漫画失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("获取漫画失败，data字段不是字符串: {jm_resp:?}"))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetComicRespData
        let comic = serde_json::from_str::<GetComicRespData>(&data).wrap_err(format!(
            "将解密后的data字段解析为GetComicRespData失败: {data}"
        ))?;
        Ok(comic)
    }

    /// 获取章节图片清单和打散信息。
    #[instrument(level = "error", skip_all, fields(chapter_id = id))]
    pub async fn get_chapter(&self, id: i64) -> eyre::Result<GetChapterRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let query = json!({"id": id,});
        // 发送获取章节请求
        let http_resp = self.jm_get(ApiPath::GetChapter, Some(query), ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!("获取章节失败，预料之外的状态码({status}): {body}"));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取章节失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("获取章节失败，data字段不是字符串: {jm_resp:?}"))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetChapterRespData
        let chapter = serde_json::from_str::<GetChapterRespData>(&data).wrap_err(format!(
            "将解密后的data字段解析为GetChapterRespData失败: {data}"
        ))?;
        Ok(chapter)
    }

    /// 获取图片解密所需的打散 ID。
    #[instrument(level = "error", skip_all, fields(chapter_id = id))]
    pub async fn get_scramble_id(&self, id: i64) -> eyre::Result<i64> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let query = json!({
            "id": id,
            "v": ts,
            "mode": "vertical",
            "page": 0,
            "app_img_shunt": 1,
            "express": "off",
        });
        // 发送获取scramble_id请求
        let http_resp = self.jm_get(ApiPath::GetScrambleId, Some(query), ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "获取scramble_id失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 从body中提取scramble_id，如果提取失败则使用默认值
        let scramble_id = body
            .split("var scramble_id = ")
            .nth(1)
            .and_then(|s| s.split(';').next())
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(220_980);
        Ok(scramble_id)
    }

    /// 分页获取收藏夹内容。
    #[instrument(
        level = "error",
        skip_all,
        fields(folder_id = folder_id, page = page, sort = ?sort)
    )]
    /// 分页获取收藏夹内容。
    pub async fn get_favorite_folder(
        &self,
        folder_id: i64,
        page: i64,
        sort: FavoriteSort,
    ) -> eyre::Result<GetFavoriteRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let query = json!({
            "page": page,
            "o": sort.as_str(),
            "folder_id": folder_id,
        });
        // 发送获取收藏夹请求
        let http_resp = self
            .jm_get(ApiPath::GetFavoriteFolder, Some(query), ts)
            .await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!("获取收藏夹失败，预料之外的状态码({status}): {body}"));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取收藏夹失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp
            .data
            .as_str()
            .ok_or_eyre(format!("获取收藏夹失败，data字段不是字符串: {jm_resp:?}"))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetFavoriteRespData
        let favorite = serde_json::from_str::<GetFavoriteRespData>(&data).wrap_err(format!(
            "将解密后的data字段解析为GetFavoriteRespData失败: {data}"
        ))?;
        Ok(favorite)
    }

    /// 获取每周必看档期与分类。
    #[instrument(level = "error", skip_all)]
    pub async fn get_weekly_info(&self) -> eyre::Result<GetWeeklyInfoRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let http_resp = self.jm_get(ApiPath::GetWeeklyInfo, None, ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "获取每周必看信息失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取每周必看信息失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp.data.as_str().ok_or_eyre(format!(
            "获取每周必看信息失败，data字段不是字符串: {jm_resp:?}"
        ))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetWeeklyInfoRespData
        let weekly_info = serde_json::from_str::<GetWeeklyInfoRespData>(&data).wrap_err(
            format!("将解密后的data字段解析为GetWeeklyInfoRespData失败: {data}"),
        )?;
        Ok(weekly_info)
    }

    /// 获取指定档期/分类的每周必看漫画。
    #[instrument(
        level = "error",
        skip_all,
        fields(category_id = category_id, type_id = type_id)
    )]
    /// 按档期和分类获取每周必看。
    pub async fn get_weekly(
        &self,
        category_id: &str,
        type_id: &str,
    ) -> eyre::Result<GetWeeklyRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let query = json!({
            "id": category_id,
            "type": type_id,
        });
        let http_resp = self.jm_get(ApiPath::GetWeekly, Some(query), ts).await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "获取每周必看信息失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("获取每周必看信息失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp.data.as_str().ok_or_eyre(format!(
            "获取每周必看信息失败，data字段不是字符串: {jm_resp:?}"
        ))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为GetWeeklyRespData
        let get_weekly_resp_data = serde_json::from_str::<GetWeeklyRespData>(&data).wrap_err(
            format!("将解密后的data字段解析为GetWeeklyRespData失败: {data}"),
        )?;
        Ok(get_weekly_resp_data)
    }

    /// 切换漫画的收藏状态。
    #[instrument(level = "error", skip_all, fields(aid = aid))]
    pub async fn toggle_favorite_comic(&self, aid: i64) -> eyre::Result<ToggleFavoriteRespData> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let form = json!({
            "aid": aid,
        });
        // 发送 收藏/取消收藏 请求
        let http_resp = self
            .jm_post(ApiPath::GetFavoriteFolder, None, Some(form), ts)
            .await?;
        // 检查http响应状态码
        let status = http_resp.status;
        let body = http_resp.body;
        if status != reqwest::StatusCode::OK {
            return Err(eyre!(
                "收藏/取消收藏 失败，预料之外的状态码({status}): {body}"
            ));
        }
        // 尝试将body解析为JmResp
        let jm_resp = http_resp
            .jm_resp
            .ok_or_eyre(format!("将body解析为JmResp失败: {body}"))?;
        // 检查JmResp的code字段
        if jm_resp.code != 200 {
            return Err(eyre!("收藏/取消收藏 失败，预料之外的code: {jm_resp:?}"));
        }
        // 检查JmResp的data字段
        let data = jm_resp.data.as_str().ok_or_eyre(format!(
            "收藏/取消收藏 失败，data字段不是字符串: {jm_resp:?}"
        ))?;
        // 解密data字段
        let data = decrypt_data(ts, data)?;
        // 尝试将解密后的data字段解析为ToggleFavoriteRespData
        let toggle_favorite_resp_data = serde_json::from_str::<ToggleFavoriteRespData>(&data)
            .wrap_err(format!(
                "将解密后的data字段解析为ToggleFavoriteRespData失败: {data}"
            ))?;
        Ok(toggle_favorite_resp_data)
    }

    /// 下载图片字节并识别图片格式。
    #[instrument(level = "error", skip_all, fields(url = url))]
    pub async fn get_img_data_and_format(&self, url: &str) -> eyre::Result<(Bytes, ImageFormat)> {
        let request = self
            .img_client
            .read()
            .get(url)
            .header("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36");
        let http_resp = request.send().await?;

        let status = http_resp.status();
        if status != StatusCode::OK {
            let text = http_resp.text().await?;
            let err = eyre!("下载图片失败，预料之外的状态码: {text}");
            return Err(err);
        }

        let mut image_data = http_resp.bytes().await?;

        if image_data.is_empty() {
            // 如果图片为空，说明jm那边缓存失效了，带上时间戳再次请求，以避免缓存
            let ts = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
            let query = json!({"ts": ts});
            let request = self
                .img_client
                .read()
                .get(url)
                .header("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36")
                .query(&query);

            let http_resp = request.send().await?;
            let status = http_resp.status();
            if status != StatusCode::OK {
                let text = http_resp.text().await?;
                let err = eyre!("下载图片失败，预料之外的状态码: {text}");
                return Err(err);
            }

            image_data = http_resp.bytes().await?;
        }

        let format = image::guess_format(&image_data)
            .wrap_err("无法从图片数据中猜测出图片格式，可能图片数据不完整或已损坏")?;

        Ok((image_data, format))
    }
}

/// 按代理配置创建带重试和 Cookie 的 API 客户端。
pub fn create_api_client(app: &AppHandle, jar: &Arc<Jar>) -> ClientWithMiddleware {
    let builder = reqwest::ClientBuilder::new()
        .cookie_provider(jar.clone())
        // 章节解析会并发请求章节信息和模板，复用连接可以减少握手开销。
        .pool_max_idle_per_host(8)
        // 没有超时的请求会一直占着章节并发名额，代理异常或远端卡住时任务会假死。
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60));

    let proxy_mode = app.get_config().read().proxy_mode.clone();
    let builder = match proxy_mode {
        ProxyMode::System => builder,
        ProxyMode::NoProxy => builder.no_proxy(),
        ProxyMode::Custom => {
            let config = app.get_config();
            let config = config.read();
            let proxy_host = &config.proxy_host;
            let proxy_port = &config.proxy_port;
            let proxy_url = format!("http://{proxy_host}:{proxy_port}");

            match reqwest::Proxy::all(&proxy_url).map_err(eyre::Report::from) {
                Ok(proxy) => builder.proxy(proxy),
                Err(err) => {
                    let err_title = format!("`JmClient`设置代理`{proxy_url}`失败");
                    let message = err.to_message();
                    tracing::error!(err_title, message);
                    builder
                }
            }
        }
    };

    let retry_policy = ExponentialBackoff::builder()
        .base(1) // 指数为1，保证重试间隔为1秒不变
        .jitter(Jitter::Bounded) // 重试间隔在1秒左右波动
        .build_with_total_retry_duration(Duration::from_secs(5)); // 重试总时长为5秒

    reqwest_middleware::ClientBuilder::new(builder.build().unwrap())
        .with(RetryTransientMiddleware::new_with_policy(retry_policy))
        .build()
}

/// 按代理配置创建图片下载客户端。
pub fn create_img_client(app: &AppHandle) -> ClientWithMiddleware {
    let builder = reqwest::ClientBuilder::new()
        // 图片下载并发较高，扩大连接池并限制单次请求的等待时间，
        // 避免少数卡住的连接长期占用并发名额。
        .pool_max_idle_per_host(32)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60));

    let proxy_mode = app.get_config().read().proxy_mode.clone();
    let builder = match proxy_mode {
        ProxyMode::System => builder,
        ProxyMode::NoProxy => builder.no_proxy(),
        ProxyMode::Custom => {
            let config = app.get_config();
            let config = config.read();
            let proxy_host = &config.proxy_host;
            let proxy_port = &config.proxy_port;
            let proxy_url = format!("http://{proxy_host}:{proxy_port}");

            match reqwest::Proxy::all(&proxy_url).map_err(eyre::Report::from) {
                Ok(proxy) => builder.proxy(proxy),
                Err(err) => {
                    let err_title = format!("`DownloadManager`设置代理`{proxy_url}`失败");
                    let message = err.to_message();
                    tracing::error!(err_title, message);
                    builder
                }
            }
        }
    };

    let retry_policy = ExponentialBackoff::builder().build_with_max_retries(2);

    reqwest_middleware::ClientBuilder::new(builder.build().unwrap())
        .with(RetryTransientMiddleware::new_with_policy(retry_policy))
        .build()
}

/// 解密 JM 接口返回的加密数据。
fn decrypt_data(ts: u64, data: &str) -> eyre::Result<String> {
    // 使用Base64解码传入的数据，得到AES-256-ECB加密的数据
    let mut buffer = general_purpose::STANDARD.decode(data)?;
    if buffer.is_empty() {
        return Ok(String::new());
    }
    if buffer.len() % 16 != 0 {
        return Err(eyre!("待解密的AES数据长度不是16的倍数"));
    }
    // 生成密钥
    let key = utils::md5_hex(&format!("{ts}{APP_DATA_SECRET}"));
    // 使用AES-256-ECB进行解密。直接在原缓冲区上按块解密，
    // 避免旧实现中每16字节分配一次Vec带来的大量堆分配。
    let cipher = Aes256::new(GenericArray::from_slice(key.as_bytes()));
    for chunk in buffer.as_chunks_mut::<16>().0 {
        let block = GenericArray::from_mut_slice(chunk);
        cipher.decrypt_block(block);
    }
    // 去除PKCS#7填充，根据最后一个字节的值确定填充长度
    let padding_length = usize::from(*buffer.last().unwrap());
    if padding_length == 0 || padding_length > 16 || padding_length > buffer.len() {
        return Err(eyre!("解密后的数据使用了无效的PKCS#7填充"));
    }
    buffer.truncate(buffer.len() - padding_length);
    // 将解密后的数据转换为UTF-8字符串，直接复用已解密的缓冲区
    let decrypted_data = String::from_utf8(buffer)?;
    Ok(decrypted_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：build search query includes scope sort and time。
    #[test]
    fn build_search_query_includes_scope_sort_and_time() {
        let query = build_search_query(
            "花",
            2,
            SearchSort::Like,
            SearchScope::Author,
            SearchTime::Month,
        );

        assert_eq!(query["main_tag"], 2);
        assert_eq!(query["search_query"], "花");
        assert_eq!(query["page"], 2);
        assert_eq!(query["o"], "tf");
        assert_eq!(query["t"], "m");
    }

    /// 测试辅助：build search query maps every scope。
    #[test]
    fn build_search_query_maps_every_scope() {
        for (scope, expected) in [
            (SearchScope::Site, 0),
            (SearchScope::Work, 1),
            (SearchScope::Author, 2),
            (SearchScope::Tag, 3),
            (SearchScope::Actor, 4),
        ] {
            let query = build_search_query("x", 1, SearchSort::Latest, scope, SearchTime::All);
            assert_eq!(query["main_tag"], expected);
        }
    }

    /// 测试辅助：build search query maps every time range。
    #[test]
    fn build_search_query_maps_every_time_range() {
        for (time, expected) in [
            (SearchTime::All, "a"),
            (SearchTime::Day, "t"),
            (SearchTime::Week, "w"),
            (SearchTime::Month, "m"),
        ] {
            let query = build_search_query("x", 1, SearchSort::Latest, SearchScope::Site, time);
            assert_eq!(query["t"], expected);
        }
    }

    /// 测试辅助：build ranking query maps period and category。
    #[test]
    fn build_ranking_query_maps_period_and_category() {
        for (period, expected) in [
            (RankingPeriod::Day, "mv_t"),
            (RankingPeriod::Week, "mv_w"),
            (RankingPeriod::Month, "mv_m"),
        ] {
            let query = build_ranking_query(period, 3, RankingCategory::All);
            assert_eq!(query["page"], 3);
            assert_eq!(query["order"], "");
            assert_eq!(query["c"], "0");
            assert_eq!(query["o"], expected);
        }

        for (category, expected) in [
            (RankingCategory::All, "0"),
            (RankingCategory::Doujin, "doujin"),
            (RankingCategory::Single, "single"),
            (RankingCategory::Short, "short"),
            (RankingCategory::Another, "another"),
            (RankingCategory::Hanman, "hanman"),
            (RankingCategory::Meiman, "meiman"),
            (RankingCategory::DoujinCosplay, "doujin_cosplay"),
            (RankingCategory::ThreeD, "3D"),
            (RankingCategory::EnglishSite, "english_site"),
        ] {
            let query = build_ranking_query(RankingPeriod::Day, 1, category);
            assert_eq!(query["c"], expected);
        }
    }

    /// 测试辅助：categories filter path is stable。
    #[test]
    fn categories_filter_path_is_stable() {
        assert_eq!(ApiPath::CategoriesFilter.as_str(), "/categories/filter");
        assert_eq!(ApiPath::Search.as_str(), "/search");
        assert_eq!(ApiPath::Promote.as_str(), "/promote");
    }

    /// 测试辅助：build promote resp deduplicates across sections and keeps first item。
    #[test]
    fn build_promote_resp_deduplicates_across_sections_and_keeps_first_item() {
        let sections: Vec<PromoteSectionRespData> = serde_json::from_value(json!([
            {
                "content": [
                    { "id": "1", "author": "作者A", "name": "第一本" },
                    { "id": "2", "author": "作者B", "name": "第二本" }
                ]
            },
            {
                "content": [
                    { "id": "1", "author": "作者A2", "name": "重复的同一本" },
                    { "id": "3", "author": "作者C", "name": "第三本" }
                ]
            }
        ]))
        .unwrap();

        let resp = build_promote_search_resp(sections);

        assert_eq!(resp.search_query, "");
        assert_eq!(resp.total, 3);
        assert_eq!(resp.content.len(), 3);
        assert_eq!(resp.content[0].id, "1");
        assert_eq!(resp.content[0].name, "第一本");
        assert_eq!(resp.content[1].id, "2");
        assert_eq!(resp.content[2].id, "3");
    }

    /// 测试辅助：build promote resp handles empty sections。
    #[test]
    fn build_promote_resp_handles_empty_sections() {
        let resp = build_promote_search_resp(Vec::new());

        assert_eq!(resp.total, 0);
        assert!(resp.content.is_empty());
    }
}

#[cfg(test)]
mod mock_site_tests {
    use super::*;
    use crate::responses::{
        GetChapterRespData, GetComicRespData, GetFavoriteRespData, GetUserProfileRespData,
        GetWeeklyInfoRespData, GetWeeklyRespData, SearchRespData, ToggleFavoriteRespData,
    };
    use crate::test_support::MockEnv;
    use serde_json::json;

    /// 把默认结构体转成接口返回的 JSON，避免手写字段遗漏。
    fn payload<T: serde::Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).expect("序列化默认结构")
    }

    /// 构造指向桩服务的客户端。
    fn client(env: &MockEnv) -> JmClient {
        JmClient::new(env.app.app.clone())
    }

    /// 断言调用失败，不关心具体措辞。
    fn assert_fails<T: std::fmt::Debug>(result: eyre::Result<T>) {
        assert!(result.is_err(), "期望返回错误，实际成功: {result:?}");
    }

    /// 断言错误信息包含关键字。
    fn assert_err<T: std::fmt::Debug>(result: eyre::Result<T>, keyword: &str) {
        let error = result.expect_err("期望返回错误");
        let text = format!("{error:#}");
        assert!(text.contains(keyword), "错误信息不含 {keyword}: {text}");
    }

    #[test]
    fn login_and_profile_success() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let profile = GetUserProfileRespData {
                username: "tester".to_string(),
                photo: "avatar.jpg".to_string(),
                ..Default::default()
            };
            site.set_data("/login", payload(&profile));

            let client = client(&env);
            let logged = client.login("tester", "secret").await.expect("登录成功");
            assert_eq!(logged.username, "tester");
            assert!(logged.photo.ends_with("/media/users/avatar.jpg"));
            assert_eq!(site.count("/login"), 1);

            let probed = client.get_user_profile().await.expect("读取资料");
            assert_eq!(probed.username, "tester");
        });
    }

    #[test]
    fn login_reports_http_code_and_payload_errors() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            site.set_status("/login", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.login("a", "b").await, "预料之外的状态码");

            site.set_raw("/login", r#"{"code":401,"data":null,"errorMsg":"bad"}"#);
            assert_err(client.login("a", "b").await, "预料之外的code");

            site.set_raw("/login", r#"{"code":200,"data":12345}"#);
            assert_err(client.login("a", "b").await, "data字段不是字符串");

            site.set_plaintext("/login", "not-json");
            assert_err(client.login("a", "b").await, "GetUserProfileRespData");

            site.set_raw("/login", r#"{"code":200,"data":"%%%"}"#);
            assert_fails(client.login("a", "b").await);

            // 完全不可解析的响应会被线路故障转移拦截，方法内的 JmResp 缺失分支不可达。
            site.set_raw("/login", "not-json");
            assert_err(client.login("a", "b").await, "所有API线路均不可用");
        });
    }

    #[test]
    fn profile_reports_unauthorized_and_broken_payload() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            site.set_status("/login", 401, "unauthorized");
            assert_err(client.get_user_profile().await, "Cookie无效");

            site.set_status("/login", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.get_user_profile().await, "预料之外的状态码");

            site.set_raw("/login", r#"{"code":500,"data":""}"#);
            assert_err(client.get_user_profile().await, "预料之外的code");

            site.set_raw("/login", r#"{"code":200,"data":false}"#);
            assert_err(client.get_user_profile().await, "data字段不是字符串");

            site.set_raw("/login", r#"{"code":200,"data":"%%%"}"#);
            assert_fails(client.get_user_profile().await);

            site.set_plaintext("/login", "not-json");
            assert_err(client.get_user_profile().await, "GetUserProfileRespData");
        });
    }

    #[test]
    fn search_returns_list_redirect_and_promote() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            let list = SearchRespData {
                search_query: "关键词".to_string(),
                total: 2,
                ..Default::default()
            };
            site.set_data("/search", payload(&list));
            match client
                .search(
                    "关键词",
                    1,
                    SearchSort::Latest,
                    SearchScope::Site,
                    SearchTime::All,
                )
                .await
                .expect("搜索成功")
            {
                SearchResp::SearchRespData(data) => assert_eq!(data.total, 2),
                SearchResp::ComicRespData(_) => panic!("期望列表结果"), // coverage-exclude: 测试辅助断言的失败分支
            }

            let comic = GetComicRespData {
                id: 77,
                name: "重定向漫画".to_string(),
                ..Default::default()
            };
            site.set_data("/album", payload(&comic));
            // 明确写入重定向响应，验证会再请求一次详情。
            site.set_data(
                "/search",
                json!({"search_query": "关键词", "total": 1, "redirect_aid": 77}),
            );
            match client
                .search(
                    "关键词",
                    1,
                    SearchSort::Latest,
                    SearchScope::Site,
                    SearchTime::All,
                )
                .await
                .expect("重定向成功")
            {
                SearchResp::ComicRespData(data) => {
                    assert_eq!(data.id, 77);
                    assert_eq!(data.name, "重定向漫画");
                }
                SearchResp::SearchRespData(_) => panic!("期望重定向结果"), // coverage-exclude: 测试辅助断言的失败分支
            }

            let sections = json!([{
                "content": [{
                    "id": "9",
                    "author": "作者",
                    "name": "推荐漫画",
                    "photo": "cover.jpg",
                    "description": "简介",
                    "tags": ["标签"],
                    "liked": false
                }]
            }]);
            site.set_data("/promote", sections);
            let promoted = client.get_recommend().await.expect("推荐成功");
            assert_eq!(promoted.content.len(), 1);
            assert_eq!(promoted.content[0].name, "推荐漫画");

            // 空关键词走推荐接口，不再请求 /search。
            let before = site.count("/search");
            let empty = client
                .search(
                    "   ",
                    1,
                    SearchSort::Latest,
                    SearchScope::Site,
                    SearchTime::All,
                )
                .await
                .expect("空关键词回退推荐");
            match empty {
                SearchResp::SearchRespData(data) => assert_eq!(data.content.len(), 1),
                SearchResp::ComicRespData(_) => panic!("期望推荐结果"), // coverage-exclude: 测试辅助断言的失败分支
            }
            assert_eq!(site.count("/search"), before);
        });
    }

    #[test]
    fn search_reports_error_branches() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            site.set_status("/search", 400, r#"{"code":400,"data":""}"#);
            assert_err(
                client
                    .search(
                        "k",
                        1,
                        SearchSort::Latest,
                        SearchScope::Site,
                        SearchTime::All,
                    )
                    .await,
                "搜索失败",
            );

            site.set_raw("/search", r#"{"code":503,"data":null}"#);
            assert_err(
                client
                    .search(
                        "k",
                        1,
                        SearchSort::Latest,
                        SearchScope::Site,
                        SearchTime::All,
                    )
                    .await,
                "预料之外的code",
            );

            site.set_raw("/search", r#"{"code":200,"data":[]}"#);
            assert_err(
                client
                    .search(
                        "k",
                        1,
                        SearchSort::Latest,
                        SearchScope::Site,
                        SearchTime::All,
                    )
                    .await,
                "data字段不是字符串",
            );

            site.set_plaintext("/search", "not-json");
            assert_err(
                client
                    .search(
                        "k",
                        1,
                        SearchSort::Latest,
                        SearchScope::Site,
                        SearchTime::All,
                    )
                    .await,
                "SearchRespData或RedirectRespData",
            );
        });
    }

    #[test]
    fn promote_reports_error_branches() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            site.set_status("/promote", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.get_recommend().await, "获取推荐列表失败");

            site.set_raw("/promote", r#"{"code":500,"data":""}"#);
            assert_err(client.get_recommend().await, "预料之外的code");

            site.set_raw("/promote", r#"{"code":200,"data":null}"#);
            assert_err(client.get_recommend().await, "data字段不是字符串");

            site.set_plaintext("/promote", "not-json");
            assert_err(client.get_recommend().await, "PromoteSectionRespData");
        });
    }

    #[test]
    fn ranking_reports_success_and_errors() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            let list = SearchRespData {
                total: 5,
                ..Default::default()
            };
            site.set_data("/categories/filter", payload(&list));
            let ranking = client
                .get_ranking(RankingPeriod::Week, 1, RankingCategory::All)
                .await
                .expect("排行成功");
            assert_eq!(ranking.total, 5);

            site.set_status("/categories/filter", 400, r#"{"code":400,"data":""}"#);
            assert_err(
                client
                    .get_ranking(RankingPeriod::Week, 1, RankingCategory::All)
                    .await,
                "获取热门排行失败",
            );

            site.set_raw("/categories/filter", r#"{"code":500,"data":""}"#);
            assert_err(
                client
                    .get_ranking(RankingPeriod::Week, 1, RankingCategory::All)
                    .await,
                "预料之外的code",
            );

            site.set_raw("/categories/filter", r#"{"code":200,"data":0}"#);
            assert_err(
                client
                    .get_ranking(RankingPeriod::Week, 1, RankingCategory::All)
                    .await,
                "data字段不是字符串",
            );

            site.set_plaintext("/categories/filter", "not-json");
            assert_err(
                client
                    .get_ranking(RankingPeriod::Week, 1, RankingCategory::All)
                    .await,
                "SearchRespData",
            );
        });
    }
    #[test]
    fn comic_and_chapter_success() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            let comic = GetComicRespData {
                id: 42,
                name: "测试漫画".to_string(),
                ..Default::default()
            };
            site.set_data("/album", payload(&comic));
            let loaded = client.get_comic(42).await.expect("详情成功");
            assert_eq!(loaded.id, 42);
            assert_eq!(loaded.name, "测试漫画");

            let chapter = GetChapterRespData {
                name: "第1话".to_string(),
                images: vec!["0001.webp".to_string()],
                ..Default::default()
            };
            site.set_data("/chapter", payload(&chapter));
            let loaded = client.get_chapter(1).await.expect("章节成功");
            assert_eq!(loaded.name, "第1话");
            assert_eq!(loaded.images, vec!["0001.webp".to_string()]);
        });
    }

    #[test]
    fn comic_and_chapter_error_branches() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            site.set_status("/album", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.get_comic(1).await, "获取漫画失败");
            site.set_raw("/album", r#"{"code":404,"data":""}"#);
            assert_err(client.get_comic(1).await, "预料之外的code");
            site.set_raw("/album", r#"{"code":200,"data":5}"#);
            assert_err(client.get_comic(1).await, "data字段不是字符串");
            site.set_plaintext("/album", "not-json");
            assert_err(client.get_comic(1).await, "GetComicRespData");

            site.set_status("/chapter", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.get_chapter(1).await, "获取章节失败");
            site.set_raw("/chapter", r#"{"code":404,"data":""}"#);
            assert_err(client.get_chapter(1).await, "预料之外的code");
            site.set_raw("/chapter", r#"{"code":200,"data":[]}"#);
            assert_err(client.get_chapter(1).await, "data字段不是字符串");
            site.set_plaintext("/chapter", "not-json");
            assert_err(client.get_chapter(1).await, "GetChapterRespData");
        });
    }

    #[test]
    fn scramble_id_parses_and_falls_back() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            assert_eq!(client.get_scramble_id(1).await.expect("默认打散"), 220_980);
            site.set_scramble_id(123_456);
            assert_eq!(
                client.get_scramble_id(1).await.expect("自定义打散"),
                123_456
            );
            site.set_raw("/chapter_view_template", "<html>没有变量</html>");
            assert_eq!(client.get_scramble_id(1).await.expect("回退默认"), 220_980);
            site.set_status("/chapter_view_template", 400, "bad request");
            assert_err(client.get_scramble_id(1).await, "预料之外的状态码");
        });
    }

    #[test]
    fn favorite_folder_success_and_errors() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            let favorite = GetFavoriteRespData {
                total: "3".to_string(),
                count: 3,
                ..Default::default()
            };
            site.set_data("/favorite", payload(&favorite));
            let loaded = client
                .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
                .await
                .expect("收藏夹成功");
            assert_eq!(loaded.count, 3);

            site.set_status("/favorite", 400, r#"{"code":400,"data":""}"#);
            assert_err(
                client
                    .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
                    .await,
                "获取收藏夹失败",
            );
            site.set_raw("/favorite", r#"{"code":403,"data":""}"#);
            assert_err(
                client
                    .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
                    .await,
                "预料之外的code",
            );
            site.set_raw("/favorite", r#"{"code":200,"data":[]}"#);
            assert_err(
                client
                    .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
                    .await,
                "data字段不是字符串",
            );
            site.set_plaintext("/favorite", "not-json");
            assert_err(
                client
                    .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
                    .await,
                "GetFavoriteRespData",
            );
        });
    }

    #[test]
    fn weekly_info_and_weekly_success() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            let info = GetWeeklyInfoRespData::default();
            site.set_data("/week", payload(&info));
            let loaded = client.get_weekly_info().await.expect("档期成功");
            assert!(loaded.categories.is_empty());

            let weekly = GetWeeklyRespData {
                total: 4,
                ..Default::default()
            };
            site.set_data("/week/filter", payload(&weekly));
            let loaded = client.get_weekly("1", "0").await.expect("每周必看成功");
            assert_eq!(loaded.total, 4);
        });
    }

    #[test]
    fn weekly_reports_error_branches() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);

            site.set_status("/week", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.get_weekly_info().await, "获取每周必看信息失败");
            site.set_raw("/week", r#"{"code":403,"data":""}"#);
            assert_err(client.get_weekly_info().await, "预料之外的code");
            site.set_raw("/week", r#"{"code":200,"data":null}"#);
            assert_err(client.get_weekly_info().await, "data字段不是字符串");
            site.set_plaintext("/week", "not-json");
            assert_err(client.get_weekly_info().await, "GetWeeklyInfoRespData");

            site.set_status("/week/filter", 400, r#"{"code":400,"data":""}"#);
            assert_err(client.get_weekly("1", "0").await, "获取每周必看信息失败");
            site.set_raw("/week/filter", r#"{"code":403,"data":""}"#);
            assert_err(client.get_weekly("1", "0").await, "预料之外的code");
            site.set_raw("/week/filter", r#"{"code":200,"data":0}"#);
            assert_err(client.get_weekly("1", "0").await, "data字段不是字符串");
            site.set_plaintext("/week/filter", "not-json");
            assert_err(client.get_weekly("1", "0").await, "GetWeeklyRespData");
        });
    }

    #[test]
    fn toggle_favorite_success_and_errors() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            site.set_data("/favorite", payload(&ToggleFavoriteRespData::default()));
            let toggled = client.toggle_favorite_comic(9).await.expect("收藏成功");
            assert_eq!(toggled.status, String::new());

            site.set_status("/favorite", 400, r#"{"code":400,"data":""}"#);
            assert_err(
                client.toggle_favorite_comic(9).await,
                "收藏/取消收藏 失败，预料之外的状态码",
            );
            site.set_raw("/favorite", r#"{"code":403,"data":""}"#);
            assert_err(client.toggle_favorite_comic(9).await, "预料之外的code");
            site.set_raw("/favorite", r#"{"code":200,"data":[]}"#);
            assert_err(client.toggle_favorite_comic(9).await, "data字段不是字符串");
            site.set_plaintext("/favorite", "not-json");
            assert_err(
                client.toggle_favorite_comic(9).await,
                "ToggleFavoriteRespData",
            );
        });
    }

    #[test]
    fn image_download_and_retry() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            let url = format!("{}/media/photos/0001.webp", site.base_url());
            let (bytes, format) = client
                .get_img_data_and_format(&url)
                .await
                .expect("下载图片成功");
            assert!(!bytes.is_empty());
            assert_eq!(format, ImageFormat::Png);

            let missing = format!("{}/missing/404.png", site.base_url());
            let error = client
                .get_img_data_and_format(&missing)
                .await
                .expect_err("404 应当失败");
            assert!(format!("{error:#}").contains("预料之外的状态码"));

            // 空响应会带时间戳重试一次，仍为空则格式识别失败。
            site.set_raw("/media/photos/empty.webp", "");
            let empty = format!("{}/media/photos/empty.webp", site.base_url());
            let error = client
                .get_img_data_and_format(&empty)
                .await
                .expect_err("空响应应当失败");
            assert!(format!("{error:#}").contains("无法从图片数据中猜测出图片格式"));
            assert_eq!(site.count("/media/photos/empty.webp"), 2);
        });
    }

    #[test]
    fn reload_and_clear_session_keep_working() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            let client = client(&env);
            let list = SearchRespData {
                total: 1,
                ..Default::default()
            };
            site.set_data("/search", payload(&list));
            client.reload_client();
            match client
                .search(
                    "k",
                    1,
                    SearchSort::Latest,
                    SearchScope::Site,
                    SearchTime::All,
                )
                .await
                .expect("重建客户端后可用")
            {
                SearchResp::SearchRespData(data) => assert_eq!(data.total, 1),
                SearchResp::ComicRespData(_) => panic!("期望列表结果"), // coverage-exclude: 测试辅助断言的失败分支
            }
            client.clear_session();
            client
                .search(
                    "k",
                    1,
                    SearchSort::Latest,
                    SearchScope::Site,
                    SearchTime::All,
                )
                .await
                .expect("清空会话后可用");
            assert_eq!(site.count("/search"), 2);
        });
    }

    #[test]
    fn encrypt_and_decrypt_round_trip() {
        let payload = r#"{"hello":"世界"}"#;
        let encrypted = encrypt_jm_payload(1_700_000_000, payload);
        assert_eq!(
            decrypt_data(1_700_000_000, &encrypted).expect("解密成功"),
            payload
        );
    }

    #[test]
    fn api_base_and_image_helpers() {
        assert_eq!(api_base("example.com"), "https://example.com");
        assert_eq!(api_base("http://127.0.0.1:9000"), "http://127.0.0.1:9000");
        let base = image_base();
        assert!(base.starts_with("http"));
        assert!(cover_url(12).contains("12"));
    }
}

#[cfg(test)]
mod extra_client_tests {
    use super::*;
    use crate::{test_support::TestApp, types::ProxyMode};

    /// 测试用例：未固定图片域名时回退官方 CDN。
    #[test]
    fn cover_url_falls_back_to_cdn() {
        let _guard = crate::test_support::IMAGE_BASE_LOCK.lock().unwrap();
        set_test_image_base(None);
        assert_eq!(
            cover_url(5),
            "https://cdn-msp3.18comic.vip/media/albums/5.jpg"
        );
        set_test_image_base(Some("http://127.0.0.1:1"));
        assert_eq!(cover_url(5), "http://127.0.0.1:1/media/albums/5.jpg");
        set_test_image_base(None);
    }

    /// 测试用例：自定义代理合法时创建客户端，非法地址回退直连。
    #[test]
    fn custom_proxy_builds_client_and_falls_back() {
        let app = TestApp::with_config(|config| {
            config.proxy_mode = ProxyMode::Custom;
            config.proxy_host = "127.0.0.1".to_string();
            config.proxy_port = 7890;
        });
        let _ = create_api_client(&app.app, &Arc::new(Jar::default()));
        let _ = create_img_client(&app.app);

        let broken = TestApp::with_config(|config| {
            config.proxy_mode = ProxyMode::Custom;
            config.proxy_host = "bad host".to_string();
            config.proxy_port = 1;
        });
        let _ = create_api_client(&broken.app, &Arc::new(Jar::default()));
        let _ = create_img_client(&broken.app);
    }

    /// 测试用例：解密拒绝空数据、非整块数据与非法填充。
    #[test]
    fn decrypt_rejects_invalid_payloads() {
        assert_eq!(decrypt_data(1, "").unwrap(), "");
        let short = general_purpose::STANDARD.encode([1u8; 3]);
        assert!(decrypt_data(1, &short).is_err());
        let zero_padding = general_purpose::STANDARD.encode([0u8; 16]);
        assert!(decrypt_data(1, &zero_padding).is_err());
        let too_large = general_purpose::STANDARD.encode([17u8; 16]);
        assert!(decrypt_data(1, &too_large).is_err());
    }
}
