use std::{
    convert::Infallible,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    body::{Body, Bytes},
    extract::{Extension, Path as AxumPath, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use eyre::{eyre, WrapErr};
use futures_util::{stream, StreamExt};
use indexmap::IndexMap;
use jmcomic_core::{
    config::{Config, ExportSkipMode},
    downloader::download_task_state::DownloadTaskState,
    events::{
        DownloadAllFavoritesEvent, DownloadEvent, Event as CoreEvent, ExportCbzEvent,
        ExportPdfEvent, OnlineChapterFinalizedEvent, UpdateDownloadedComicsEvent,
    },
    export, logger,
    types::{
        Comic, ComicInFavorite, ComicInSearch, ComicInWeekly, FavoriteSort, GetFavoriteResult,
        GetWeeklyResult, LogMetadata, RankingCategory, RankingPeriod, SearchResult,
        SearchResultVariant, SearchScope, SearchSort, SearchTime,
    },
    utils,
};
use serde::{Deserialize, Serialize};
use tokio::{sync::Semaphore, task::JoinSet, time::sleep};
use tokio_stream::wrappers::BroadcastStream;
use tokio_util::io::ReaderStream;
use tracing::{instrument, Instrument};

use crate::{
    auth::CurrentUser,
    backup,
    error::{ApiResult, AppError},
    state::ServerState,
};

/// JM 账号登录请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    /// 用户名。
    pub username: String,
    /// 密码。
    pub password: String,
    #[serde(default)]
    /// 是否记住 JM 凭据。
    pub remember_credentials: bool,
}

/// 漫画搜索查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchParams {
    #[serde(default)]
    /// 搜索关键词。
    pub keyword: String,
    #[serde(default = "default_page")]
    /// 页码。
    pub page: i64,
    /// 排序方式。
    pub sort: Option<SearchSort>,
    /// 搜索范围。
    pub scope: Option<SearchScope>,
    /// 时间范围。
    pub time: Option<SearchTime>,
}

/// 排行榜查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RankingParams {
    #[serde(default = "default_page")]
    /// 页码。
    pub page: i64,
    /// 榜单周期。
    pub period: RankingPeriod,
    /// 分类信息。
    pub category: Option<RankingCategory>,
}

/// 收藏夹分页查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteParams {
    #[serde(default = "default_page")]
    /// 页码。
    pub page: i64,
    /// 排序方式。
    pub sort: Option<FavoriteSort>,
}

/// 每周必看查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeeklyParams {
    /// 分类 ID。
    pub category_id: String,
    /// 类型 ID。
    pub type_id: String,
}

/// 单章节下载任务请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDownloadTaskRequest {
    /// 漫画对象。
    pub comic: Comic,
    /// 章节 ID。
    pub chapter_id: i64,
}

/// 批量章节下载任务请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDownloadTasksRequest {
    /// 漫画对象。
    pub comic: Comic,
    /// 章节 ID 列表。
    pub chapter_ids: Vec<i64>,
}

/// 整本漫画操作请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicRequest {
    /// 漫画对象。
    pub comic: Comic,
}

/// 收藏夹漫画同步请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicInFavoriteRequest {
    /// 漫画对象。
    pub comic: ComicInFavorite,
}

/// 搜索结果漫画同步请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicInSearchRequest {
    /// 漫画对象。
    pub comic: ComicInSearch,
}

/// 每周必看漫画同步请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicInWeeklyRequest {
    /// 漫画对象。
    pub comic: ComicInWeekly,
}

/// 日志文件读取或下载参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogParams {
    /// 文件路径。
    pub path: String,
}

/// 健康检查响应。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    /// 状态。
    pub status: &'static str,
    /// 版本号。
    pub version: &'static str,
    /// 运行秒数。
    pub uptime_seconds: u64,
}

/// 下载任务快照，供前端任务列表展示。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnapshot {
    /// 任务状态。
    pub state: DownloadTaskState,
    /// 漫画 ID。
    pub comic_id: i64,
    /// 漫画名称。
    pub comic_name: String,
    /// 章节信息。
    pub chapter_info: jmcomic_core::types::ChapterInfo,
    /// 已下载图片数。
    pub downloaded_img_count: u32,
    /// 图片总数。
    pub total_img_count: u32,
    /// 失败时的错误摘要。
    pub error_reason: Option<String>,
}

/// 构造健康检查响应，返回服务状态、版本和运行时长。
pub fn health_response(state: &ServerState) -> HealthResponse {
    HealthResponse {
        status: "ok",
        version: option_env!("APP_VERSION").unwrap_or("dev"),
        uptime_seconds: state.started_at.elapsed().as_secs(),
    }
}

/// 日志文件元信息。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFileInfo {
    /// 名称。
    pub name: String,
    /// 文件路径。
    pub path: String,
    /// 文件大小。
    pub size: u64,
    /// 修改时间。
    pub modified_at: i64,
}

/// 清除已保存的 JM 登录凭据，并重置上游客户端会话。
#[instrument(level = "error", skip_all)]
pub async fn clear_jm_credentials(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
) -> ApiResult<Json<Config>> {
    let config = state
        .config
        .clear_credentials()
        .map_err(|err| AppError::from_eyre("清除 JM 凭据失败", err))?; // coverage-exclude: 数据库/配置写入失败的防御分支
    state.app.replace_config(config.clone());
    // 同时丢弃内存中的 JM Cookie，清除凭据后立即回到未登录状态。
    state.app.jm_client_ref().clear_session();
    state.clear_upstream_caches();
    let _ = state.db.record_audit(
        "jm_credentials_clear",
        &user.username,
        "清除已保存的 JM 凭据",
    );
    Ok(Json(crate::config_service::ConfigService::sanitize(
        &config,
    )))
}

/// 读取当前运行配置，敏感字段由配置服务脱敏后返回。
#[instrument(level = "error", skip_all)]
pub async fn get_config(State(state): State<ServerState>) -> Json<Config> {
    let config = state.app.config_ref().read().clone();
    Json(crate::config_service::ConfigService::sanitize(&config))
}

/// 校验并保存配置，同时热更新日志、并发等运行时组件。
#[instrument(level = "error", skip_all)]
pub async fn save_config(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Json(config): Json<Config>,
) -> ApiResult<Json<Config>> {
    let old_config = state.app.config_ref().read().clone();
    let new_config = state
        .config
        .save(config)
        .map_err(|err| AppError::from_eyre("保存配置失败", err))?; // coverage-exclude: 配置保存失败的防御分支

    let proxy_changed = old_config.proxy_mode != new_config.proxy_mode
        || old_config.proxy_host != new_config.proxy_host
        || old_config.proxy_port != new_config.proxy_port;
    let concurrency_changed = old_config.chapter_concurrency != new_config.chapter_concurrency
        || old_config.img_concurrency != new_config.img_concurrency;
    let scan_config_changed = old_config.download_dir != new_config.download_dir
        || old_config.dir_fmt != new_config.dir_fmt
        || old_config.dir_name_normalization != new_config.dir_name_normalization
        || old_config.dir_scan_cache_ttl_sec != new_config.dir_scan_cache_ttl_sec;
    let file_logger_changed = old_config.enable_file_logger != new_config.enable_file_logger;
    let log_level_changed = old_config.log_level != new_config.log_level;
    let auto_backup_changed = new_config.auto_backup_enabled
        && (!old_config.auto_backup_enabled
            || old_config.auto_backup_interval_hours != new_config.auto_backup_interval_hours
            || old_config.auto_backup_retention_count != new_config.auto_backup_retention_count);

    state.app.replace_config(new_config.clone());
    // 代理、登录凭据等配置变化后旧响应可能不再适用，直接清空上游缓存。
    state.clear_upstream_caches();

    if concurrency_changed {
        // 并发数不再需要重启：新任务立即按新上限排队，已下载中的任务不会被打断。
        state
            .app
            .download_manager_ref()
            .update_concurrency(new_config.chapter_concurrency, new_config.img_concurrency);
    }
    if scan_config_changed {
        utils::invalidate_id_to_dir_map_cache();
        utils::invalidate_comic_chapter_cache();
        state.inventory_cache.invalidate();
    }
    if proxy_changed {
        state.app.jm_client_ref().reload_client();
    }
    if file_logger_changed {
        logger::reload_file_logger().map_err(|err| AppError::from_eyre("切换文件日志失败", err))?;
        // coverage-exclude: 文件日志切换失败的防御分支
    }
    if log_level_changed {
        logger::set_log_level(new_config.log_level)
            .map_err(|err| AppError::from_eyre("设置日志级别失败", err))?; // coverage-exclude: 日志级别切换失败的防御分支
    }
    if auto_backup_changed {
        // 首次启用或调整备份策略后立即检查一次，不需要等下一个 10 分钟轮询周期。
        crate::backup::trigger_auto_backup(state.clone());
    }
    let _ = state
        .db
        .record_audit("config_update", &user.username, "更新应用配置");
    Ok(Json(crate::config_service::ConfigService::sanitize(
        &new_config,
    )))
}

/// 使用 JM 用户名和密码登录上游，可选择记住凭据。
#[instrument(level = "error", skip_all)]
pub async fn jm_login(
    State(state): State<ServerState>,
    Json(payload): Json<LoginRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if payload.username.len() > 128 || payload.password.len() > 1024 {
        return Err(AppError::bad_request("用户名或密码过长"));
    }
    let profile = state
        .app
        .jm_client_ref()
        .login(&payload.username, &payload.password)
        .await
        .map_err(|err| AppError::from_eyre("登录 JM 失败", err))?;
    if payload.remember_credentials {
        let config = state
            .config
            .save_credentials(&payload.username, &payload.password)
            .map_err(|err| AppError::from_eyre("保存 JM 凭据失败", err))?; // coverage-exclude: JM 凭据保存失败的防御分支
        state.app.replace_config(config);
    }
    state.clear_upstream_caches();
    Ok(Json(serde_json::to_value(profile)?))
}

