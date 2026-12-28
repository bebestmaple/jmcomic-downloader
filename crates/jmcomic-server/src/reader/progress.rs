use super::*;

/// 阅读进度响应。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingProgressResponse {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    /// 是否已完成。
    pub completed: bool,
    /// 更新时间。
    pub updated_at: i64,
}

impl From<ReadingProgressRow> for ReadingProgressResponse {
    /// 把阅读进度数据库行转换为领域对象。
    fn from(row: ReadingProgressRow) -> Self {
        Self {
            comic_id: row.comic_id,
            chapter_id: row.chapter_id,
            page: row.page,
            page_count: row.page_count,
            completed: row.completed,
            updated_at: row.updated_at,
        }
    }
}

/// 读取阅读进度的查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressQuery {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
}

/// 按漫画批量查询阅读进度的查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicProgressQuery {
    /// 漫画 ID。
    pub comic_id: i64,
}

/// 保存阅读进度的请求体。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProgressRequest {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    #[serde(default)]
    /// 是否已完成。
    pub completed: Option<bool>,
    #[serde(default)]
    /// 漫画名称，供未下载章节进入书架续读。
    pub comic_name: Option<String>,
    #[serde(default)]
    /// 章节标题，供未下载章节进入书架续读。
    pub chapter_title: Option<String>,
}

/// 继续阅读列表的查询参数。
#[derive(Debug, Deserialize)]
pub struct ContinueQuery {
    #[serde(default = "default_continue_limit")]
    /// 单页数量限制。
    pub limit: i64,
    #[serde(default)]
    /// 上一页返回的游标；为空表示从第一页开始。
    pub cursor: Option<String>,
}

/// 默认继续阅读列表条数。
pub(super) fn default_continue_limit() -> i64 {
    12
}

/// 继续阅读条目。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueReadingItem {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 漫画名称。
    pub comic_name: String,
    /// 封面地址。
    pub cover_url: String,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 章节标题。
    pub chapter_title: String,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    /// 更新时间。
    pub updated_at: i64,
    /// 是否是未下载章节的在线阅读记录。
    pub online: bool,
}

/// 继续阅读分页结果。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueReadingPage {
    /// 当前页条目。
    pub items: Vec<ContinueReadingItem>,
    /// 是否还有下一页。判断依据是数据库候选行是否取满一页，
    /// 因此即使本页有条目因文件缺失被过滤，也不会提前结束。
    pub has_more: bool,
    /// 下一页游标；没有下一页时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// 读取指定漫画章节的阅读进度。
pub async fn get_progress(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ProgressQuery>,
) -> ApiResult<Json<Option<ReadingProgressResponse>>> {
    let progress = state
        .db
        .get_reading_progress(user.id, query.comic_id, query.chapter_id)
        .map_err(AppError::internal)?;
    Ok(Json(progress.map(Into::into)))
}

/// 批量读取指定漫画所有章节的阅读进度，供章节列表标记已读与续读入口。
pub async fn get_comic_progress(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ComicProgressQuery>,
) -> ApiResult<Json<Vec<ReadingProgressResponse>>> {
    if query.comic_id <= 0 {
        return Err(AppError::bad_request("漫画 ID 无效"));
    }
    let rows = state
        .db
        .list_reading_progress_for_comic(user.id, query.comic_id)
        .map_err(AppError::internal)?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// 保存阅读进度。翻页时前端会节流调用，不要求每次滚动都写库。
pub async fn save_progress(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Json(payload): Json<SaveProgressRequest>,
) -> ApiResult<Json<ReadingProgressResponse>> {
    if payload.comic_id <= 0 || payload.chapter_id <= 0 {
        return Err(AppError::bad_request("漫画或章节 ID 无效"));
    }
    if payload.page_count <= 0 || payload.page_count > 100_000 {
        return Err(AppError::bad_request("页面总数无效"));
    }
    if !(0..=payload.page_count).contains(&payload.page) {
        return Err(AppError::bad_request("页码超出范围"));
    }

    let completed = payload
        .completed
        .unwrap_or(payload.page >= payload.page_count && payload.page > 0);
    // “标记已读”可以只传 completed=true，页码会归一化到最后一页。
    let page = if completed {
        payload.page_count
    } else {
        payload.page
    };
    let comic_name = normalize_progress_meta(payload.comic_name, "漫画名称")?;
    let chapter_title = normalize_progress_meta(payload.chapter_title, "章节标题")?;
    let progress = state
        .db
        .save_reading_progress_with_meta(
            user.id,
            payload.comic_id,
            payload.chapter_id,
            page,
            payload.page_count,
            completed,
            comic_name.as_deref(),
            chapter_title.as_deref(),
        )
        .map_err(AppError::internal)?;
    Ok(Json(progress.into()))
}

/// 规范化续读展示用的名称字段：空白视为未提供，过长直接拒绝。
pub(super) fn normalize_progress_meta(
    value: Option<String>,
    field: &str,
) -> Result<Option<String>, AppError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > 512 {
        return Err(AppError::bad_request(format!("{field}过长")));
    }
    Ok(Some(trimmed.to_string()))
}

