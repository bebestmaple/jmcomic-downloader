// @ts-nocheck
// 本文件由桌面版 tauri-specta 生成，Web 版已改为手写 fetch/SSE 适配层。

/** user-defined commands **/


/** 服务端命令集合，所有方法通过统一的 fetch 适配层调用后端。 */
export const commands = {
/** 桌面版遗留的问候命令，Web 端仅保留占位。 */
async greet(name: string) : Promise<string> {
    return await TAURI_INVOKE("greet", { name });
},
/** 读取服务端配置（敏感字段已脱敏）。 */
async getConfig() : Promise<Config> {
    return await TAURI_INVOKE("get_config");
},
/** 保存配置；成功后返回 `null`。 */
async saveConfig(config: Config) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("save_config", { config }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 登录 JM 上游账号，可选择记住凭据。 */
async login(username: string, password: string, rememberCredentials = false) : Promise<Result<GetUserProfileRespData, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("login", { username, password, rememberCredentials }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 按关键词、分页、排序、范围和时间搜索漫画。 */
async search(keyword: string, page: number, sort: SearchSort, scope: SearchScope, time: SearchTime) : Promise<Result<SearchResultVariant, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("search", { keyword, page, sort, scope, time }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取编辑精选推荐。 */
async getRecommend() : Promise<Result<SearchResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_recommend") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取排行榜。 */
async getRanking(period: RankingPeriod, page: number, category: RankingCategory) : Promise<Result<SearchResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_ranking", { period, page, category }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取漫画详情和章节列表。 */
async getComic(aid: number) : Promise<Result<Comic, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_comic", { aid }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 分页获取收藏夹。 */
async getFavoriteFolder(folderId: number, page: number, sort: FavoriteSort) : Promise<Result<GetFavoriteResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_favorite_folder", { folderId, page, sort }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取每周必看的档期和分类。 */
async getWeeklyInfo() : Promise<Result<GetWeeklyInfoRespData, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_weekly_info") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 按档期和分类获取每周必看漫画。 */
async getWeekly(categoryId: string, typeId: string) : Promise<Result<GetWeeklyResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_weekly", { categoryId, typeId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取当前 JM 用户资料。 */
async getUserProfile() : Promise<Result<GetUserProfileRespData, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_user_profile") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 创建单个章节下载任务。 */
async createDownloadTask(comic: Comic, chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("create_download_task", { comic, chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 批量创建章节下载任务。 */
async createDownloadTasks(comic: Comic, chapterIds: number[]) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("create_download_tasks", { comic, chapterIds }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 暂停指定章节的下载任务。 */
async pauseDownloadTask(chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("pause_download_task", { chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 继续指定章节的下载任务。 */
async resumeDownloadTask(chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("resume_download_task", { chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 删除指定章节的下载任务。 */
async deleteDownloadTask(chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("delete_download_task", { chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 下载整本漫画，可指定章节集合。 */
async downloadComic(aid: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("download_comic", { aid }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 后台创建收藏夹全部漫画的下载任务。 */
async downloadAllFavorites() : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("download_all_favorites") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 后台刷新本地库存漫画的章节状态。 */
async updateDownloadedComics() : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("update_downloaded_comics") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 桌面版遗留：在文件管理器中显示路径，Web 端为空实现。 */
async showPathInFileManager(path: string) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("show_path_in_file_manager", { path }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 同步收藏夹并返回最新结果。 */
async syncFavoriteFolder() : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("sync_favorite_folder") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 检查已下载漫画是否有更新；`force` 为真时忽略冷却。 */
async checkDownloadedUpdates(force = false) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("check_downloaded_updates", { force }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 读取已保存的更新检查结果。 */
async getDownloadedUpdates() : Promise<ComicUpdateStatus[]> {
    return await TAURI_INVOKE("get_downloaded_updates");
},
/** 获取本地已下载漫画列表。 */
async getDownloadedComics() : Promise<Comic[]> {
    return await TAURI_INVOKE("get_downloaded_comics");
},
/** 获取单本本地漫画；书架续读用它避免扫描整个库存。 */
async getLibraryComic(comicId: number) : Promise<Comic> {
    return await TAURI_INVOKE("get_library_comic", { comicId });
},
/** 删除已下载的整本漫画及其本地文件。 */
async deleteDownloadedComic(comicId: number) : Promise<DeleteDownloadResult> {
    return await TAURI_INVOKE("delete_downloaded_comic", { comicId });
},
/** 删除已下载漫画中的指定章节。 */
async deleteDownloadedChapter(comicId: number, chapterId: number) : Promise<DeleteDownloadResult> {
    return await TAURI_INVOKE("delete_downloaded_chapter", { comicId, chapterId });
},
/** 获取本地已下载/归档章节的阅读页清单。 */
async getReaderPages(comicId: number, chapterId: number, signal?: AbortSignal) : Promise<PageList> {
    return await TAURI_INVOKE("get_reader_pages", { comicId, chapterId }, signal);
},
/** 获取未下载章节的在线阅读页清单；已读页面会边看边保存到下载目录，但不创建下载任务。 */
async getOnlineReaderPages(comicId: number, chapterId: number, signal?: AbortSignal) : Promise<PageList> {
    return await TAURI_INVOKE("get_online_reader_pages", { comicId, chapterId }, signal);
},
/** 读取指定章节的阅读进度。 */
async getReadingProgress(comicId: number, chapterId: number) : Promise<ReadingProgress | null> {
    return await TAURI_INVOKE("get_reading_progress", { comicId, chapterId });
},
/** 保存指定章节的阅读进度，可附带续读所需的漫画与章节名称；`keepalive` 用于页面关闭时尽力提交。 */
async saveReadingProgress(comicId: number, chapterId: number, page: number, pageCount: number, completed?: boolean, comicName?: string, chapterTitle?: string, keepalive = false) : Promise<ReadingProgress> {
    return await TAURI_INVOKE("save_reading_progress", { comicId, chapterId, page, pageCount, completed, comicName, chapterTitle, keepalive });
},
/** 按漫画批量读取所有章节的阅读进度。 */
async getComicProgress(comicId: number) : Promise<ReadingProgress[]> {
    return await TAURI_INVOKE("get_comic_progress", { comicId });
},
/** 获取最近阅读列表，使用游标分页。 */
async getContinueReading(limit = 12, cursor?: string) : Promise<ContinueReadingPage> {
    return await TAURI_INVOKE("get_continue_reading", { limit, cursor });
},
/** 把整本漫画导出为 CBZ。 */
async exportCbz(comic: Comic) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_cbz", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 把整本漫画导出为 PDF。 */
async exportPdf(comic: Comic) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_pdf", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 把指定章节导出为 CBZ。 */
async exportCbzChapters(comic: Comic, chapterIds: number[]) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_cbz_chapters", { comic, chapterIds }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 把指定章节导出为 PDF。 */
async exportPdfChapters(comic: Comic, chapterIds: number[]) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_pdf_chapters", { comic, chapterIds }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取最近的导出任务历史，支持刷新与 SSE 重连后恢复导出中心。 */
async listExports() : Promise<ExportTaskRecord[]> {
    return await TAURI_INVOKE("list_exports");
},
/** 删除一条已结束的导出记录，并清理其位于导出目录内的产物。 */
async deleteExport(exportId: string) : Promise<void> {
    return await TAURI_INVOKE("delete_export", { exportId });
},
/** 检查指定本地漫画的章节完整性（空目录、缺页或损坏图片）。 */
async checkComicIntegrity(comicId: number) : Promise<ComicIntegrityReport> {
    return await TAURI_INVOKE("check_comic_integrity", { comicId });
},
/** 列出备份目录中的自动备份与恢复前快照。 */
async listStoredBackups() : Promise<BackupArchiveInfo[]> {
    return await TAURI_INVOKE("list_stored_backups");
},
/** 获取各数据目录的存储占用概览。 */
async getStorageOverview() : Promise<StorageOverview> {
    return await TAURI_INVOKE("get_storage_overview");
},
/** 手动按保留策略清理临时文件、过期导出、日志与阅读缓存。 */
async cleanupStorage() : Promise<CleanupReport> {
    return await TAURI_INVOKE("cleanup_storage");
},
/** 统计日志目录占用空间。 */
async getLogsDirSize() : Promise<Result<number, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_logs_dir_size") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 同步单本漫画的本地下载状态。 */
async getSyncedComic(comic: Comic) : Promise<Result<Comic, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 同步收藏夹结果中某本漫画的状态。 */
async getSyncedComicInFavorite(comic: ComicInFavorite) : Promise<Result<ComicInFavorite, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic_in_favorite", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 同步搜索结果中某本漫画的状态。 */
async getSyncedComicInSearch(comic: ComicInSearch) : Promise<Result<ComicInSearch, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic_in_search", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 同步每周必看结果中某本漫画的状态。 */
async getSyncedComicInWeekly(comic: ComicInWeekly) : Promise<Result<ComicInWeekly, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic_in_weekly", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 桌面版遗留：打开日志文件，Web 端为空实现。 */
async openLogFile(path: string) : Promise<Result<LogMetadata[], CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("open_log_file", { path }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
/** 获取当前下载任务快照。 */
async getDownloadTasks() : Promise<TaskSnapshot[]> {
    return await TAURI_INVOKE("get_download_tasks");
},
/** 列出日志文件。 */
async getLogFiles() : Promise<LogFileInfo[]> {
    return await TAURI_INVOKE("get_log_files");
},
/** 获取当前 Web 管理员；未登录返回 `null`。 */
async authMe() : Promise<CurrentUser | null> {
    return await TAURI_INVOKE("auth_me");
},
/** Web 管理员登录。 */
async authLogin(username: string, password: string) : Promise<CurrentUser> {
    return await TAURI_INVOKE("auth_login", { username, password });
},
/** 退出 Web 管理员登录。 */
async authLogout() : Promise<void> {
    return await TAURI_INVOKE("auth_logout");
},
/** 修改 Web 管理员密码。 */
async authChangePassword(currentPassword: string, newPassword: string) : Promise<void> {
    return await TAURI_INVOKE("auth_change_password", { currentPassword, newPassword });
},
/** 清除已保存的 JM 凭据。 */
async jmClearCredentials() : Promise<Config> {
    return await TAURI_INVOKE("jm_clear_credentials");
}
}

/** user-defined events **/


/** 服务端 SSE 事件集合，事件名与后端事件总线保持一致。 */
export const events = __makeEvents__<{
checkDownloadedUpdatesEvent: CheckDownloadedUpdatesEvent,
downloadAllFavoritesEvent: DownloadAllFavoritesEvent,
downloadEvent: DownloadEvent,
exportCbzEvent: ExportCbzEvent,
exportPdfEvent: ExportPdfEvent,
logEvent: LogEvent,
onlineChapterFinalizedEvent: OnlineChapterFinalizedEvent,
updateDownloadedComicsEvent: UpdateDownloadedComicsEvent
}>({
checkDownloadedUpdatesEvent: "check-downloaded-updates-event",
downloadAllFavoritesEvent: "download-all-favorites-event",
downloadEvent: "download-event",
exportCbzEvent: "export-cbz-event",
exportPdfEvent: "export-pdf-event",
logEvent: "log-event",
onlineChapterFinalizedEvent: "online-chapter-finalized-event",
updateDownloadedComicsEvent: "update-downloaded-comics-event"
})

/** user-defined constants **/



/** user-defined types **/

/** JM API 域名选择模式。 */
export type ApiDomainMode = "Domain1" | "Domain2" | "Domain3" | "Domain4" | "Domain5" | "Custom"
/** 漫画分类。 */
export type Category = { id: string | null; title: string | null }
/** 每周必看档期。 */
export type CategoryInWeeklyInfo = { id: string; title: string; time: string }
/** 上游返回的漫画分类。 */
export type CategoryRespData = { id: string | null; title: string | null }
/** 漫画子分类。 */
export type CategorySub = { id: string | null; title: string | null }
/** 上游返回的漫画子分类。 */
export type CategorySubRespData = { id: string | null; title: string | null }
/** 章节信息与本地下载/导出状态。 */
export type ChapterInfo = { chapterId: number; chapterTitle: string; order: number; 
/**
 * 是否曾导出过 PDF
 */
isPdfExported: boolean; 
/**
 * 是否曾导出过 CBZ
 */
isCbzExported: boolean; isDownloaded?: boolean | null; chapterDownloadDir?: string | null }
/** 漫画详情与章节列表。 */
export type Comic = { id: number; name: string; addtime: string; description: string; total_views: string; likes: string; chapterInfos: ChapterInfo[]; series_id: string; comment_total: string; author: string[]; tags: string[]; works: string[]; actors: string[]; related_list: RelatedListRespData[]; liked: boolean; is_favorite: boolean; is_aids: boolean; isDownloaded?: boolean | null; comicDownloadDir?: string | null }
/** 收藏夹中的漫画条目。 */
export type ComicInFavorite = { id: number; author: string; description: string | null; name: string; latestEp: string | null; latestEpAid: string | null; image: string; category: CategoryRespData; categorySub: CategorySubRespData; isDownloaded: boolean; comicDownloadDir: string }
/** 搜索/推荐列表中的漫画条目。 */
export type ComicInSearch = { id: number; author: string; name: string; image: string; category: CategoryRespData; categorySub: CategorySubRespData; liked: boolean; isFavorite: boolean; updateAt: number; isDownloaded: boolean; comicDownloadDir: string }
/** 每周必看中的漫画条目。 */
export type ComicInWeekly = { id: number; author: string; description: string; name: string; image: string; category: Category; category_sub: CategorySub; liked: boolean; is_favorite: boolean; update_at: number; is_downloaded: boolean; comic_download_dir: string }
/** 已下载漫画的更新检查结果。 */
export type ComicUpdateStatus = { comicId: number; checkedAt: number; localChapters: number; remoteChapters: number; missingChapters: number; latestChapterTitle: string | null; hasUpdate: boolean; error: string | null }
/** 检查已下载漫画更新的事件。 */
export type CheckDownloadedUpdatesEvent = { event: "Start"; data: { total: number } } | { event: "Progress"; data: { current: number; total: number; comicId: number; comicTitle: string; remoteChapters: number; localChapters: number; missingChapters: number; latestChapterTitle: string | null; hasUpdate: boolean } } | { event: "End"; data: { checked: number; updated: number; failed: number; skipped: number } }
/** 命令失败时的错误结构。 */
export type CommandError = { err_title: string; message: string }
/** 阅读图片转码目标格式。 */
export type ExportTaskRecord = { id: string; comicId: number; comicTitle: string; format: string; state: "Running" | "Pending" | "Completed" | "Failed" | "Interrupted" | string; outputPath: string | null; createdAt: number; updatedAt: number }
export type ExportProgressState = "Processing" | "Error" | "End"
export type ChapterIntegrityIssue = { chapterId: number; kind: string; detail: string }
export type ComicIntegrityReport = { comicId: number; checkedChapters: number; issues: ChapterIntegrityIssue[] }
export type BackupArchiveInfo = { name: string; kind: string; sizeBytes: number; modifiedAt: number }
export type ReaderImageTranscodeFormat = "Auto" | "Jpeg" | "Webp" | "Png"
/** 前端使用的运行配置。 */
export type Config = { username: string; password: string; downloadDir: string; exportDir: string; downloadFormat: DownloadFormat; dirFmt: string; proxyMode: ProxyMode; proxyHost: string; proxyPort: number; enableFileLogger: boolean; logLevel: LogLevel; chapterConcurrency: number; chapterDownloadIntervalSec: number; imgConcurrency: number; imgDownloadIntervalSec: number; downloadAllFavoritesIntervalSec: number; updateDownloadedComicsIntervalSec: number; dirScanCacheTtlSec: number; apiDomainMode: ApiDomainMode; customApiDomain: string; shouldDownloadCover: boolean; dirNameNormalization: DirNameNormalization; createPdfConcurrency: number; enableMergePdf: boolean; exportRetentionDays: number; autoBackupEnabled: boolean; autoBackupIntervalHours: number; autoBackupRetentionCount: number; maintenanceIntervalHours: number; orphanTempRetentionHours: number; logRetentionDays: number; downloadTempZipTtlMinutes: number;
/**
 * 导出跳过模式
 */
exportSkipMode: ExportSkipMode; readerImageTranscodeEnabled: boolean; readerImageTranscodeFormat: ReaderImageTranscodeFormat; readerImageQuality: number; readerImageCacheTtlHours: number; readerImageCacheMaxMb: number; readerImageMaxPixelsMegapixels: number; comicUpdateCheckDelaySec: number; comicUpdateCheckMinIntervalHours: number; comicUpdateCheckBatchSize: number; comicUpdateCheckCooldownMinutes: number; comicUpdateCheckAutoHours: number }
/**
 * 目录名简繁转换
 */
/** 下载目录名简繁转换策略。 */
export type DirNameNormalization = "Disabled" | "Simplified" | "Traditional"
/** 一键下载收藏夹的后台事件。 */
export type DownloadAllFavoritesEvent = { event: "GetFavoritesStart" } | { event: "GetComicsProgress"; data: { current: number; total: number } } | { event: "StartCreateDownloadTasks"; data: { comicId: number; comicTitle: string; current: number; total: number } } | { event: "CreatingDownloadTask"; data: { comicId: number; current: number } } | { event: "EndCreateDownloadTasks"; data: { comicId: number } } | { event: "GetComicsEnd" }
/** 下载任务事件。 */
export type DownloadEvent = { event: "Speed"; data: { speed: string } } | { event: "Sleeping"; data: { chapterId: number; remainingSec: number } } | { event: "TaskCreate"; data: { state: DownloadTaskState; comicId: number; comicName: string; chapterInfo: ChapterInfo; downloadedImgCount: number; totalImgCount: number } } | { event: "TaskDelete"; data: { chapterId: number } } | { event: "TaskUpdate"; data: { chapterId: number; state: DownloadTaskState; downloadedImgCount: number; totalImgCount: number; errorReason: string | null } }
/** 下载图片格式。 */
export type DownloadFormat = "Jpeg" | "Png" | "Webp"
/** 下载任务状态。 */
export type DownloadTaskState = "Pending" | "Downloading" | "Paused" | "Completed" | "Failed"
/** CBZ 导出事件。 */
export type ExportCbzEvent = { event: "Start"; data: { uuid: string; comicTitle: string; total: number } } | { event: "Progress"; data: { uuid: string; current: number } } | { event: "Error"; data: { uuid: string } } | { event: "End"; data: { uuid: string; comicId: number; chapterExportDir: string } }
/** PDF 导出事件。 */
export type ExportPdfEvent = { event: "CreateStart"; data: { uuid: string; comicTitle: string; total: number } } | { event: "CreateProgress"; data: { uuid: string; current: number } } | { event: "CreateError"; data: { uuid: string } } | { event: "CreateEnd"; data: { uuid: string; comicId: number; chapterExportDir: string } } | { event: "MergeStart"; data: { uuid: string; comicTitle: string; total: number } } | { event: "MergeProgress"; data: { uuid: string; current: number } } | { event: "MergeError"; data: { uuid: string } } | { event: "MergeEnd"; data: { uuid: string; comicId: number; chapterExportDir: string } }
/**
 * 导出跳过模式
 */
/** 整本导出时的跳过策略。 */
export type ExportSkipMode = 
/**
 * 每次重新导出所有章节
 */
"None" | 
/**
 * 跳过本地已存在的导出文件
 */
"SkipExisting" | 
/**
 * 跳过曾导出过的章节（即使本地文件已删除）
 */
"SkipExported"
/** 收藏夹文件夹。 */
export type FavoriteFolderRespData = { FID: string; UID: string; name: string }
/** 收藏夹排序方式。 */
export type FavoriteSort = "FavoriteTime" | "UpdateTime"
/** 收藏夹分页结果。 */
export type GetFavoriteResult = { list: ComicInFavorite[]; folderList: FavoriteFolderRespData[]; total: number; count: number }
/** JM 用户资料。 */
export type GetUserProfileRespData = { uid: string; username: string; email: string; emailverified: string; photo: string; fname: string; gender: string; message: string | null; coin: number; album_favorites: number; s: string; level_name: string; level: number; nextLevelExp: number; exp: string; expPercent: number; album_favorites_max: number; ad_free: boolean; charge: string; jar: string; invitation_qrcode: string; invitation_url: string; invited_cnt: string }
/** 每周必看档期与分类元信息。 */
export type GetWeeklyInfoRespData = { categories: CategoryInWeeklyInfo[]; type: WeeklyType[] }
/** 每周必看结果。 */
export type GetWeeklyResult = { total: number; list: ComicInWeekly[] }
/** 任意 JSON 值。 */
export type JsonValue = null | boolean | number | string | JsonValue[] | { [key in string]: JsonValue }
/** 实时日志事件。 */
export type LogEvent = { jsonRaw: string }
/** 在线阅读整章转为正式下载后广播，前端据此同步漫画详情、列表状态与库存/书架。 */
export type OnlineChapterFinalizedEvent = { event: "Finalized"; data: { comicId: number; chapterId: number } }
/** 日志级别。 */
export type LogLevel = "TRACE" | "DEBUG" | "INFO" | "WARN" | "ERROR"
/** 结构化日志元数据。 */
export type LogMetadata = { timestamp: string; level: LogLevel; fields: { [key in string]: JsonValue }; target: string; filename: string; line_number: number; span?: JsonValue; spans?: LogSpan[] }
/** 日志关联的 tracing span。 */
export type LogSpan = ({ [key in string]: null | boolean | number | string | JsonValue[] | { [key in string]: JsonValue } }) & { name: string }
/** 网络代理模式。 */
export type ProxyMode = "System" | "NoProxy" | "Custom"
/** 关联漫画条目。 */
export type RelatedListRespData = { id: string; author: string; name: string; image: string }
/** 搜索结果分页数据。 */
export type SearchResult = { searchQuery: string; total: number; content: ComicInSearch[] }
/** 搜索结果是列表还是单本漫画。 */
export type SearchResultVariant = { SearchResult: SearchResult } | { Comic: Comic }
/** 排行榜分类。 */
export type RankingCategory = "All" | "Doujin" | "Single" | "Short" | "Another" | "Hanman" | "Meiman" | "DoujinCosplay" | "ThreeD" | "EnglishSite"
/** 排行榜周期。 */
export type RankingPeriod = "Day" | "Week" | "Month"
/** 搜索范围。 */
export type SearchScope = "Site" | "Work" | "Author" | "Tag" | "Actor"
/** 搜索结果排序。 */
export type SearchSort = "Latest" | "View" | "Picture" | "Like"
/** 搜索时间范围。 */
export type SearchTime = "All" | "Day" | "Week" | "Month"
/** 批量更新本地库存的后台事件。 */
export type UpdateDownloadedComicsEvent = { event: "GetComicStart"; data: { total: number } } | { event: "GetComicProgress"; data: { current: number; total: number } } | { event: "CreateDownloadTasksStart"; data: { comicId: number; comicTitle: string; current: number; total: number } } | { event: "CreateDownloadTaskProgress"; data: { comicId: number; current: number } } | { event: "CreateDownloadTasksEnd"; data: { comicId: number } } | { event: "GetComicEnd" }
/** 每周必看分类。 */
export type WeeklyType = { id: string; title: string }


/** 当前 Web 管理员。 */
export type CurrentUser = { id: number; username: string }
/** 下载任务快照。 */
export type TaskSnapshot = { state: DownloadTaskState; comicId: number; comicName: string; chapterInfo: ChapterInfo; downloadedImgCount: number; totalImgCount: number; errorReason: string | null }
/** 日志文件元信息。 */
export type LogFileInfo = { name: string; path: string; size: number; modifiedAt: number }
/** 单个存储分区的占用统计。 */
export type StorageBucket = { bytes: number; files: number }
/** 下载目录所在文件系统的容量信息。 */
export type DiskUsage = { totalBytes: number; availableBytes: number; usedBytes: number; availablePercent: number; lowSpace: boolean }
/** 各数据目录的存储占用总览。 */
export type StorageOverview = { downloads: StorageBucket; onlineStaging: StorageBucket; exports: StorageBucket; temp: StorageBucket; logs: StorageBucket; readerCache: StorageBucket; database: StorageBucket; secrets: StorageBucket; totalBytes: number; totalFiles: number; disk?: DiskUsage | null }
/** 删除本地库存后的释放统计。 */
export type DeleteDownloadResult = { freedBytes: number; freedFiles: number }
/** 手动清理结果统计。 */
export type CleanupReport = { orphanTempDirs: number; tempFiles: number; exportFiles: number; logFiles: number; readerCacheFiles: number; readerCacheFreedBytes: number }
/** 阅读器单页信息。 */
export type PageInfo = { page: number; url: string }
/** 章节阅读页清单。 */
export type PageList = { pages: PageInfo[]; pageCount: number; source: "directory" | "archive" | "online" }
/** 章节阅读进度。 */
export type ReadingProgress = { comicId: number; chapterId: number; page: number; pageCount: number; completed: boolean; updatedAt: number }
/** 继续阅读条目。 */
export type ContinueReadingItem = { comicId: number; comicName: string; coverUrl: string; chapterId: number; chapterTitle: string; page: number; pageCount: number; updatedAt: number; online: boolean }
/** 继续阅读分页结果。 */
export type ContinueReadingPage = { items: ContinueReadingItem[]; hasMore: boolean; nextCursor?: string }

/** Web API runtime **/

type HttpMethod = "GET" | "POST" | "PUT" | "DELETE"

type RequestSpec = {
  /** HTTP 请求方法。 */
  method: HttpMethod
  /** API 相对路径。 */
  path: string
  /** JSON 请求体。 */
  body?: unknown
  /** URL 查询参数。 */
  query?: Record<string, string | number | undefined>
  /** 响应数据转换函数。 */
  transform?: (value: any) => any
}

/** 把桌面版命令名映射为 Web API 的请求方法、路径和参数。 */
function commandSpec(command: string, args: any): RequestSpec {
  const a = args ?? {}
  switch (command) {
    case "get_config": return { method: "GET", path: "/api/v1/config" }
    case "save_config": return { method: "PUT", path: "/api/v1/config", body: a.config, transform: () => null }
    case "login": return { method: "POST", path: "/api/v1/jm/login", body: { username: a.username, password: a.password, rememberCredentials: a.rememberCredentials } }
    case "search": return { method: "GET", path: "/api/v1/jm/search", query: { keyword: a.keyword ?? "", page: a.page, sort: a.sort, scope: a.scope, time: a.time } }
    case "get_recommend": return { method: "GET", path: "/api/v1/jm/recommend" }
    case "get_ranking": return { method: "GET", path: "/api/v1/jm/rankings", query: { period: a.period, page: a.page, category: a.category } }
    case "get_comic": return { method: "GET", path: `/api/v1/jm/comics/${a.aid}` }
    case "get_favorite_folder": return { method: "GET", path: `/api/v1/jm/favorites/${a.folderId}`, query: { page: a.page, sort: a.sort } }
    case "get_weekly_info": return { method: "GET", path: "/api/v1/jm/weekly-info" }
    case "get_weekly": return { method: "GET", path: "/api/v1/jm/weekly", query: { categoryId: a.categoryId, typeId: a.typeId } }
    case "get_user_profile": return { method: "GET", path: "/api/v1/jm/profile" }
    case "create_download_task": return { method: "POST", path: "/api/v1/download-tasks", body: { comic: a.comic, chapterId: a.chapterId } }
    case "create_download_tasks": return { method: "POST", path: "/api/v1/download-tasks/batch", body: { comic: a.comic, chapterIds: a.chapterIds } }
    case "pause_download_task": return { method: "POST", path: `/api/v1/download-tasks/${a.chapterId}/pause` }
    case "resume_download_task": return { method: "POST", path: `/api/v1/download-tasks/${a.chapterId}/resume` }
    case "delete_download_task": return { method: "DELETE", path: `/api/v1/download-tasks/${a.chapterId}` }
    case "download_comic": return { method: "POST", path: `/api/v1/jm/comics/${a.aid}/download` }
    case "download_all_favorites": return { method: "POST", path: "/api/v1/downloads/favorites" }
    case "update_downloaded_comics": return { method: "POST", path: "/api/v1/downloaded/update" }
    case "sync_favorite_folder": return { method: "POST", path: "/api/v1/jm/favorites/sync" }
    case "get_downloaded_comics": return { method: "GET", path: "/api/v1/downloaded" }
    case "delete_downloaded_comic": return { method: "DELETE", path: `/api/v1/library/comics/${a.comicId}` }
    case "delete_downloaded_chapter": return { method: "DELETE", path: `/api/v1/library/comics/${a.comicId}/chapters/${a.chapterId}` }
    case "check_downloaded_updates": return { method: "POST", path: "/api/v1/downloaded/check-updates", query: { force: a.force ? "true" : undefined }, transform: () => null }
    case "get_downloaded_updates": return { method: "GET", path: "/api/v1/downloaded/updates" }
    case "get_library_comic": return { method: "GET", path: `/api/v1/library/comics/${a.comicId}` }
    case "get_reader_pages": return { method: "GET", path: `/api/v1/library/comics/${a.comicId}/chapters/${a.chapterId}/pages` }
    case "get_online_reader_pages": return { method: "GET", path: `/api/v1/online/comics/${a.comicId}/chapters/${a.chapterId}/pages` }
    case "get_reading_progress": return { method: "GET", path: "/api/v1/reading/progress", query: { comicId: a.comicId, chapterId: a.chapterId } }
    case "get_comic_progress": return { method: "GET", path: "/api/v1/reading/progress/comic", query: { comicId: a.comicId } }
    case "save_reading_progress": return { method: "PUT", path: "/api/v1/reading/progress", body: { comicId: a.comicId, chapterId: a.chapterId, page: a.page, pageCount: a.pageCount, completed: a.completed, comicName: a.comicName, chapterTitle: a.chapterTitle } }
    case "get_continue_reading": return { method: "GET", path: "/api/v1/reading/continue", query: { limit: a.limit, cursor: a.cursor } }
    case "export_cbz": return { method: "POST", path: "/api/v1/exports/cbz", body: { comic: a.comic } }
    case "export_pdf": return { method: "POST", path: "/api/v1/exports/pdf", body: { comic: a.comic } }
    case "export_cbz_chapters": return { method: "POST", path: "/api/v1/exports/cbz/chapters", body: { comic: a.comic, chapterIds: a.chapterIds } }
    case "export_pdf_chapters": return { method: "POST", path: "/api/v1/exports/pdf/chapters", body: { comic: a.comic, chapterIds: a.chapterIds } }
    case "list_exports": return { method: "GET", path: "/api/v1/exports" }
    case "delete_export": return { method: "DELETE", path: `/api/v1/exports/${encodeURIComponent(a.exportId)}`, transform: () => undefined }
    case "check_comic_integrity": return { method: "GET", path: `/api/v1/library/comics/${a.comicId}/integrity` }
    case "list_stored_backups": return { method: "GET", path: "/api/v1/admin/backups" }
    case "get_storage_overview": return { method: "GET", path: "/api/v1/admin/storage" }
    case "cleanup_storage": return { method: "POST", path: "/api/v1/admin/storage/cleanup" }
    case "get_logs_dir_size": return { method: "GET", path: "/api/v1/logs/size" }
    case "get_log_files": return { method: "GET", path: "/api/v1/logs/files" }
    case "open_log_file": return { method: "GET", path: "/api/v1/logs/content", query: { path: a.path } }
    case "get_synced_comic": return { method: "POST", path: "/api/v1/sync/comic", body: { comic: a.comic } }
    case "get_synced_comic_in_favorite": return { method: "POST", path: "/api/v1/sync/favorite", body: { comic: a.comic } }
    case "get_synced_comic_in_search": return { method: "POST", path: "/api/v1/sync/search", body: { comic: a.comic } }
    case "get_synced_comic_in_weekly": return { method: "POST", path: "/api/v1/sync/weekly", body: { comic: a.comic } }
    case "get_download_tasks": return { method: "GET", path: "/api/v1/download-tasks" }
    case "auth_me": return { method: "GET", path: "/api/v1/auth/me" }
    case "auth_login": return { method: "POST", path: "/api/v1/auth/login", body: { username: a.username, password: a.password } }
    case "auth_logout": return { method: "POST", path: "/api/v1/auth/logout", transform: () => undefined }
    case "auth_change_password": return { method: "POST", path: "/api/v1/auth/password", body: { currentPassword: a.currentPassword, newPassword: a.newPassword }, transform: () => undefined }
    case "jm_clear_credentials": return { method: "POST", path: "/api/v1/jm/credentials/clear" }
    case "show_path_in_file_manager": throw { err_title: "不支持", message: "Web 版不提供服务器文件管理器" }
    case "greet": return { method: "GET", path: "/api/v1/config", transform: () => "" }
    default: throw { err_title: "未知命令", message: `未知命令: ${command}` }
  }
}

/** 兼容桌面版 `invoke` 的调用入口，实际转发到 Web API。 */
async function TAURI_INVOKE<T = any>(command: string, args?: any, signal?: AbortSignal): Promise<T> {
  const spec = commandSpec(command, args)
  const url = new URL(spec.path, window.location.origin)
  if (spec.query) {
    for (const [key, value] of Object.entries(spec.query)) {
      if (value !== undefined && value !== null) url.searchParams.set(key, String(value))
    }
  }
  const response = await fetch(url.toString(), {
    method: spec.method,
    credentials: "include",
    headers: spec.body === undefined ? undefined : { "Content-Type": "application/json" },
    body: spec.body === undefined ? undefined : JSON.stringify(spec.body),
    signal,
    keepalive: command === "save_reading_progress" && args?.keepalive === true,
  })
  await ensureResponseOk(response)
  if (response.status === 204) return null as T
  const value = await response.json()
  return (spec.transform ? spec.transform(value) : value) as T
}

/** 统一处理登录失效与非 2xx 错误，保持桌面版命令和直接请求行为一致。 */
async function ensureResponseOk(response: Response): Promise<void> {
  if (response.status === 401) {
    window.dispatchEvent(new CustomEvent("jm:auth-required"))
    throw { err_title: "未登录", message: "登录已失效，请重新登录" }
  }
  if (!response.ok) {
    let message = `请求失败 (${response.status})`
    try {
      const body = await response.json()
      message = body?.error?.message ?? message
    } catch {
      // 非 JSON 错误响应保留状态码
    }
    throw { err_title: "请求失败", message }
  }
}

/** 本地库存快照：`stale=true` 表示服务端返回了旧缓存并正在后台刷新。 */
export type DownloadedComicsSnapshot = { comics: Comic[]; stale: boolean }

/** 获取本地库存列表，并读取服务端是否正在后台刷新旧快照。 */
export async function getDownloadedComicsSnapshot(): Promise<DownloadedComicsSnapshot> {
  const response = await fetch(new URL("/api/v1/downloaded", window.location.origin).toString(), {
    method: "GET",
    credentials: "include",
  })
  await ensureResponseOk(response)
  const comics = await response.json()
  return { comics, stale: response.headers.get("x-inventory-stale") === "1" }
}

/** 命令结果：成功 `data` 或失败 `error`。 */
export type Result<T, E> =
  | { status: "ok"; data: T }
  | { status: "error"; error: E }

type EventPayload<T> = { event: string; id: number; payload: T }
type EventCallback<T> = (event: EventPayload<T>) => void
type EventObj<T> = {
  /** 持续监听事件，返回取消订阅函数。 */
  listen: (cb: EventCallback<T>) => Promise<() => void>
  /** 只监听一次事件。 */
  once: (cb: EventCallback<T>) => Promise<() => void>
  /** 触发一次本地事件。 */
  emit: (payload?: T) => Promise<void>
}

const eventMappings: Record<string, string> = {
  checkDownloadedUpdatesEvent: "check-downloaded-updates-event",
  downloadAllFavoritesEvent: "download-all-favorites-event",
  downloadEvent: "download-event",
  exportCbzEvent: "export-cbz-event",
  exportPdfEvent: "export-pdf-event",
  logEvent: "log-event",
  onlineChapterFinalizedEvent: "online-chapter-finalized-event",
  updateDownloadedComicsEvent: "update-downloaded-comics-event",
}

const eventListeners = new Map<string, Set<EventCallback<any>>>()
let eventSource: EventSource | undefined
let eventSourceRetry: number | undefined
let eventSourceStarted = false

/** 懒启动 SSE 连接，确保只建立一次。 */
function ensureEventSource() {
  if (eventSourceStarted) return
  eventSourceStarted = true
  connectEventSource()
}

/** 建立 SSE 连接，并在断开后自动重连。 */
function connectEventSource() {
  if (eventSource) eventSource.close()
  eventSource = new EventSource("/api/v1/events")
  for (const name of Object.values(eventMappings)) {
    eventSource.addEventListener(name, (raw) => {
      try {
        const payload = JSON.parse((raw as MessageEvent).data)
        const callbacks = eventListeners.get(name)
        if (!callbacks) return
        for (const callback of Array.from(callbacks)) {
          callback({ event: name, id: 0, payload })
        }
      } catch (error) {
        console.error("解析 SSE 事件失败", error)
      }
    })
  }
  eventSource.addEventListener("resync", () => {
    window.dispatchEvent(new CustomEvent("jm:resync"))
  })
  eventSource.onerror = () => {
    eventSource?.close()
    eventSource = undefined
    if (eventSourceRetry !== undefined) window.clearTimeout(eventSourceRetry)
    eventSourceRetry = window.setTimeout(connectEventSource, 3000)
  }
}

/** 按事件映射表生成 `listen`/`once`/`emit` 兼容对象。 */
function __makeEvents__<T extends Record<string, any>>(mappings: Record<keyof T, string>) {
  const events: Record<string, EventObj<any>> = {}
  for (const key of Object.keys(mappings)) {
    const name = mappings[key as keyof T] as string
    events[key] = {
      listen(callback) {
        ensureEventSource()
        let callbacks = eventListeners.get(name)
        if (!callbacks) {
          callbacks = new Set()
          eventListeners.set(name, callbacks)
        }
        callbacks.add(callback)
        return Promise.resolve(() => callbacks?.delete(callback))
      },
      once(callback) {
        ensureEventSource()
        let callbacks = eventListeners.get(name)
        if (!callbacks) {
          callbacks = new Set()
          eventListeners.set(name, callbacks)
        }
        /** 一次性监听包装器，触发后自动移除。 */
        const wrapped = (event: EventPayload<any>) => {
          callbacks?.delete(wrapped)
          callback(event)
        }
        callbacks.add(wrapped)
        return Promise.resolve(() => callbacks?.delete(wrapped))
      },
      emit() {
        return Promise.resolve()
      },
    }
  }
  return events as { [K in keyof T]: EventObj<T[K]> }
}