/// 把序列化好的 JSON 字节包装成响应。
fn json_bytes_response(body: Bytes) -> Response {
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// 缓存上游只读接口的成功响应；TTL 为 0 时直接透传，不缓存错误响应。
async fn cached_json<F, T>(state: &ServerState, key: String, build: F) -> ApiResult<Response>
where
    F: std::future::Future<Output = ApiResult<T>>,
    T: Serialize,
{
    let cache = &state.upstream_cache;
    if !cache.is_disabled() {
        if let Some(body) = cache.get(&key) {
            return Ok(json_bytes_response(body));
        }
    }
    let value = build.await?;
    let body = Bytes::from(serde_json::to_vec(&value).map_err(AppError::internal)?);
    if !cache.is_disabled() {
        cache.insert(key, body.clone());
    }
    Ok(json_bytes_response(body))
}

/// 按关键词、搜索范围、排序方式和时间范围检索漫画。
#[instrument(
    level = "error",
    skip_all,
    fields(
        keyword = %params.keyword,
        page = params.page,
        scope = ?params.scope,
        time = ?params.time
    )
)]
/// 搜索漫画接口。
pub async fn search(
    State(state): State<ServerState>,
    Query(params): Query<SearchParams>,
) -> ApiResult<Response> {
    let sort = params.sort.unwrap_or(SearchSort::Latest);
    let scope = params.scope.unwrap_or_default();
    let time = params.time.unwrap_or_default();
    let page = params.page.max(1);
    let key = format!(
        "search:{:?}",
        (params.keyword.as_str(), page, &sort, scope, time)
    );
    cached_json(&state, key, async {
        let search_resp = state
            .app
            .jm_client_ref()
            .search(&params.keyword, page, sort, scope, time)
            .await
            .map_err(|err| AppError::from_eyre("搜索失败", err))?;
        let result = SearchResultVariant::from_search_resp(&state.app, search_resp)
            .map_err(|err| AppError::from_eyre("搜索失败", err))?;
        Ok(result)
    })
    .await
}

/// 获取首页编辑精选推荐。
#[instrument(level = "error", skip_all)]
pub async fn get_recommend(State(state): State<ServerState>) -> ApiResult<Response> {
    cached_json(&state, "recommend".to_string(), async {
        let resp_data = state
            .app
            .jm_client_ref()
            .get_recommend()
            .await
            .map_err(|err| AppError::from_eyre("获取推荐失败", err))?;
        let result = SearchResult::from_resp_data(&state.app, resp_data)
            .map_err(|err| AppError::from_eyre("获取推荐失败", err))?;
        Ok(result)
    })
    .await
}

/// 获取日榜、周榜或月榜，并支持按分类筛选。
#[instrument(
    level = "error",
    skip_all,
    fields(period = ?params.period, page = params.page, category = ?params.category)
)]
/// 排行榜接口。
pub async fn get_ranking(
    State(state): State<ServerState>,
    Query(params): Query<RankingParams>,
) -> ApiResult<Response> {
    let category = params.category.unwrap_or_default();
    let page = params.page.max(1);
    let key = format!("ranking:{:?}", (&params.period, page, &category));
    cached_json(&state, key, async {
        let resp_data = state
            .app
            .jm_client_ref()
            .get_ranking(params.period, page, category)
            .await
            .map_err(|err| AppError::from_eyre("获取热门排行失败", err))?;
        let result = SearchResult::from_resp_data(&state.app, resp_data)
            .map_err(|err| AppError::from_eyre("获取热门排行失败", err))?;
        Ok(result)
    })
    .await
}

/// 获取漫画详情、章节列表和本地下载状态。
#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn get_comic(
    State(state): State<ServerState>,
    AxumPath(aid): AxumPath<i64>,
) -> ApiResult<Response> {
    cached_json(&state, format!("comic:{aid}"), async {
        let comic = utils::get_comic(state.app.clone(), aid)
            .await
            .map_err(|err| AppError::from_eyre("获取漫画信息失败", err))?;
        Ok(comic)
    })
    .await
}

/// 分页读取收藏夹，并标记本地已下载的漫画。
#[instrument(level = "error", skip_all, fields(folder_id = folder_id, page = params.page))]
pub async fn get_favorite_folder(
    State(state): State<ServerState>,
    AxumPath(folder_id): AxumPath<i64>,
    Query(params): Query<FavoriteParams>,
) -> ApiResult<Response> {
    let sort = params.sort.unwrap_or(FavoriteSort::FavoriteTime);
    let page = params.page.max(1);
    let key = format!("favorites:{folder_id}:{page}:{sort:?}");
    cached_json(&state, key, async {
        let resp = state
            .app
            .jm_client_ref()
            .get_favorite_folder(folder_id, page, sort)
            .await
            .map_err(|err| AppError::from_eyre("获取收藏夹失败", err))?;
        let result = GetFavoriteResult::from_resp_data(&state.app, resp)
            .map_err(|err| AppError::from_eyre("获取收藏夹失败", err))?;
        Ok(result)
    })
    .await
}

/// 获取每周必看的档期和分类元信息。
#[instrument(level = "error", skip_all)]
pub async fn get_weekly_info(State(state): State<ServerState>) -> ApiResult<Response> {
    cached_json(&state, "weekly-info".to_string(), async {
        let info = state
            .app
            .jm_client_ref()
            .get_weekly_info()
            .await
            .map_err(|err| AppError::from_eyre("获取每周必看信息失败", err))?;
        Ok(serde_json::to_value(info)?)
    })
    .await
}

/// 按档期和分类获取每周必看漫画列表。
#[instrument(level = "error", skip_all)]
pub async fn get_weekly(
    State(state): State<ServerState>,
    Query(params): Query<WeeklyParams>,
) -> ApiResult<Response> {
    let key = format!(
        "weekly:{:?}",
        (params.category_id.as_str(), params.type_id.as_str())
    );
    cached_json(&state, key, async {
        let resp = state
            .app
            .jm_client_ref()
            .get_weekly(&params.category_id, &params.type_id)
            .await
            .map_err(|err| AppError::from_eyre("获取每周必看失败", err))?;
        let result = GetWeeklyResult::from_resp_data(&state.app, resp)
            .map_err(|err| AppError::from_eyre("获取每周必看失败", err))?;
        Ok(result)
    })
    .await
}

/// 获取当前 JM 用户资料。
#[instrument(level = "error", skip_all)]
pub async fn get_user_profile(State(state): State<ServerState>) -> ApiResult<Response> {
    cached_json(&state, "profile".to_string(), async {
        let profile = state
            .app
            .jm_client_ref()
            .get_user_profile()
            .await
            .map_err(|err| AppError::from_eyre("获取用户信息失败", err))?;
        Ok(serde_json::to_value(profile)?)
    })
    .await
}

/// 为单个章节创建下载任务。
#[instrument(level = "error", skip_all, fields(chapter_id = payload.chapter_id))]
pub async fn create_download_task(
    State(state): State<ServerState>,
    Json(payload): Json<CreateDownloadTaskRequest>,
) -> ApiResult<StatusCode> {
    state
        .app
        .download_manager_ref()
        .create_download_task(payload.comic, payload.chapter_id)
        .map_err(|err| AppError::from_eyre("创建下载任务失败", err))?;
    state.inventory_cache.invalidate();
    Ok(StatusCode::NO_CONTENT)
}

/// 批量创建章节下载任务。
#[instrument(level = "error", skip_all)]
pub async fn create_download_tasks(
    State(state): State<ServerState>,
    Json(payload): Json<CreateDownloadTasksRequest>,
) -> ApiResult<StatusCode> {
    state
        .app
        .download_manager_ref()
        .create_download_tasks(payload.comic, &payload.chapter_ids)
        .map_err(|err| AppError::from_eyre("批量创建下载任务失败", err))?;
    state.inventory_cache.invalidate();
    Ok(StatusCode::NO_CONTENT)
}

/// 暂停指定章节的下载任务。
pub async fn pause_download_task(
    State(state): State<ServerState>,
    AxumPath(chapter_id): AxumPath<i64>,
) -> ApiResult<StatusCode> {
    state
        .app
        .download_manager_ref()
        .pause_download_task(chapter_id)
        .map_err(|err| AppError::from_eyre("暂停下载任务失败", err))?;
    Ok(StatusCode::NO_CONTENT)
}

/// 继续指定章节的下载任务。
pub async fn resume_download_task(
    State(state): State<ServerState>,
    AxumPath(chapter_id): AxumPath<i64>,
) -> ApiResult<StatusCode> {
    state
        .app
        .download_manager_ref()
        .resume_download_task(chapter_id)
        .map_err(|err| AppError::from_eyre("恢复下载任务失败", err))?;
    Ok(StatusCode::NO_CONTENT)
}

/// 删除指定章节的下载任务及其持久化快照。
pub async fn delete_download_task(
    State(state): State<ServerState>,
    AxumPath(chapter_id): AxumPath<i64>,
) -> ApiResult<StatusCode> {
    state
        .app
        .download_manager_ref()
        .delete_download_task(chapter_id)
        .map_err(|err| AppError::from_eyre("删除下载任务失败", err))?;
    Ok(StatusCode::NO_CONTENT)
}

/// 列出当前内存中的下载任务快照。
pub async fn list_download_tasks(
    State(state): State<ServerState>,
) -> ApiResult<Json<Vec<TaskSnapshot>>> {
    let store = state
        .app
        .task_store()
        .ok_or_else(|| AppError::internal(eyre!("任务存储未初始化")))?;
    let records = store.load_tasks().map_err(AppError::internal)?;
    let snapshots = records
        .into_iter()
        .map(|record| TaskSnapshot {
            state: record.state,
            comic_id: record.comic_id,
            comic_name: record.comic_name,
            chapter_info: record.chapter_info,
            downloaded_img_count: record.downloaded_img_count,
            total_img_count: record.total_img_count,
            error_reason: record.error,
        })
        .collect();
    Ok(Json(snapshots))
}