/// 返回最近阅读的漫画和章节，供书架游标分页加载。
pub async fn continue_reading(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ContinueQuery>,
) -> ApiResult<Json<ContinueReadingPage>> {
    // 单页最多 100 本，书架默认每页 50 本；更多记录通过游标继续取，
    // 避免低配设备一次性读取并渲染整个阅读历史。
    let limit = query.limit.clamp(1, 100);
    let cursor = query
        .cursor
        .as_deref()
        .filter(|raw| !raw.is_empty())
        .map(parse_continue_cursor)
        .transpose()?;
    // 多取一条候选记录，用于准确判断是否还有下一页；返回给前端的仍只有一页。
    let candidate_limit = (limit + 1).min(101);
    let mut rows = state
        .db
        .recent_reading_progress(user.id, candidate_limit, cursor)
        .map_err(AppError::internal)?;
    let has_more = rows.len() as i64 > limit;
    if has_more {
        rows.truncate(limit as usize);
    }
    let next_cursor = has_more
        .then(|| {
            rows.last()
                .map(|row| encode_continue_cursor(row.updated_at, row.comic_id))
        })
        .flatten();
    if rows.is_empty() {
        return Ok(Json(ContinueReadingPage {
            items: Vec::new(),
            has_more: false,
            next_cursor: None,
        }));
    }

    let app = state.app.clone();
    let items =
        tokio::task::spawn_blocking(move || build_continue_items(&app, rows, limit as usize))
            .await
            .map_err(AppError::internal)??;
    Ok(Json(ContinueReadingPage {
        items,
        has_more,
        next_cursor,
    }))
}

/// 把阅读记录位置编码成不透明游标。保持简单：时间戳和漫画 ID 都是数字。
pub(super) fn encode_continue_cursor(updated_at: i64, comic_id: i64) -> String {
    format!("{updated_at}:{comic_id}")
}

/// 解析书架游标，非法格式返回 400，而不是静默回到第一页。
pub(super) fn parse_continue_cursor(raw: &str) -> Result<(i64, i64), AppError> {
    let (updated_at, comic_id) = raw
        .split_once(':')
        .ok_or_else(|| AppError::bad_request("书架分页游标格式无效"))?;
    let updated_at = updated_at
        .parse::<i64>()
        .map_err(|_| AppError::bad_request("书架分页游标格式无效"))?;
    let comic_id = comic_id
        .parse::<i64>()
        .map_err(|_| AppError::bad_request("书架分页游标格式无效"))?;
    if updated_at <= 0 || comic_id <= 0 {
        return Err(AppError::bad_request("书架分页游标格式无效"));
    }
    Ok((updated_at, comic_id))
}

/// 把阅读进度行转换为继续阅读条目。
pub(super) fn build_continue_items(
    app: &AppHandle,
    rows: Vec<ReadingProgressRow>,
    limit: usize,
) -> ApiResult<Vec<ContinueReadingItem>> {
    let id_to_dir_map = utils::create_id_to_dir_map(app).map_err(AppError::internal)?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    let root = download_root(app);
    let export_root = export_root(app);
    let mut seen_comics = std::collections::HashSet::new();
    let mut items = Vec::new();

    for row in rows {
        // 同一本漫画只保留最近的一章，避免“继续阅读”被同一本漫画刷屏。
        if !seen_comics.insert(row.comic_id) {
            continue;
        }
        let mut item = None;
        if let Some(comic_dir) = id_to_dir_map.get(&row.comic_id) {
            let metadata_path = comic_dir.join("元数据.json");
            if let Ok(comic) = Comic::from_metadata(&metadata_path, cache_ttl_sec) {
                if let Some(chapter) = comic
                    .chapter_infos
                    .iter()
                    .find(|chapter| chapter.chapter_id == row.chapter_id)
                {
                    // 元数据里的 `is_cbz_exported` 只是“曾经导出成功”的标记，用户删掉或移动归档后
                    // 仍会为真。这里按真实文件再确认一次，避免继续阅读点进去才 404。
                    if chapter_is_readable(app, &comic, chapter, &root, &export_root) {
                        item = Some(ContinueReadingItem {
                            comic_id: row.comic_id,
                            comic_name: comic.name.clone(),
                            cover_url: format!("/api/v1/library/comics/{}/cover", row.comic_id),
                            chapter_id: row.chapter_id,
                            chapter_title: chapter.chapter_title.clone(),
                            page: row.page,
                            page_count: row.page_count,
                            updated_at: row.updated_at,
                            online: false,
                        });
                    }
                }
            }
        }
        // 本地没有可读文件时，只要阅读时记下了名称，就可以按在线阅读记录继续。
        if item.is_none() {
            if let (Some(comic_name), Some(chapter_title)) =
                (row.comic_name.as_deref(), row.chapter_title.as_deref())
            {
                if !comic_name.trim().is_empty() && !chapter_title.trim().is_empty() {
                    item = Some(ContinueReadingItem {
                        comic_id: row.comic_id,
                        comic_name: comic_name.to_string(),
                        cover_url: crate::online_reader::online_cover_url(row.comic_id),
                        chapter_id: row.chapter_id,
                        chapter_title: chapter_title.to_string(),
                        page: row.page,
                        page_count: row.page_count,
                        updated_at: row.updated_at,
                        online: true,
                    });
                }
            }
        }
        let Some(item) = item else {
            continue;
        };
        items.push(item);
        if items.len() >= limit {
            break;
        }
    }
    Ok(items)
}

/// 章节是否真的有可读页面：目录里有图片，或者能找到对应的 CBZ/ZIP。
///
/// 只做一次目录项枚举和少量 `canonicalize`，不递归扫描图片，适合在列表接口里逐章判断。
pub(super) fn chapter_is_readable(
    app: &AppHandle,
    comic: &Comic,
    chapter: &jmcomic_core::types::ChapterInfo,
    download_root: &Path,
    export_root: &Path,
) -> bool {
    let has_directory_pages = chapter
        .chapter_download_dir
        .as_ref()
        .and_then(|dir| check_dir_under_root(download_root, dir).ok())
        .is_some_and(|dir| directory_has_pages(&dir));
    has_directory_pages
        || resolve_chapter_archive_path(app, comic, chapter, download_root, export_root).is_some()
}
