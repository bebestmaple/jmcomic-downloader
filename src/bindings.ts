// @ts-nocheck
// 本文件由桌面版 tauri-specta 生成，Web 版已改为手写 fetch/SSE 适配层。

/** user-defined commands **/


export const commands = {
async greet(name: string) : Promise<string> {
    return await TAURI_INVOKE("greet", { name });
},
async getConfig() : Promise<Config> {
    return await TAURI_INVOKE("get_config");
},
async saveConfig(config: Config) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("save_config", { config }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async login(username: string, password: string, rememberCredentials = false) : Promise<Result<GetUserProfileRespData, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("login", { username, password, rememberCredentials }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async search(keyword: string, page: number, sort: SearchSort, scope: SearchScope, time: SearchTime) : Promise<Result<SearchResultVariant, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("search", { keyword, page, sort, scope, time }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getRecommend() : Promise<Result<SearchResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_recommend") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getRanking(period: RankingPeriod, page: number, category: RankingCategory) : Promise<Result<SearchResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_ranking", { period, page, category }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getComic(aid: number) : Promise<Result<Comic, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_comic", { aid }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getFavoriteFolder(folderId: number, page: number, sort: FavoriteSort) : Promise<Result<GetFavoriteResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_favorite_folder", { folderId, page, sort }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getWeeklyInfo() : Promise<Result<GetWeeklyInfoRespData, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_weekly_info") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getWeekly(categoryId: string, typeId: string) : Promise<Result<GetWeeklyResult, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_weekly", { categoryId, typeId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getUserProfile() : Promise<Result<GetUserProfileRespData, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_user_profile") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async createDownloadTask(comic: Comic, chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("create_download_task", { comic, chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async createDownloadTasks(comic: Comic, chapterIds: number[]) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("create_download_tasks", { comic, chapterIds }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async pauseDownloadTask(chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("pause_download_task", { chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async resumeDownloadTask(chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("resume_download_task", { chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async deleteDownloadTask(chapterId: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("delete_download_task", { chapterId }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async downloadComic(aid: number) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("download_comic", { aid }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async downloadAllFavorites() : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("download_all_favorites") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async updateDownloadedComics() : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("update_downloaded_comics") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async showPathInFileManager(path: string) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("show_path_in_file_manager", { path }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async syncFavoriteFolder() : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("sync_favorite_folder") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getDownloadedComics() : Promise<Comic[]> {
    return await TAURI_INVOKE("get_downloaded_comics");
},
async getReaderPages(comicId: number, chapterId: number) : Promise<PageList> {
    return await TAURI_INVOKE("get_reader_pages", { comicId, chapterId });
},
async getReadingProgress(comicId: number, chapterId: number) : Promise<ReadingProgress | null> {
    return await TAURI_INVOKE("get_reading_progress", { comicId, chapterId });
},
async saveReadingProgress(comicId: number, chapterId: number, page: number, pageCount: number, completed?: boolean) : Promise<ReadingProgress> {
    return await TAURI_INVOKE("save_reading_progress", { comicId, chapterId, page, pageCount, completed });
},
async getContinueReading(limit = 12) : Promise<ContinueReadingItem[]> {
    return await TAURI_INVOKE("get_continue_reading", { limit });
},
async exportCbz(comic: Comic) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_cbz", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async exportPdf(comic: Comic) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_pdf", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async exportCbzChapters(comic: Comic, chapterIds: number[]) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_cbz_chapters", { comic, chapterIds }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async exportPdfChapters(comic: Comic, chapterIds: number[]) : Promise<Result<null, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("export_pdf_chapters", { comic, chapterIds }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getLogsDirSize() : Promise<Result<number, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_logs_dir_size") };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getSyncedComic(comic: Comic) : Promise<Result<Comic, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getSyncedComicInFavorite(comic: ComicInFavorite) : Promise<Result<ComicInFavorite, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic_in_favorite", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getSyncedComicInSearch(comic: ComicInSearch) : Promise<Result<ComicInSearch, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic_in_search", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getSyncedComicInWeekly(comic: ComicInWeekly) : Promise<Result<ComicInWeekly, CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("get_synced_comic_in_weekly", { comic }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async openLogFile(path: string) : Promise<Result<LogMetadata[], CommandError>> {
    try {
    return { status: "ok", data: await TAURI_INVOKE("open_log_file", { path }) };
} catch (e) {
    if(e instanceof Error) throw e;
    else return { status: "error", error: e  as any };
}
},
async getDownloadTasks() : Promise<TaskSnapshot[]> {
    return await TAURI_INVOKE("get_download_tasks");
},
async getLogFiles() : Promise<LogFileInfo[]> {
    return await TAURI_INVOKE("get_log_files");
},
async authMe() : Promise<CurrentUser | null> {
    return await TAURI_INVOKE("auth_me");
},
async authLogin(username: string, password: string) : Promise<CurrentUser> {
    return await TAURI_INVOKE("auth_login", { username, password });
},
async authLogout() : Promise<void> {
    return await TAURI_INVOKE("auth_logout");
},
async authChangePassword(currentPassword: string, newPassword: string) : Promise<void> {
    return await TAURI_INVOKE("auth_change_password", { currentPassword, newPassword });
},
async jmClearCredentials() : Promise<Config> {
    return await TAURI_INVOKE("jm_clear_credentials");
}
}

/** user-defined events **/


export const events = __makeEvents__<{
downloadAllFavoritesEvent: DownloadAllFavoritesEvent,
downloadEvent: DownloadEvent,
exportCbzEvent: ExportCbzEvent,
exportPdfEvent: ExportPdfEvent,
logEvent: LogEvent,
updateDownloadedComicsEvent: UpdateDownloadedComicsEvent
}>({
downloadAllFavoritesEvent: "download-all-favorites-event",
downloadEvent: "download-event",
exportCbzEvent: "export-cbz-event",
exportPdfEvent: "export-pdf-event",
logEvent: "log-event",
updateDownloadedComicsEvent: "update-downloaded-comics-event"
})

/** user-defined constants **/



/** user-defined types **/

export type ApiDomainMode = "Domain1" | "Domain2" | "Domain3" | "Domain4" | "Domain5" | "Custom"
export type Category = { id: string | null; title: string | null }
export type CategoryInWeeklyInfo = { id: string; title: string; time: string }
export type CategoryRespData = { id: string | null; title: string | null }
export type CategorySub = { id: string | null; title: string | null }
export type CategorySubRespData = { id: string | null; title: string | null }
export type ChapterInfo = { chapterId: number; chapterTitle: string; order: number; 
/**
 * 是否曾导出过 PDF
 */
isPdfExported: boolean; 
/**
 * 是否曾导出过 CBZ
 */
isCbzExported: boolean; isDownloaded?: boolean | null; chapterDownloadDir?: string | null }
export type Comic = { id: number; name: string; addtime: string; description: string; total_views: string; likes: string; chapterInfos: ChapterInfo[]; series_id: string; comment_total: string; author: string[]; tags: string[]; works: string[]; actors: string[]; related_list: RelatedListRespData[]; liked: boolean; is_favorite: boolean; is_aids: boolean; isDownloaded?: boolean | null; comicDownloadDir?: string | null }
export type ComicInFavorite = { id: number; author: string; description: string | null; name: string; latestEp: string | null; latestEpAid: string | null; image: string; category: CategoryRespData; categorySub: CategorySubRespData; isDownloaded: boolean; comicDownloadDir: string }
export type ComicInSearch = { id: number; author: string; name: string; image: string; category: CategoryRespData; categorySub: CategorySubRespData; liked: boolean; isFavorite: boolean; updateAt: number; isDownloaded: boolean; comicDownloadDir: string }
export type ComicInWeekly = { id: number; author: string; description: string; name: string; image: string; category: Category; category_sub: CategorySub; liked: boolean; is_favorite: boolean; update_at: number; is_downloaded: boolean; comic_download_dir: string }
export type CommandError = { err_title: string; message: string }
export type ReaderImageTranscodeFormat = "Auto" | "Jpeg" | "Webp" | "Png"
export type Config = { username: string; password: string; downloadDir: string; exportDir: string; downloadFormat: DownloadFormat; dirFmt: string; proxyMode: ProxyMode; proxyHost: string; proxyPort: number; enableFileLogger: boolean; logLevel: LogLevel; chapterConcurrency: number; chapterDownloadIntervalSec: number; imgConcurrency: number; imgDownloadIntervalSec: number; downloadAllFavoritesIntervalSec: number; updateDownloadedComicsIntervalSec: number; dirScanCacheTtlSec: number; apiDomainMode: ApiDomainMode; customApiDomain: string; shouldDownloadCover: boolean; dirNameNormalization: DirNameNormalization; createPdfConcurrency: number; enableMergePdf: boolean; exportRetentionDays: number; maintenanceIntervalHours: number; orphanTempRetentionHours: number; logRetentionDays: number; downloadTempZipTtlMinutes: number;
/**
 * 导出跳过模式
 */
exportSkipMode: ExportSkipMode; readerImageTranscodeEnabled: boolean; readerImageTranscodeFormat: ReaderImageTranscodeFormat; readerImageQuality: number; readerImageCacheTtlHours: number; readerImageCacheMaxMb: number; readerImageMaxPixelsMegapixels: number }
/**
 * 目录名简繁转换
 */
export type DirNameNormalization = "Disabled" | "Simplified" | "Traditional"
export type DownloadAllFavoritesEvent = { event: "GetFavoritesStart" } | { event: "GetComicsProgress"; data: { current: number; total: number } } | { event: "StartCreateDownloadTasks"; data: { comicId: number; comicTitle: string; current: number; total: number } } | { event: "CreatingDownloadTask"; data: { comicId: number; current: number } } | { event: "EndCreateDownloadTasks"; data: { comicId: number } } | { event: "GetComicsEnd" }
export type DownloadEvent = { event: "Speed"; data: { speed: string } } | { event: "Sleeping"; data: { chapterId: number; remainingSec: number } } | { event: "TaskCreate"; data: { state: DownloadTaskState; comicId: number; comicName: string; chapterInfo: ChapterInfo; downloadedImgCount: number; totalImgCount: number } } | { event: "TaskDelete"; data: { chapterId: number } } | { event: "TaskUpdate"; data: { chapterId: number; state: DownloadTaskState; downloadedImgCount: number; totalImgCount: number } }
export type DownloadFormat = "Jpeg" | "Png" | "Webp"
export type DownloadTaskState = "Pending" | "Downloading" | "Paused" | "Completed" | "Failed"
export type ExportCbzEvent = { event: "Start"; data: { uuid: string; comicTitle: string; total: number } } | { event: "Progress"; data: { uuid: string; current: number } } | { event: "Error"; data: { uuid: string } } | { event: "End"; data: { uuid: string; comicId: number; chapterExportDir: string } }
export type ExportPdfEvent = { event: "CreateStart"; data: { uuid: string; comicTitle: string; total: number } } | { event: "CreateProgress"; data: { uuid: string; current: number } } | { event: "CreateError"; data: { uuid: string } } | { event: "CreateEnd"; data: { uuid: string; comicId: number; chapterExportDir: string } } | { event: "MergeStart"; data: { uuid: string; comicTitle: string; total: number } } | { event: "MergeProgress"; data: { uuid: string; current: number } } | { event: "MergeError"; data: { uuid: string } } | { event: "MergeEnd"; data: { uuid: string; comicId: number; chapterExportDir: string } }
/**
 * 导出跳过模式
 */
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
export type FavoriteFolderRespData = { FID: string; UID: string; name: string }
export type FavoriteSort = "FavoriteTime" | "UpdateTime"
export type GetFavoriteResult = { list: ComicInFavorite[]; folderList: FavoriteFolderRespData[]; total: number; count: number }
export type GetUserProfileRespData = { uid: string; username: string; email: string; emailverified: string; photo: string; fname: string; gender: string; message: string | null; coin: number; album_favorites: number; s: string; level_name: string; level: number; nextLevelExp: number; exp: string; expPercent: number; album_favorites_max: number; ad_free: boolean; charge: string; jar: string; invitation_qrcode: string; invitation_url: string; invited_cnt: string }
export type GetWeeklyInfoRespData = { categories: CategoryInWeeklyInfo[]; type: WeeklyType[] }
export type GetWeeklyResult = { total: number; list: ComicInWeekly[] }
export type JsonValue = null | boolean | number | string | JsonValue[] | { [key in string]: JsonValue }
export type LogEvent = { jsonRaw: string }
export type LogLevel = "TRACE" | "DEBUG" | "INFO" | "WARN" | "ERROR"
export type LogMetadata = { timestamp: string; level: LogLevel; fields: { [key in string]: JsonValue }; target: string; filename: string; line_number: number; span?: JsonValue; spans?: LogSpan[] }
export type LogSpan = ({ [key in string]: null | boolean | number | string | JsonValue[] | { [key in string]: JsonValue } }) & { name: string }
export type ProxyMode = "System" | "NoProxy" | "Custom"
export type RelatedListRespData = { id: string; author: string; name: string; image: string }
export type SearchResult = { searchQuery: string; total: number; content: ComicInSearch[] }
export type SearchResultVariant = { SearchResult: SearchResult } | { Comic: Comic }
export type RankingCategory = "All" | "Doujin" | "Single" | "Short" | "Another" | "Hanman" | "Meiman" | "DoujinCosplay" | "ThreeD" | "EnglishSite"
export type RankingPeriod = "Day" | "Week" | "Month"
export type SearchScope = "Site" | "Work" | "Author" | "Tag" | "Actor"
export type SearchSort = "Latest" | "View" | "Picture" | "Like"
export type SearchTime = "All" | "Day" | "Week" | "Month"
export type UpdateDownloadedComicsEvent = { event: "GetComicStart"; data: { total: number } } | { event: "GetComicProgress"; data: { current: number; total: number } } | { event: "CreateDownloadTasksStart"; data: { comicId: number; comicTitle: string; current: number; total: number } } | { event: "CreateDownloadTaskProgress"; data: { comicId: number; current: number } } | { event: "CreateDownloadTasksEnd"; data: { comicId: number } } | { event: "GetComicEnd" }
export type WeeklyType = { id: string; title: string }


export type CurrentUser = { id: number; username: string }
export type TaskSnapshot = { state: DownloadTaskState; comicId: number; comicName: string; chapterInfo: ChapterInfo; downloadedImgCount: number; totalImgCount: number }
export type LogFileInfo = { name: string; path: string; size: number; modifiedAt: number }
export type PageInfo = { page: number; url: string }
export type PageList = { pages: PageInfo[]; pageCount: number; source: "directory" | "archive" }
export type ReadingProgress = { comicId: number; chapterId: number; page: number; pageCount: number; completed: boolean; updatedAt: number }
export type ContinueReadingItem = { comicId: number; comicName: string; coverUrl: string; chapterId: number; chapterTitle: string; page: number; pageCount: number; updatedAt: number }

/** Web API runtime **/

type HttpMethod = "GET" | "POST" | "PUT" | "DELETE"

type RequestSpec = {
  method: HttpMethod
  path: string
  body?: unknown
  query?: Record<string, string | number | undefined>
  transform?: (value: any) => any
}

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
    case "get_reader_pages": return { method: "GET", path: `/api/v1/library/comics/${a.comicId}/chapters/${a.chapterId}/pages` }
    case "get_reading_progress": return { method: "GET", path: "/api/v1/reading/progress", query: { comicId: a.comicId, chapterId: a.chapterId } }
    case "save_reading_progress": return { method: "PUT", path: "/api/v1/reading/progress", body: { comicId: a.comicId, chapterId: a.chapterId, page: a.page, pageCount: a.pageCount, completed: a.completed } }
    case "get_continue_reading": return { method: "GET", path: "/api/v1/reading/continue", query: { limit: a.limit } }
    case "export_cbz": return { method: "POST", path: "/api/v1/exports/cbz", body: { comic: a.comic } }
    case "export_pdf": return { method: "POST", path: "/api/v1/exports/pdf", body: { comic: a.comic } }
    case "export_cbz_chapters": return { method: "POST", path: "/api/v1/exports/cbz/chapters", body: { comic: a.comic, chapterIds: a.chapterIds } }
    case "export_pdf_chapters": return { method: "POST", path: "/api/v1/exports/pdf/chapters", body: { comic: a.comic, chapterIds: a.chapterIds } }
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

async function TAURI_INVOKE<T = any>(command: string, args?: any): Promise<T> {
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
  })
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
  if (response.status === 204) return null as T
  const value = await response.json()
  return (spec.transform ? spec.transform(value) : value) as T
}

export type Result<T, E> =
  | { status: "ok"; data: T }
  | { status: "error"; error: E }

type EventPayload<T> = { event: string; id: number; payload: T }
type EventCallback<T> = (event: EventPayload<T>) => void
type EventObj<T> = {
  listen: (cb: EventCallback<T>) => Promise<() => void>
  once: (cb: EventCallback<T>) => Promise<() => void>
  emit: (payload?: T) => Promise<void>
}

const eventMappings: Record<string, string> = {
  downloadAllFavoritesEvent: "download-all-favorites-event",
  downloadEvent: "download-event",
  exportCbzEvent: "export-cbz-event",
  exportPdfEvent: "export-pdf-event",
  logEvent: "log-event",
  updateDownloadedComicsEvent: "update-downloaded-comics-event",
}

const eventListeners = new Map<string, Set<EventCallback<any>>>()
let eventSource: EventSource | undefined
let eventSourceRetry: number | undefined
let eventSourceStarted = false

function ensureEventSource() {
  if (eventSourceStarted) return
  eventSourceStarted = true
  connectEventSource()
}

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