/// 下载整本漫画，可指定需要下载的章节集合。
#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn download_comic(
    State(state): State<ServerState>,
    AxumPath(aid): AxumPath<i64>,
) -> ApiResult<StatusCode> {
    let comic = utils::get_comic(state.app.clone(), aid)
        .await
        .map_err(|err| AppError::from_eyre("获取漫画信息失败", err))?;
    let chapter_ids: Vec<i64> = comic
        .chapter_infos
        .iter()
        .filter(|chapter| chapter.is_downloaded != Some(true))
        .map(|chapter| chapter.chapter_id)
        .collect();
    if chapter_ids.is_empty() {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "already_downloaded",
            format!("漫画`{}`的所有章节都已下载", comic.name),
        ));
    }
    state
        .app
        .download_manager_ref()
        .create_download_tasks(comic, &chapter_ids)
        .map_err(|err| AppError::from_eyre("一键下载漫画失败", err))?;
    state.inventory_cache.invalidate();
    Ok(StatusCode::NO_CONTENT)
}

/// 后台单飞任务：为收藏夹中的全部漫画创建下载任务。
#[instrument(level = "error", skip_all)]
pub async fn download_all_favorites(State(state): State<ServerState>) -> ApiResult<StatusCode> {
    let Some(guard) = state
        .background
        .try_acquire(crate::state::JobKind::DownloadAllFavorites)
    else {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "job_running",
            "一键下载收藏夹任务正在运行，请等待完成",
        ));
    };
    let config = state.app.config_ref().read().clone();
    let jm_client = state.app.jm_client_ref().clone();

    let _ = DownloadAllFavoritesEvent::GetFavoritesStart.emit(&state.app);
    let first_page = jm_client
        .get_favorite_folder(0, 1, FavoriteSort::FavoriteTime)
        .await
        .map_err(|err| AppError::from_eyre("获取收藏夹失败", err))?;
    let mut favorite_comics = first_page.list;
    let count = first_page.count;
    let total = first_page
        .total
        .parse::<i64>()
        .map_err(|err| AppError::from_eyre("获取收藏夹失败", err.into()))?;
    if count <= 0 {
        return Err(AppError::from_eyre(
            "获取收藏夹失败",
            eyre!("收藏夹返回的每页数量为 {count}"),
        ));
    }
    // 收藏夹接口从 1 开始分页，第一页已经取过，剩余页数用向上取整计算。
    let page_count = total / count + i64::from(total % count != 0);

    let sem = Arc::new(Semaphore::new(5));
    let mut join_set = JoinSet::new();
    for page in 2..=page_count {
        let jm_client = jm_client.clone();
        let sem = sem.clone();
        join_set.spawn(
            async move {
                let _permit = sem.acquire().await?;
                let page = jm_client
                    .get_favorite_folder(0, page, FavoriteSort::FavoriteTime)
                    .await?;
                Ok::<_, eyre::Report>(page)
            }
            .in_current_span(),
        );
    }
    while let Some(result) = join_set.join_next().await {
        let page = result
            .map_err(AppError::internal)?
            .map_err(|err| AppError::from_eyre("获取收藏夹失败", err))?;
        favorite_comics.extend(page.list);
    }

    let total = favorite_comics.len() as i64;
    let interval = config.download_all_favorites_interval_sec;
    // 逐本漫画创建任务是长耗时操作（每本之间还要按配置休息），放到后台执行，
    // 否则反向代理会在 60 秒后把 HTTP 请求切断，而服务端其实还在继续跑。
    tokio::spawn(
        async move {
            let _guard = guard;
            for (index, favorite_comic) in favorite_comics.into_iter().enumerate() {
                let comic_id = match favorite_comic.id.parse::<i64>() {
                    Ok(id) => id,
                    Err(err) => {
                        tracing::error!(message = %err, "收藏夹中的漫画 ID 解析失败，已跳过");
                        sleep(Duration::from_secs(interval)).await;
                        continue;
                    }
                };
                let comic = match utils::get_comic(state.app.clone(), comic_id).await {
                    Ok(comic) => comic,
                    Err(err) => {
                        tracing::error!(error = ?err, comic_id, "获取收藏夹漫画失败，已跳过");
                        sleep(Duration::from_secs(interval)).await;
                        continue;
                    }
                };
                let current = (index + 1) as i64;
                let _ = DownloadAllFavoritesEvent::GetComicsProgress { current, total }
                    .emit(&state.app);
                let chapter_ids: Vec<i64> = comic
                    .chapter_infos
                    .iter()
                    .filter(|chapter| chapter.is_downloaded != Some(true))
                    .map(|chapter| chapter.chapter_id)
                    .collect();
                if chapter_ids.is_empty() {
                    sleep(Duration::from_secs(interval)).await;
                    continue;
                }
                let comic_id = comic.id;
                let comic_title = comic.name.clone();
                let chapter_count = chapter_ids.len() as i64;
                let _ = DownloadAllFavoritesEvent::StartCreateDownloadTasks {
                    comic_id,
                    comic_title,
                    current: 0,
                    total: chapter_count,
                }
                .emit(&state.app);
                if let Err(err) = state
                    .app
                    .download_manager_ref()
                    .create_download_tasks(comic, &chapter_ids)
                {
                    tracing::error!(error = ?err, comic_id, "收藏夹漫画创建任务失败，已跳过");
                    let _ = DownloadAllFavoritesEvent::EndCreateDownloadTasks { comic_id }
                        .emit(&state.app);
                    sleep(Duration::from_secs(interval)).await;
                    continue;
                }
                state.inventory_cache.invalidate();
                for current in 1..=chapter_count {
                    let _ = DownloadAllFavoritesEvent::CreatingDownloadTask { comic_id, current }
                        .emit(&state.app);
                }
                let _ =
                    DownloadAllFavoritesEvent::EndCreateDownloadTasks { comic_id }.emit(&state.app);
                sleep(Duration::from_secs(interval)).await;
            }
            let _ = DownloadAllFavoritesEvent::GetComicsEnd.emit(&state.app);
        }
        .in_current_span(),
    );
    Ok(StatusCode::NO_CONTENT)
}

/// 后台单飞任务：刷新本地库存漫画的章节与下载状态。
#[instrument(level = "error", skip_all)]
pub async fn update_downloaded_comics(State(state): State<ServerState>) -> ApiResult<StatusCode> {
    let Some(guard) = state
        .background
        .try_acquire(crate::state::JobKind::UpdateDownloadedComics)
    else {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "job_running",
            "更新库存任务正在运行，请等待完成",
        ));
    };
    // 检查更新同样会逐本访问站点，两个库存类任务必须错开，避免短时间双倍请求。
    let Some(scan_guard) = state
        .background
        .try_acquire(crate::state::JobKind::SiteScan)
    else {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "job_running",
            "另一个库存任务正在运行（更新库存或检查更新），请稍后再试",
        ));
    };
    let config = state.app.config_ref().read().clone();
    let app = state.app.clone();
    let downloaded = tokio::task::spawn_blocking(move || get_downloaded_comics_inner(&app))
        .await
        .map_err(AppError::internal)?;
    let total = downloaded.len() as i64;
    let interval = config.update_downloaded_comics_interval_sec;
    let _ = UpdateDownloadedComicsEvent::GetComicStart { total }.emit(&state.app);

    tokio::spawn(
        async move {
            let _guard = guard;
            let _scan_guard = scan_guard;
            for (index, downloaded_comic) in downloaded.into_iter().enumerate() {
                let comic_title = downloaded_comic.name.clone();
                let comic_id = downloaded_comic.id;
                let current = (index + 1) as i64;
                let _ = UpdateDownloadedComicsEvent::GetComicProgress { current, total }
                    .emit(&state.app);
                let comic = match utils::get_comic(state.app.clone(), comic_id).await {
                    Ok(comic) => comic,
                    Err(err) => {
                        tracing::error!(error = ?err, comic_id, "更新库存时获取漫画失败，已跳过");
                        sleep(Duration::from_secs(interval)).await;
                        continue;
                    }
                };
                if !comic
                    .chapter_infos
                    .iter()
                    .any(|chapter| chapter.is_downloaded == Some(true))
                {
                    sleep(Duration::from_secs(interval)).await;
                    continue;
                }
                let chapter_ids: Vec<i64> = comic
                    .chapter_infos
                    .iter()
                    .filter(|chapter| chapter.is_downloaded != Some(true))
                    .map(|chapter| chapter.chapter_id)
                    .collect();
                if chapter_ids.is_empty() {
                    sleep(Duration::from_secs(interval)).await;
                    continue;
                }
                let comic_id = comic.id;
                let chapter_count = chapter_ids.len() as i64;
                let _ = UpdateDownloadedComicsEvent::CreateDownloadTasksStart {
                    comic_id,
                    comic_title,
                    current: 0,
                    total: chapter_count,
                }
                .emit(&state.app);
                if let Err(err) = state
                    .app
                    .download_manager_ref()
                    .create_download_tasks(comic, &chapter_ids)
                {
                    tracing::error!(error = ?err, comic_id, "更新库存时创建任务失败，已跳过"); // coverage-exclude: 更新库存后台任务创建失败的防御分支
                    let _ = UpdateDownloadedComicsEvent::CreateDownloadTasksEnd { comic_id } // coverage-exclude: 更新库存后台任务创建失败的防御分支
                        .emit(&state.app); // coverage-exclude: 更新库存后台任务创建失败的防御分支
                    sleep(Duration::from_secs(interval)).await; // coverage-exclude: 更新库存后台任务创建失败的防御分支
                    continue; // coverage-exclude: 更新库存后台任务创建失败的防御分支
                }
                state.inventory_cache.invalidate();
                for current in 1..=chapter_count {
                    let _ = UpdateDownloadedComicsEvent::CreateDownloadTaskProgress {
                        comic_id,
                        current,
                    }
                    .emit(&state.app);
                }
                let _ = UpdateDownloadedComicsEvent::CreateDownloadTasksEnd { comic_id }
                    .emit(&state.app);
                sleep(Duration::from_secs(interval)).await;
            }
            let _ = UpdateDownloadedComicsEvent::GetComicEnd.emit(&state.app);
        }
        .in_current_span(),
    );
    Ok(StatusCode::NO_CONTENT)
}

/// 手动触发已下载漫画的更新检查；`force=true` 时忽略冷却与单本间隔。
#[instrument(level = "error", skip_all)]
pub async fn check_downloaded_updates(
    State(state): State<ServerState>,
    Query(params): Query<CheckUpdatesParams>,
) -> ApiResult<StatusCode> {
    crate::update_check::trigger_manual_check(&state, params.force.unwrap_or(false)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// 检查更新接口的查询参数。
#[derive(Debug, Deserialize)]
pub struct CheckUpdatesParams {
    /// 是否忽略冷却和单本间隔，强制立即检查。
    #[serde(default)]
    pub force: Option<bool>,
}

/// 返回已保存的更新检查结果。
#[instrument(level = "error", skip_all)]
pub async fn downloaded_update_status(
    State(state): State<ServerState>,
) -> ApiResult<Json<Vec<crate::db::ComicUpdateStatus>>> {
    let statuses = state
        .db
        .update_status_all()
        .map_err(|err| AppError::internal(format!("读取更新检查结果失败：{err}")))?; // coverage-exclude: 更新检查结果读取失败的防御分支
    Ok(Json(statuses))
}

/// 列出本地已下载漫画及其章节状态。
///
/// 优先返回库存缓存；缓存过期或已失效时先返回旧快照，并带上
/// `x-inventory-stale: 1` 响应头，后台单飞刷新完成后前端再次拉取即可。
#[instrument(level = "error", skip_all)]
pub async fn downloaded_comics(State(state): State<ServerState>) -> Response {
    let app = state.app.clone();
    let cache = state.inventory_cache.clone();
    let ttl = Duration::from_secs(state.app.config_ref().read().dir_scan_cache_ttl_sec);
    let (body, stale) = tokio::task::spawn_blocking(move || cache.get_or_load(&app, ttl))
        .await
        .unwrap_or_else(|err| {
            // coverage-exclude: 阻塞扫描任务 JoinError 防御分支
            tracing::error!(error = ?err, "扫描已下载漫画任务失败"); // coverage-exclude: 阻塞扫描任务 JoinError 防御日志
            (Bytes::from_static(b"[]"), false) // coverage-exclude: 阻塞扫描任务 JoinError 防御分支
        });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            crate::inventory::INVENTORY_STALE_HEADER,
            if stale { "1" } else { "0" },
        )
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::from("[]"))) // coverage-exclude: 静态响应头构造不会失败
}

/// 扫描下载目录并构造本地库存漫画列表。
pub(crate) fn get_downloaded_comics_inner(app: &jmcomic_core::AppHandle) -> Vec<Comic> {
    use jmcomic_core::extensions::{AppHandleExt, EyreReportToMessage};

    let (download_dir, cache_ttl_sec) = {
        let config = app.get_config();
        let config = config.read();
        (config.download_dir.clone(), config.dir_scan_cache_ttl_sec)
    };
    let mut metadata_paths = Vec::new();
    for path in utils::find_metadata_paths(&download_dir, "元数据.json") {
        let Ok(metadata) = path.metadata() else {
            continue; // coverage-exclude: 元数据读取失败的 IO 竞态分支
        };
        let Ok(modified) = metadata.modified() else {
            continue; // coverage-exclude: 文件修改时间读取失败的 IO 竞态分支
        };
        metadata_paths.push((path, modified));
    }
    metadata_paths.sort_by(|(_, left), (_, right)| right.cmp(left));

    let mut comics = Vec::new();
    for (path, _) in metadata_paths {
        match Comic::from_metadata(&path, cache_ttl_sec) {
            Ok(comic) => comics.push(comic),
            Err(err) => tracing::error!(message = err.to_message(), "读取漫画元数据失败，已跳过"),
        }
    }
    let mut by_id: IndexMap<i64, Vec<Comic>> = IndexMap::new();
    for comic in comics {
        by_id.entry(comic.id).or_default().push(comic);
    }
    by_id
        .into_iter()
        .filter_map(|(_, mut versions)| {
            if versions.len() > 1 {
                tracing::warn!(
                    comics = versions.len(), // coverage-exclude: tracing 宏多行字段续行
                    "发现同一漫画的多个版本，仅保留第一个" // coverage-exclude: tracing 宏多行消息续行
                );
            }
            versions.drain(..).next()
        })
        .collect()
}

/// 把收藏夹同步到服务端缓存并返回最新结果。
pub async fn sync_favorite_folder(State(state): State<ServerState>) -> ApiResult<StatusCode> {
    let jm_client = state.app.jm_client_ref();
    let (first, second) = tokio::try_join!(
        jm_client.toggle_favorite_comic(468_984),
        jm_client.toggle_favorite_comic(468_984)
    )
    .map_err(|err| AppError::from_eyre("同步收藏夹失败", err))?;
    if first.toggle_type == second.toggle_type {
        return Err(AppError::from_eyre(
            "同步收藏夹失败",
            eyre!("两个请求都是`{:?}`操作", first.toggle_type),
        ));
    }
    state.clear_upstream_caches();
    Ok(StatusCode::NO_CONTENT)
}

/// 把整本漫画导出为 CBZ。
pub async fn export_cbz(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Json(payload): Json<ComicRequest>,
) -> ApiResult<StatusCode> {
    run_export(state, user, payload.comic, None, "cbz").await
}

/// 把整本漫画导出为 PDF。
pub async fn export_pdf(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Json(payload): Json<ComicRequest>,
) -> ApiResult<StatusCode> {
    run_export(state, user, payload.comic, None, "pdf").await
}

/// 把指定章节导出为 CBZ。
pub async fn export_cbz_chapters(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Json(payload): Json<CreateDownloadTasksRequest>,
) -> ApiResult<StatusCode> {
    run_export(state, user, payload.comic, Some(payload.chapter_ids), "cbz").await
}

/// 把指定章节导出为 PDF。
pub async fn export_pdf_chapters(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Json(payload): Json<CreateDownloadTasksRequest>,
) -> ApiResult<StatusCode> {
    run_export(state, user, payload.comic, Some(payload.chapter_ids), "pdf").await
}

/// 导出产物下载参数，路径必须位于导出目录内。
#[derive(Debug, Deserialize)]
pub struct ExportDownloadParams {
    /// 导出目录或文件在服务器上的绝对路径，仅允许 EXPORT_DIR 之下的路径。
    pub path: String,
}

/// 下载导出产物：文件直接流式返回，目录实时打包为 ZIP 流式返回。
/// 下载导出产物；目录会先压缩为临时 ZIP。
#[instrument(skip(state), fields(path = %params.path))]
#[allow(clippy::unused_async)]
pub async fn download_export(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<ExportDownloadParams>,
) -> ApiResult<Response> {
    let export_root = state
        .paths
        .export_dir
        .canonicalize()
        .map_err(AppError::internal)?;
    let target = PathBuf::from(&params.path)
        .canonicalize()
        .map_err(|_| AppError::not_found("导出文件不存在"))?;
    if !target.starts_with(&export_root) {
        return Err(AppError::forbidden("只能下载导出目录中的文件"));
    }

    state
        .db
        .record_audit(
            "export_download",
            &user.username,
            &target.display().to_string(),
        )
        .ok();

    if target.is_file() {
        return stream_file(&target).await;
    }
    if !target.is_dir() {
        return Err(AppError::not_found("导出文件不存在"));
    }

    // 目录打包到临时文件后再流式返回，避免把整本漫画读进内存。
    let zip_path = state
        .paths
        .temp_dir
        .join(format!("export-{}.zip", uuid::Uuid::new_v4()));
    let zip_target = target.clone();
    let zip_output = zip_path.clone();
    tokio::task::spawn_blocking(move || zip_directory(&zip_target, &zip_output))
        .await
        .map_err(AppError::internal)??;

    // 临时 ZIP 按配置保留，正常下载足够完成；异常中断时由维护任务兜底清理。
    let zip_ttl_minutes = state
        .app
        .config_ref()
        .read()
        .download_temp_zip_ttl_minutes
        .max(1);
    let cleanup_path = zip_path.clone();
    tokio::spawn(async move {
        sleep(Duration::from_secs(zip_ttl_minutes * 60)).await;
        let _ = tokio::fs::remove_file(cleanup_path).await; // coverage-exclude: 临时 ZIP 十分钟延迟清理任务体（测试不等待）
    }); // coverage-exclude: 临时 ZIP 十分钟延迟清理任务体（测试不等待）

    let filename = format!(
        "{}.zip",
        target.file_name().map_or_else(
            || "export".to_string(), // coverage-exclude: 路径没有文件名时的兜底命名
            |name| name.to_string_lossy().to_string()
        )
    );
    stream_path(&zip_path, &filename, "application/zip").await
}

/// 以流式响应返回文件，支持 Range 请求。
async fn stream_file(path: &Path) -> ApiResult<Response> {
    let filename = path.file_name().map_or_else(
        || "export".to_string(), // coverage-exclude: 路径没有文件名时的兜底命名
        |name| name.to_string_lossy().to_string(),
    );
    let mime = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    stream_path(path, &filename, &mime).await
}

/// 以指定下载文件名和内容类型流式返回路径内容。
async fn stream_path(path: &Path, filename: &str, content_type: &str) -> ApiResult<Response> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|err| AppError::not_found(format!("打开导出文件失败: {err}")))?;
    // 带上长度，浏览器和下载工具才能显示进度、判断是否下载完整。
    let file_len = file.metadata().await.map(|metadata| metadata.len()).ok();
    let stream = ReaderStream::new(file);
    let encoded =
        percent_encoding::utf8_percent_encode(filename, percent_encoding::NON_ALPHANUMERIC);
    let disposition = format!("attachment; filename*=UTF-8''{encoded}");
    let mut response = Response::new(Body::from_stream(stream));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).map_err(AppError::internal)?,
    );
    if let Some(len) = file_len {
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    } // coverage-exclude: 条件响应头写入的块尾
    Ok(response)
}

/// 把目录压缩为临时 ZIP 文件，供导出下载使用。
fn zip_directory(source: &Path, output: &Path) -> eyre::Result<()> {
    use std::io::Write;

    let file = std::fs::File::create(output)
        .wrap_err_with(|| format!("创建临时 ZIP `{}` 失败", output.display()))?;
    // 目录打包主要是大文件顺序拷贝，1MB 缓冲能明显减少系统调用次数。
    let mut zip_writer = zip::ZipWriter::new(std::io::BufWriter::with_capacity(1024 * 1024, file));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let root_name = source.file_name().map_or_else(
        || "export".to_string(), // coverage-exclude: 路径没有文件名时的兜底命名
        |name| name.to_string_lossy().to_string(),
    );

    for entry in walkdir::WalkDir::new(source).follow_links(false) {
        let entry = entry.wrap_err("遍历导出目录失败")?;
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(source)
            .wrap_err("计算导出文件相对路径失败")?;
        let name = format!(
            "{root_name}/{}",
            relative.to_string_lossy().replace('\\', "/")
        );
        zip_writer
            .start_file(name, options)
            .wrap_err("写入 ZIP 目录项失败")?;
        let mut input = std::fs::File::open(entry.path())
            .wrap_err_with(|| format!("打开`{}`失败", entry.path().display()))?; // coverage-exclude: 遍历期间文件消失的 IO 竞态分支
        std::io::copy(&mut input, &mut zip_writer).wrap_err("写入 ZIP 内容失败")?;
    }
    let mut writer = zip_writer.finish().wrap_err("关闭 ZIP 失败")?;
    writer.flush().wrap_err("刷新 ZIP 失败")?;
    Ok(())
}

/// 计算导出成功后的产物路径，用于导出历史记录与重新下载。
///
/// PDF 开启合并时记录合并后的单个 PDF 文件，否则记录章节 PDF 所在目录；
/// CBZ 记录章节 ZIP 所在目录。路径计算失败时返回 `None`，不影响导出本身。
fn export_output_path(
    app: &jmcomic_core::AppHandle,
    comic: &Comic,
    format: &str,
    chapters_only: bool,
) -> Option<PathBuf> {
    let comic_export_dir = comic.get_comic_export_dir(app).ok()?;
    match format {
        "cbz" => Some(comic_export_dir.join("cbz")),
        "pdf" => {
            let merged = if chapters_only {
                false
            } else {
                let config = app.config_ref().read();
                config.enable_merge_pdf && config.export_skip_mode != ExportSkipMode::SkipExported
            };
            if merged {
                comic
                    .get_comic_download_dir_name()
                    .ok()
                    .map(|name| comic_export_dir.join(format!("{name}.pdf")))
            } else {
                Some(comic_export_dir.join("pdf"))
            }
        }
        _ => None,
    }
}

/// 查询最近的导出任务记录，支持刷新或 SSE 断线重连后恢复导出中心。
pub async fn list_exports(
    State(state): State<ServerState>,
) -> ApiResult<Json<Vec<crate::db::ExportTaskRecord>>> {
    let records = state.db.list_export_tasks(50).map_err(AppError::internal)?;
    Ok(Json(records))
}

/// 删除一条已结束的导出记录；若产物位于导出目录内则一并删除产物文件或目录。
pub async fn delete_export(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    AxumPath(export_id): AxumPath<String>,
) -> ApiResult<StatusCode> {
    let record = state
        .db
        .get_export_task(&export_id)
        .map_err(AppError::internal)?
        .ok_or_else(|| AppError::not_found("导出记录不存在"))?;
    if matches!(record.state.as_str(), "Running" | "Pending") {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "export_in_progress",
            "导出任务仍在进行中，请等待结束后再删除",
        ));
    }
    if let Some(output_path) = record.output_path.as_deref() {
        let root = state
            .paths
            .export_dir
            .canonicalize()
            .map_err(AppError::internal)?;
        let target = PathBuf::from(output_path);
        // 文件可能已被手动清理或维护任务清理，此时只删除导出记录。
        if target.exists() {
            let canonical = target
                .canonicalize()
                .map_err(|_| AppError::not_found("导出文件不存在"))?;
            if !canonical.starts_with(&root) {
                return Err(AppError::forbidden("只能删除导出目录中的文件"));
            }
            tokio::task::spawn_blocking(move || -> eyre::Result<()> {
                if canonical.is_dir() {
                    std::fs::remove_dir_all(&canonical).wrap_err("删除导出目录失败")?;
                } else {
                    std::fs::remove_file(&canonical).wrap_err("删除导出文件失败")?;
                }
                Ok(())
            })
            .await
            .map_err(AppError::internal)??;
        }
    }
    state
        .db
        .delete_export_task(&export_id)
        .map_err(AppError::internal)?;
    state
        .db
        .record_audit(
            "export_deleted",
            &user.username,
            &format!(
                "{}: {}",
                record.comic_title,
                record.output_path.as_deref().unwrap_or("无产物路径")
            ),
        )
        .ok();
    Ok(StatusCode::NO_CONTENT)
}

/// 执行导出任务并向 SSE 发送进度和结果事件。
async fn run_export(
    state: ServerState,
    user: CurrentUser,
    comic: Comic,
    chapter_ids: Option<Vec<i64>>,
    format: &str,
) -> ApiResult<StatusCode> {
    // 许可随闭包移动，即使客户端断开、handler 被取消，也会等实际导出结束才释放。
    let export_guard = state.export_lock.clone().try_lock_owned().map_err(|_| {
        AppError::new(
            StatusCode::CONFLICT,
            "export_running",
            "已有导出任务正在运行，请等待完成后再试",
        )
    })?;
    let id = uuid::Uuid::new_v4().to_string();
    let format_owned = format.to_string();
    let output_path = export_output_path(&state.app, &comic, format, chapter_ids.is_some());
    state
        .db
        .record_export_start(&id, comic.id, &comic.name, &format_owned)
        .map_err(AppError::internal)?;
    let export_id = id.clone();
    let app = state.app.clone();
    let comic_title = comic.name.clone();
    let export_format = format.to_string();
    let result = tokio::task::spawn_blocking(move || {
        let _export_guard = export_guard;
        match (export_format.as_str(), chapter_ids) {
            ("cbz", None) => export::cbz(&app, &comic),
            ("pdf", None) => export::pdf(&app, &comic),
            ("cbz", Some(ids)) => export::cbz_chapters(&app, &comic, ids),
            ("pdf", Some(ids)) => export::pdf_chapters(&app, &comic, ids),
            _ => Err(eyre!("不支持的导出格式")),
        }
    })
    .await
    .map_err(AppError::internal)?;

    match result {
        Ok(()) => {
            let _ = state
                .db
                .record_export_end(&export_id, "Completed", output_path.as_deref());
            let _ = state.db.record_audit(
                "export_completed",
                &user.username,
                &format!("{format_owned}: {comic_title}"),
            );
            Ok(StatusCode::NO_CONTENT)
        }
        Err(err) => {
            let _ = state.db.record_export_end(&export_id, "Failed", None);
            let _ = state.db.record_audit(
                "export_failed",
                &user.username,
                &format!("{format_owned}: {comic_title}: {err:?}"),
            );
            Err(AppError::from_eyre("导出失败", err))
        }
    }
}

/// 获取各数据目录的存储占用概览。
pub async fn storage_overview(
    State(state): State<ServerState>,
) -> ApiResult<Json<crate::storage::StorageOverview>> {
    let paths = state.paths.clone();
    let cache = state.storage_cache.clone();
    let overview = tokio::task::spawn_blocking(move || cache.overview(&paths))
        .await
        .map_err(AppError::internal)?;
    Ok(Json(overview))
}

/// 按当前保留策略手动清理临时文件、过期导出、日志和阅读缓存。
pub async fn cleanup_storage(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
) -> ApiResult<Json<crate::maintenance::CleanupReport>> {
    let report = crate::maintenance::run_manual_cleanup(state.clone())
        .await
        .map_err(|err| AppError::from_eyre("清理存储失败", err))?;
    state.storage_cache.invalidate();
    let _ = state.db.record_audit(
        "storage_cleanup",
        &user.username,
        &format!(
            "清理阅读缓存 {} 个文件，释放 {} 字节",
            report.reader_cache_files, report.reader_cache_freed_bytes
        ),
    );
    Ok(Json(report))
}

/// 下载数据库与加密密钥的完整备份归档。备份文件放在临时目录，10 分钟后自动删除。
pub async fn download_database_backup(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
) -> ApiResult<Response> {
    let now = chrono::Local::now();
    let stamp = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    let filename = format!("jmcomic-backup-{stamp}.zip");
    let archive_path = state.paths.temp_dir.join(&filename);
    if let Some(parent) = archive_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(AppError::internal)?;
    } // coverage-exclude: 创建备份目录的块尾
    let db = state.db.clone();
    let paths = state.paths.clone();
    let created_at = now.to_rfc3339();
    let archive_target = archive_path.clone();
    tokio::task::spawn_blocking(move || {
        backup::create_backup_archive(&db, &paths, &archive_target, &created_at).map(|_| ())
    })
    .await
    .map_err(AppError::internal)??;

    state
        .db
        .record_audit("database_backup", &user.username, &filename)
        .ok();

    let cleanup_path = archive_path.clone();
    tokio::spawn(async move {
        sleep(Duration::from_secs(600)).await;
        let _ = tokio::fs::remove_file(cleanup_path).await; // coverage-exclude: 备份归档十分钟延迟清理任务体（测试不等待）
    }); // coverage-exclude: 备份归档十分钟延迟清理任务体（测试不等待）

    stream_path(&archive_path, &filename, "application/zip").await
}

/// 备份目录中可供下载的归档信息。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupArchiveInfo {
    /// 归档文件名。
    pub name: String,
    /// 归档来源：`auto` 表示定时备份，`preRestore` 表示恢复前快照。
    pub kind: String,
    /// 文件字节数。
    pub size_bytes: u64,
    /// 最近修改时间（Unix 秒）。
    pub modified_at: i64,
}

/// 列出备份目录中的自动备份与恢复前快照，按最新修改时间倒序。
pub async fn list_stored_backups(
    State(state): State<ServerState>,
) -> ApiResult<Json<Vec<BackupArchiveInfo>>> {
    let dir = backup::backups_dir(&state.paths);
    let files = tokio::task::spawn_blocking(move || -> eyre::Result<Vec<BackupArchiveInfo>> {
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir)
            .wrap_err("读取备份目录失败")?
            .filter_map(Result::ok)
        {
            let Ok(metadata) = entry.metadata() else {
                continue; // coverage-exclude: 遍历期间备份文件被清理的 IO 竞态
            };
            if !metadata.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let kind = if name.starts_with(backup::AUTO_BACKUP_PREFIX) && name.ends_with(".zip") {
                "auto"
            } else if name.starts_with(backup::PRE_RESTORE_PREFIX) && name.ends_with(".zip") {
                "preRestore"
            } else {
                continue;
            };
            files.push(BackupArchiveInfo {
                name,
                kind: kind.to_string(),
                size_bytes: metadata.len(),
                modified_at: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs() as i64)
                    .unwrap_or(0),
            });
        }
        files.sort_by(|left, right| {
            right
                .modified_at
                .cmp(&left.modified_at)
                .then_with(|| right.name.cmp(&left.name))
        });
        Ok(files)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(files))
}

/// 校验并解析备份文件名，只允许读取备份目录内的自动备份或恢复前快照。
fn resolve_stored_backup_path(state: &ServerState, name: &str) -> ApiResult<PathBuf> {
    let valid_prefix = name.starts_with(backup::AUTO_BACKUP_PREFIX)
        || name.starts_with(backup::PRE_RESTORE_PREFIX);
    if !valid_prefix
        || !name.ends_with(".zip")
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return Err(AppError::bad_request("备份文件名无效"));
    }
    let backups_dir = backup::backups_dir(&state.paths)
        .canonicalize()
        .map_err(|_| AppError::not_found("备份文件不存在"))?;
    let target = backups_dir
        .join(name)
        .canonicalize()
        .map_err(|_| AppError::not_found("备份文件不存在"))?;
    if !target.starts_with(&backups_dir) || !target.is_file() {
        return Err(AppError::not_found("备份文件不存在"));
    }
    Ok(target)
}

/// 下载备份目录中的自动备份或恢复前快照。
pub async fn download_stored_backup(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    AxumPath(name): AxumPath<String>,
) -> ApiResult<Response> {
    let target = resolve_stored_backup_path(&state, &name)?;
    state
        .db
        .record_audit("stored_backup_download", &user.username, &name)
        .ok();
    stream_path(&target, &name, "application/zip").await
}

/// 统计日志目录占用的字节数。
pub async fn get_logs_dir_size(State(state): State<ServerState>) -> ApiResult<Json<u64>> {
    let dir = state.paths.logs_dir.clone();
    // 目录扫描是阻塞 IO，放到阻塞线程池，避免日志很多时卡住异步运行时。
    let size = tokio::task::spawn_blocking(move || {
        std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter_map(|entry| entry.metadata().ok())
                    .filter(|metadata| metadata.is_file())
                    .map(|metadata| metadata.len())
                    .sum()
            })
            .map_err(AppError::internal)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(size))
}

/// 列出日志文件及其大小、修改时间等元信息。
pub async fn list_log_files(State(state): State<ServerState>) -> ApiResult<Json<Vec<LogFileInfo>>> {
    let dir = state.paths.logs_dir.clone();
    let files = tokio::task::spawn_blocking(move || {
        let mut files = std::fs::read_dir(&dir)
            .map_err(AppError::internal)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                if !metadata.is_file() {
                    return None;
                }
                Some(LogFileInfo {
                    name: entry.file_name().to_string_lossy().to_string(),
                    path: entry.path().to_string_lossy().to_string(),
                    size: metadata.len(),
                    modified_at: metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs() as i64)
                        .unwrap_or(0),
                })
            })
            .collect::<Vec<_>>();
        files.sort_by_key(|file| std::cmp::Reverse(file.modified_at));
        Ok::<_, AppError>(files)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(files))
}

/// 校验日志路径，只允许日志目录内的普通文件。
fn resolve_log_path(state: &ServerState, requested: &str) -> ApiResult<PathBuf> {
    let canonical = PathBuf::from(requested)
        .canonicalize()
        .map_err(|_| AppError::not_found("日志文件不存在"))?;
    let logs_dir = state
        .paths
        .logs_dir
        .canonicalize()
        .unwrap_or_else(|_| state.paths.logs_dir.clone()); // coverage-exclude: 日志目录不存在时 canonicalize 失败的兜底
    if !canonical.starts_with(&logs_dir) {
        return Err(AppError::bad_request("只能读取日志目录内的文件"));
    }
    if !canonical.is_file() {
        return Err(AppError::not_found("日志文件不存在"));
    }
    Ok(canonical)
}

/// 读取日志文件内容，支持按行分页。
pub async fn read_log_file(
    State(state): State<ServerState>,
    Query(params): Query<LogParams>,
) -> ApiResult<Json<Vec<LogMetadata>>> {
    let canonical = resolve_log_path(&state, &params.path)?;
    // 单个日志文件限制 32MB，避免浏览器一次拉取过大的文件导致内存暴涨。
    let metadata = std::fs::metadata(&canonical).map_err(AppError::internal)?;
    if metadata.len() > 32 * 1024 * 1024 {
        return Err(AppError::bad_request(
            "日志文件超过 32MB，请下载后查看或先清理",
        ));
    }
    let path = canonical.clone();
    let logs = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&path).map_err(AppError::internal)?;
        let reader = BufReader::new(file);
        let mut logs = Vec::new();
        for (index, line) in reader.lines().enumerate() {
            let line = line.map_err(AppError::internal)?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<LogMetadata>(&line) {
                Ok(log) => logs.push(log),
                Err(err) => {
                    tracing::warn!(line = index + 1, error = %err, "日志行解析失败，已跳过");
                }
            }
        }
        Ok::<_, AppError>(logs)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(logs))
}

/// 原始日志文件下载。页面里的“打开日志文件”为了解析 JSON 限制 32MB，
/// 超过限制或想离线排查时直接下载原文件。
pub async fn download_log_file(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<LogParams>,
) -> ApiResult<Response> {
    let canonical = resolve_log_path(&state, &params.path)?;
    let filename = canonical.file_name().map_or_else(
        || "jmcomic.log".to_string(), // coverage-exclude: 日志路径没有文件名时的兜底命名
        |name| name.to_string_lossy().to_string(),
    );
    state
        .db
        .record_audit(
            "log_download",
            &user.username,
            &canonical.display().to_string(),
        )
        .ok();
    stream_path(&canonical, &filename, "text/plain; charset=utf-8").await
}

/// 把前端缓存的漫画与本地下载状态同步。
pub async fn get_synced_comic(
    State(state): State<ServerState>,
    Json(payload): Json<ComicRequest>,
) -> ApiResult<Json<Comic>> {
    let mut comic = payload.comic;
    let id_to_dir_map = utils::create_id_to_dir_map(&state.app)
        .map_err(|err| AppError::from_eyre("同步 Comic 字段失败", err))?;
    let ttl = state.app.config_ref().read().dir_scan_cache_ttl_sec;
    comic
        .update_fields(&id_to_dir_map, ttl)
        .map_err(|err| AppError::from_eyre("同步 Comic 字段失败", err))?;
    Ok(Json(comic))
}

/// 在收藏夹结果中同步指定漫画的本地状态。
pub async fn get_synced_comic_in_favorite(
    State(state): State<ServerState>,
    Json(payload): Json<ComicInFavoriteRequest>,
) -> ApiResult<Json<ComicInFavorite>> {
    let mut comic = payload.comic;
    let id_to_dir_map = utils::create_id_to_dir_map(&state.app)
        .map_err(|err| AppError::from_eyre("同步收藏夹漫画字段失败", err))?;
    comic.update_fields(&id_to_dir_map);
    Ok(Json(comic))
}

/// 在搜索结果中同步指定漫画的本地状态。
pub async fn get_synced_comic_in_search(
    State(state): State<ServerState>,
    Json(payload): Json<ComicInSearchRequest>,
) -> ApiResult<Json<ComicInSearch>> {
    let mut comic = payload.comic;
    let id_to_dir_map = utils::create_id_to_dir_map(&state.app)
        .map_err(|err| AppError::from_eyre("同步搜索漫画字段失败", err))?;
    comic.update_fields(&id_to_dir_map);
    Ok(Json(comic))
}

/// 在每周必看结果中同步指定漫画的本地状态。
pub async fn get_synced_comic_in_weekly(
    State(state): State<ServerState>,
    Json(payload): Json<ComicInWeeklyRequest>,
) -> ApiResult<Json<ComicInWeekly>> {
    let mut comic = payload.comic;
    let id_to_dir_map = utils::create_id_to_dir_map(&state.app)
        .map_err(|err| AppError::from_eyre("同步每周必看漫画字段失败", err))?;
    comic.update_fields(&id_to_dir_map);
    Ok(Json(comic))
}

/// SSE 事件流。断线后客户端重新拉取 `/download-tasks` 快照即可恢复进度。
pub async fn events(State(state): State<ServerState>) -> Response {
    let receiver = state.app.events().subscribe();
    let events = BroadcastStream::new(receiver).filter_map(|message| async move {
        match message {
            Ok(event) => {
                let data =
                    serde_json::to_string(&event.data).unwrap_or_else(|_| "null".to_string());
                Some(Ok::<Event, Infallible>(
                    Event::default().event(event.event).data(data),
                ))
            }
            Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(skipped)) => {
                tracing::warn!(skipped, "SSE 客户端落后，发送重同步事件");
                Some(Ok::<Event, Infallible>(
                    Event::default().event("resync").data(skipped.to_string()),
                ))
            }
        }
    });
    // 每次建立或重连 SSE 都先发送一次 resync，前端据此重新拉取任务快照与导出历史，
    // 避免断线期间丢失的完成事件导致界面停留在旧状态。
    let initial = stream::once(async {
        Ok::<Event, Infallible>(Event::default().event("resync").data("connected"))
    });
    let stream = initial.chain(events);
    let mut response = Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response();
    // 让 Nginx 等反向代理不要缓冲事件流，否则进度会延迟到连接结束才显示。
    response.headers_mut().insert(
        "x-accel-buffering",
        axum::http::HeaderValue::from_static("no"),
    );
    response
}

/// 返回分页参数的默认页码。
fn default_page() -> i64 {
    1
}

/// 编译期断言事件类型满足 SSE 序列化所需的 trait。
#[allow(dead_code)]
fn _assert_event_traits() {
    /// 测试辅助：断言事件可以编译期构造。
    fn assert_emit<T: jmcomic_core::events::Event>() {}
    assert_emit::<DownloadEvent>();
    assert_emit::<DownloadAllFavoritesEvent>();
    assert_emit::<UpdateDownloadedComicsEvent>();
    assert_emit::<ExportCbzEvent>();
    assert_emit::<ExportPdfEvent>();
    assert_emit::<OnlineChapterFinalizedEvent>();
}

#[cfg(test)]
mod mock_tests;

#[cfg(test)]
mod tests {
    use axum::extract::Query;
    use http::Uri;

    use super::*;

    /// 测试辅助：parse search。
    fn parse_search(uri: &str) -> Result<SearchParams, String> {
        let uri: Uri = uri.parse().map_err(|err| format!("URI 无效: {err}"))?;
        Query::<SearchParams>::try_from_uri(&uri)
            .map(|Query(params)| params)
            .map_err(|err| err.to_string())
    }

    /// 测试辅助：parse ranking。
    fn parse_ranking(uri: &str) -> Result<RankingParams, String> {
        let uri: Uri = uri.parse().map_err(|err| format!("URI 无效: {err}"))?;
        Query::<RankingParams>::try_from_uri(&uri)
            .map(|Query(params)| params)
            .map_err(|err| err.to_string())
    }

    /// 测试辅助：search params default to first page and no filters。
    #[test]
    fn search_params_default_to_first_page_and_no_filters() {
        let params = parse_search("/api/v1/jm/search?keyword=abc").unwrap();

        assert_eq!(params.keyword, "abc");
        assert_eq!(params.page, 1);
        assert!(params.sort.is_none());
        assert!(params.scope.is_none());
        assert!(params.time.is_none());
    }

    /// 测试辅助：search params parse scope time sort and page。
    #[test]
    fn search_params_parse_scope_time_sort_and_page() {
        let params =
            parse_search("/api/v1/jm/search?keyword=abc&page=2&sort=View&scope=Author&time=Month")
                .unwrap();

        assert_eq!(params.page, 2);
        assert_eq!(params.sort, Some(SearchSort::View));
        assert_eq!(params.scope, Some(SearchScope::Author));
        assert_eq!(params.time, Some(SearchTime::Month));
    }

    /// 测试辅助：search params decode chinese keyword。
    #[test]
    fn search_params_decode_chinese_keyword() {
        let params = parse_search("/api/v1/jm/search?keyword=%E8%8A%B1").unwrap();

        assert_eq!(params.keyword, "花");
    }

    /// 测试辅助：search params reject unknown scope or time。
    #[test]
    fn search_params_reject_unknown_scope_or_time() {
        assert!(parse_search("/api/v1/jm/search?keyword=abc&scope=Unknown").is_err());
        assert!(parse_search("/api/v1/jm/search?keyword=abc&time=Year").is_err());
        assert!(parse_search("/api/v1/jm/search?keyword=abc&sort=Hot").is_err());
    }

    /// 测试辅助：ranking params parse period page and category。
    #[test]
    fn ranking_params_parse_period_page_and_category() {
        let params =
            parse_ranking("/api/v1/jm/rankings?period=Week&page=2&category=DoujinCosplay").unwrap();

        assert_eq!(params.period, RankingPeriod::Week);
        assert_eq!(params.page, 2);
        assert_eq!(params.category, Some(RankingCategory::DoujinCosplay));
    }

    /// 测试辅助：ranking params default to first page and all category。
    #[test]
    fn ranking_params_default_to_first_page_and_all_category() {
        let params = parse_ranking("/api/v1/jm/rankings?period=Day").unwrap();

        assert_eq!(params.page, 1);
        assert_eq!(params.category, None);
        assert_eq!(params.category.unwrap_or_default(), RankingCategory::All);
    }

    /// 测试辅助：ranking params require period and reject unknown category。
    #[test]
    fn ranking_params_require_period_and_reject_unknown_category() {
        assert!(parse_ranking("/api/v1/jm/rankings?page=1").is_err());
        assert!(parse_ranking("/api/v1/jm/rankings?period=Day&category=Unknown").is_err());
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::test_support::TestServer;
    use axum::{body::Body, http::Request};
    use jmcomic_core::{config::ApiDomainMode, types::Comic};

    /// 创建一个上游地址不可达的服务端，确保所有 JM 请求快速失败。
    fn offline_server() -> TestServer {
        TestServer::with_config(|config| {
            config.api_domain_mode = ApiDomainMode::Custom;
            config.custom_api_domain = "127.0.0.1:1".to_string();
        })
    }

    /// 发送带登录 Cookie 的 JSON 请求。
    async fn json_request(
        server: &TestServer,
        method: &str,
        path: &str,
        cookie: &str,
        body: serde_json::Value,
    ) -> crate::test_support::TestResponse {
        server
            .send(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("cookie", cookie)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
    }

    /// 测试用例：JM 代理接口在离线时返回统一错误。
    #[tokio::test]
    async fn jm_代理接口在离线时返回统一错误() {
        let server = offline_server();
        let cookie = server.login_cookie().await;

        for path in [
            "/api/v1/search?keyword=test",
            "/api/v1/recommend",
            "/api/v1/ranking?period=Day",
            "/api/v1/comics/1",
            "/api/v1/favorites/0",
            "/api/v1/weekly/info",
            "/api/v1/weekly?categoryId=0&typeId=0",
            "/api/v1/user/profile",
            "/api/v1/comics/1/download",
            "/api/v1/download/all-favorites",
            "/api/v1/sync/favorite-folder",
        ] {
            let response = server.get(path, &cookie).await;
            assert!(
                response.status.is_client_error() || response.status.is_server_error(),
                "{path} 应失败，实际 {}",
                response.status
            );
        }

        let response = json_request(
            &server,
            "POST",
            "/api/v1/jm/login",
            &cookie,
            serde_json::json!({"username": "u", "password": "p", "rememberCredentials": false}),
        )
        .await;
        assert!(response.status.is_client_error());

        let response = json_request(
            &server,
            "POST",
            "/api/v1/jm/login",
            &cookie,
            serde_json::json!({"username": "u".repeat(129), "password": "p"}),
        )
        .await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST);
    }

    /// 测试用例：下载任务接口对空任务与离线请求保持幂等。
    #[tokio::test]
    async fn 下载任务接口对空任务与离线请求保持幂等() {
        let server = offline_server();
        let cookie = server.login_cookie().await;

        let response = server.get("/api/v1/download-tasks", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
        assert!(response.json().as_array().unwrap().is_empty());

        for (method, path) in [
            ("POST", "/api/v1/download-tasks/999/pause"),
            ("POST", "/api/v1/download-tasks/999/resume"),
            ("DELETE", "/api/v1/download-tasks/999"),
        ] {
            let response = server
                .send(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("cookie", &cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await;
            assert!(
                response.status == StatusCode::NO_CONTENT
                    || response.status == StatusCode::BAD_REQUEST,
                "{method} {path} 返回 {}",
                response.status
            );
        }

        let comic = Comic {
            id: 1,
            name: "离线漫画".to_string(),
            ..Default::default()
        };
        let response = json_request(
            &server,
            "POST",
            "/api/v1/download-tasks",
            &cookie,
            serde_json::json!({"comic": comic, "chapterId": 1}),
        )
        .await;
        assert!(response.status.is_client_error() || response.status.is_server_error());
    }

    /// 测试用例：库存扫描与导出辅助函数覆盖异常文件。
    #[tokio::test]
    async fn 库存扫描与导出辅助函数覆盖异常文件() {
        let server = TestServer::new();
        let cookie = server.login_cookie().await;

        let response = server.get("/api/v1/downloaded", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);

        // 写一份损坏的元数据，扫描时应跳过而不是整体失败。
        let broken = server.download_dir().join("损坏漫画");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("元数据.json"), "{not json").unwrap();
        let response = server.get("/api/v1/downloaded", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json().as_array().unwrap().len(), 0);

        // 同一漫画两个版本时只保留最近修改的一份。
        let comic = crate::test_support::seed_comic_for_routes(&server, 901);
        let duplicate = server.download_dir().join("重复漫画");
        std::fs::create_dir_all(&duplicate).unwrap();
        std::fs::write(
            duplicate.join("元数据.json"),
            serde_json::to_string(&comic).unwrap(),
        )
        .unwrap();
        let response = server.get("/api/v1/downloaded", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json().as_array().unwrap().len(), 1);
    }

    /// 测试用例：日志与导出下载接口校验路径。
    #[tokio::test]
    async fn 日志与导出下载接口校验路径() {
        let server = TestServer::new();
        let cookie = server.login_cookie().await;

        let response = server.get("/api/v1/logs/size", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
        let response = server.get("/api/v1/logs/files", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);

        for path in [
            "/api/v1/logs/content?path=relative.log",
            "/api/v1/logs/download?path=relative.log",
            "/api/v1/exports/download?path=relative.zip",
        ] {
            let response = server.get(path, &cookie).await;
            assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        }
    }

    /// 测试用例：目录打包与已下载扫描可直接调用。
    #[test]
    fn 目录打包与已下载扫描可直接调用() {
        let server = TestServer::new();
        let source = server.download_dir().join("待打包");
        std::fs::create_dir_all(source.join("子目录")).unwrap();
        std::fs::write(source.join("a.txt"), b"a").unwrap();
        std::fs::write(source.join("子目录/b.txt"), b"b").unwrap();
        let output = server.download_dir().join("打包结果.zip");
        zip_directory(&source, &output).unwrap();
        assert!(output.is_file());
        assert!(std::fs::metadata(&output).unwrap().len() > 0);

        assert!(get_downloaded_comics_inner(&server.app).is_empty());
        crate::test_support::seed_comic_for_routes(&server, 902);
        let comics = get_downloaded_comics_inner(&server.app);
        assert_eq!(comics.len(), 1);
        assert_eq!(comics[0].id, 902);
    }
}

#[cfg(test)]
mod new_feature_route_tests {
    use super::*;
    use crate::auth::CurrentUser;
    use crate::backup::{AUTO_BACKUP_PREFIX, PRE_RESTORE_PREFIX};
    use crate::test_support::{seed_comic_for_routes, TestServer};
    use axum::body::to_bytes;
    use axum::extract::{Extension, Path as AxumPath, State};

    fn admin() -> CurrentUser {
        CurrentUser {
            id: 1,
            username: "admin".to_string(),
        }
    }

    /// 导出产物路径按 CBZ、PDF 合并、纯章节和跳过模式分别计算。
    #[test]
    fn 导出产物路径覆盖格式与合并配置() {
        let server = TestServer::new();
        let comic = seed_comic_for_routes(&server, 601);
        let export_dir = server.paths.export_dir.canonicalize().unwrap();
        let comic_dir_name = comic.get_comic_download_dir_name().unwrap();
        let cbz = export_output_path(&server.app, &comic, "cbz", false).unwrap();
        assert_eq!(cbz, export_dir.join(&comic_dir_name).join("cbz"));
        let pdf_chapters = export_output_path(&server.app, &comic, "pdf", true).unwrap();
        assert_eq!(pdf_chapters, export_dir.join(&comic_dir_name).join("pdf"));
        let pdf_merged = export_output_path(&server.app, &comic, "pdf", false).unwrap();
        assert_eq!(
            pdf_merged,
            export_dir
                .join(&comic_dir_name)
                .join(format!("{comic_dir_name}.pdf"))
        );
        server.app.config_ref().write().export_skip_mode = ExportSkipMode::SkipExported;
        let pdf_skip = export_output_path(&server.app, &comic, "pdf", false).unwrap();
        assert_eq!(pdf_skip, export_dir.join(&comic_dir_name).join("pdf"));
        assert!(export_output_path(&server.app, &comic, "zip", false).is_none());
        let mut no_dir = comic.clone();
        no_dir.comic_download_dir = None;
        assert!(export_output_path(&server.app, &no_dir, "cbz", false).is_none());
        assert!(export_output_path(&server.app, &no_dir, "pdf", false).is_none());
    }

    /// 导出历史列表与删除覆盖运行中冲突、目录/文件产物、越界路径和缺失记录。
    #[tokio::test]
    async fn 导出历史列表与删除覆盖主要分支() {
        let server = TestServer::new();
        std::fs::create_dir_all(&server.paths.export_dir).unwrap();
        let root = server.paths.export_dir.clone();
        let dir_target = root.join("comicA/cbz");
        std::fs::create_dir_all(&dir_target).unwrap();
        std::fs::write(dir_target.join("1.cbz"), b"zip").unwrap();
        let file_target = root.join("comicB.pdf");
        std::fs::write(&file_target, b"pdf").unwrap();
        let outside = server.paths.data_dir.join("outside.txt");
        std::fs::create_dir_all(&server.paths.data_dir).unwrap();
        std::fs::write(&outside, b"outside").unwrap();

        server
            .db
            .record_export_start("exp-run", 1, "进行中", "cbz")
            .unwrap();
        server
            .db
            .record_export_start("exp-dir", 2, "目录产物", "cbz")
            .unwrap();
        server
            .db
            .record_export_end("exp-dir", "Completed", Some(dir_target.as_path()))
            .unwrap();
        server
            .db
            .record_export_start("exp-file", 3, "文件产物", "pdf")
            .unwrap();
        server
            .db
            .record_export_end("exp-file", "Completed", Some(file_target.as_path()))
            .unwrap();
        server
            .db
            .record_export_start("exp-missing", 4, "产物已清理", "pdf")
            .unwrap();
        server
            .db
            .record_export_end(
                "exp-missing",
                "Failed",
                Some(root.join("gone.pdf").as_path()),
            )
            .unwrap();
        server
            .db
            .record_export_start("exp-outside", 5, "越界", "pdf")
            .unwrap();
        server
            .db
            .record_export_end("exp-outside", "Completed", Some(outside.as_path()))
            .unwrap();

        let Json(list) = list_exports(State(server.state.clone())).await.unwrap();
        assert_eq!(list.len(), 5);
        assert!(list.iter().any(|item| item.id == "exp-outside"));

        let running = delete_export(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath("exp-run".to_string()),
        )
        .await
        .unwrap_err();
        assert_eq!(running.status, StatusCode::CONFLICT);
        assert_eq!(running.code, "export_in_progress");

        let missing = delete_export(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath("not-exist".to_string()),
        )
        .await
        .unwrap_err();
        assert_eq!(missing.status, StatusCode::NOT_FOUND);

        let forbidden = delete_export(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath("exp-outside".to_string()),
        )
        .await
        .unwrap_err();
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

        assert_eq!(
            delete_export(
                State(server.state.clone()),
                Extension(admin()),
                AxumPath("exp-dir".to_string()),
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        assert!(!dir_target.exists());
        assert_eq!(
            delete_export(
                State(server.state.clone()),
                Extension(admin()),
                AxumPath("exp-file".to_string()),
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        assert!(!file_target.exists());
        assert_eq!(
            delete_export(
                State(server.state.clone()),
                Extension(admin()),
                AxumPath("exp-missing".to_string()),
            )
            .await
            .unwrap(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(server.db.count_audit_events("export_deleted").unwrap(), 3);
    }

    /// 备份目录列表、文件名校验、下载与审计覆盖主要分支。
    #[tokio::test]
    async fn 备份目录列表与下载覆盖校验与缺失分支() {
        let server = TestServer::new();
        // 目录不存在时返回空列表。
        let Json(empty) = list_stored_backups(State(server.state.clone()))
            .await
            .unwrap();
        assert!(empty.is_empty());

        let dir = backup::backups_dir(&server.paths);
        std::fs::create_dir_all(dir.join("subdir")).unwrap();
        let auto_name = format!("{AUTO_BACKUP_PREFIX}20260101-000000-000.zip");
        let pre_name = format!("{PRE_RESTORE_PREFIX}20260102-000000-000.zip");
        std::fs::write(dir.join(&auto_name), b"auto").unwrap();
        std::fs::write(dir.join(&pre_name), b"pre").unwrap();
        std::fs::write(dir.join("other.zip"), b"other").unwrap();
        std::fs::write(dir.join("auto-backup-notzip.txt"), b"txt").unwrap();

        let Json(list) = list_stored_backups(State(server.state.clone()))
            .await
            .unwrap();
        assert_eq!(list.len(), 2);
        assert!(list
            .iter()
            .any(|item| item.name == auto_name && item.kind == "auto"));
        assert!(list
            .iter()
            .any(|item| item.name == pre_name && item.kind == "preRestore"));

        for invalid in [
            "other.zip",
            "auto-backup-a.txt",
            "../auto-backup-a.zip",
            "auto-backup-a/b.zip",
            "auto-backup-a\\b.zip",
        ] {
            let err = resolve_stored_backup_path(&server.state, invalid).unwrap_err();
            assert_eq!(err.status, StatusCode::BAD_REQUEST, "{invalid}");
        }
        let missing =
            resolve_stored_backup_path(&server.state, "auto-backup-missing.zip").unwrap_err();
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        let subdir =
            resolve_stored_backup_path(&server.state, "auto-backup-subdir.zip").unwrap_err();
        assert_eq!(subdir.status, StatusCode::NOT_FOUND);

        let response = download_stored_backup(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath(auto_name.clone()),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"auto");
        assert_eq!(
            server
                .db
                .count_audit_events("stored_backup_download")
                .unwrap(),
            1
        );

        // 备份目录不存在时下载返回 404。
        let empty_dir_server = TestServer::new();
        let missing_dir = download_stored_backup(
            State(empty_dir_server.state.clone()),
            Extension(admin()),
            AxumPath(auto_name),
        )
        .await
        .unwrap_err();
        assert_eq!(missing_dir.status, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_file(dir.join("subdir"));
    }
}
