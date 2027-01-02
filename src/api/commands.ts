// 服务端命令集合：保留桌面版生成的方法签名，内部统一通过 Web API 适配层调用。

import { TAURI_INVOKE } from './http.ts'
import type {
  Comic,
  ComicInFavorite,
  ComicInSearch,
  ComicInWeekly,
  ComicUpdateStatus,
  CommandError,
  ExportTaskRecord,
  ComicIntegrityReport,
  BackupArchiveInfo,
  Config,
  FavoriteSort,
  GetFavoriteResult,
  GetUserProfileRespData,
  GetWeeklyInfoRespData,
  GetWeeklyResult,
  LogMetadata,
  SearchResult,
  SearchResultVariant,
  RankingCategory,
  RankingPeriod,
  SearchScope,
  SearchSort,
  SearchTime,
  CurrentUser,
  TaskSnapshot,
  LogFileInfo,
  StorageOverview,
  DeleteDownloadResult,
  CleanupReport,
  PageList,
  ReadingProgress,
  ContinueReadingPage,
  Result,
} from './types.ts'

/** 统一包装可能返回业务错误的命令，Error 继续抛出交给页面错误边界处理。 */
async function runCommand<T>(run: () => Promise<T>): Promise<Result<T, CommandError>> {
  try {
    return { status: 'ok', data: await run() }
  } catch (error) {
    if (error instanceof Error) {
      throw error
    }
    return { status: 'error', error: error as CommandError }
  }
}

/** 服务端命令集合，所有方法通过统一的 fetch 适配层调用后端。 */
export const commands = {
  /** 桌面版遗留的问候命令，Web 端仅保留占位。 */
  async greet(name: string): Promise<string> {
    return await TAURI_INVOKE<string>('greet', { name })
  },
  /** 读取服务端配置（敏感字段已脱敏）。 */
  async getConfig(): Promise<Config> {
    return await TAURI_INVOKE<Config>('get_config')
  },
  /** 保存配置；成功后返回 `null`。 */
  async saveConfig(config: Config): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('save_config', { config }))
  },
  /** 登录 JM 上游账号，可选择记住凭据。 */
  async login(
    username: string,
    password: string,
    rememberCredentials = false,
  ): Promise<Result<GetUserProfileRespData, CommandError>> {
    return runCommand<GetUserProfileRespData>(() =>
      TAURI_INVOKE<GetUserProfileRespData>('login', { username, password, rememberCredentials }),
    )
  },
  /** 按关键词、分页、排序、范围和时间搜索漫画。 */
  async search(
    keyword: string,
    page: number,
    sort: SearchSort,
    scope: SearchScope,
    time: SearchTime,
  ): Promise<Result<SearchResultVariant, CommandError>> {
    return runCommand<SearchResultVariant>(() =>
      TAURI_INVOKE<SearchResultVariant>('search', { keyword, page, sort, scope, time }),
    )
  },
  /** 获取编辑精选推荐。 */
  async getRecommend(): Promise<Result<SearchResult, CommandError>> {
    return runCommand<SearchResult>(() => TAURI_INVOKE<SearchResult>('get_recommend'))
  },
  /** 获取排行榜。 */
  async getRanking(
    period: RankingPeriod,
    page: number,
    category: RankingCategory,
  ): Promise<Result<SearchResult, CommandError>> {
    return runCommand<SearchResult>(() => TAURI_INVOKE<SearchResult>('get_ranking', { period, page, category }))
  },
  /** 获取漫画详情和章节列表。 */
  async getComic(aid: number): Promise<Result<Comic, CommandError>> {
    return runCommand<Comic>(() => TAURI_INVOKE<Comic>('get_comic', { aid }))
  },
  /** 分页获取收藏夹。 */
  async getFavoriteFolder(
    folderId: number,
    page: number,
    sort: FavoriteSort,
  ): Promise<Result<GetFavoriteResult, CommandError>> {
    return runCommand<GetFavoriteResult>(() =>
      TAURI_INVOKE<GetFavoriteResult>('get_favorite_folder', { folderId, page, sort }),
    )
  },
  /** 获取每周必看的档期和分类。 */
  async getWeeklyInfo(): Promise<Result<GetWeeklyInfoRespData, CommandError>> {
    return runCommand<GetWeeklyInfoRespData>(() => TAURI_INVOKE<GetWeeklyInfoRespData>('get_weekly_info'))
  },
  /** 按档期和分类获取每周必看漫画。 */
  async getWeekly(categoryId: string, typeId: string): Promise<Result<GetWeeklyResult, CommandError>> {
    return runCommand<GetWeeklyResult>(() => TAURI_INVOKE<GetWeeklyResult>('get_weekly', { categoryId, typeId }))
  },
  /** 获取当前 JM 用户资料。 */
  async getUserProfile(): Promise<Result<GetUserProfileRespData, CommandError>> {
    return runCommand<GetUserProfileRespData>(() => TAURI_INVOKE<GetUserProfileRespData>('get_user_profile'))
  },
  /** 创建单个章节下载任务。 */
  async createDownloadTask(comic: Comic, chapterId: number): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('create_download_task', { comic, chapterId }))
  },
  /** 批量创建章节下载任务。 */
  async createDownloadTasks(comic: Comic, chapterIds: number[]): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('create_download_tasks', { comic, chapterIds }))
  },
  /** 暂停指定章节的下载任务。 */
  async pauseDownloadTask(chapterId: number): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('pause_download_task', { chapterId }))
  },
  /** 继续指定章节的下载任务。 */
  async resumeDownloadTask(chapterId: number): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('resume_download_task', { chapterId }))
  },
  /** 删除指定章节的下载任务。 */
  async deleteDownloadTask(chapterId: number): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('delete_download_task', { chapterId }))
  },
  /** 下载整本漫画，可指定章节集合。 */
  async downloadComic(aid: number): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('download_comic', { aid }))
  },
  /** 后台创建收藏夹全部漫画的下载任务。 */
  async downloadAllFavorites(): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('download_all_favorites'))
  },
  /** 后台刷新本地库存漫画的章节状态。 */
  async updateDownloadedComics(): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('update_downloaded_comics'))
  },
  /** 桌面版遗留：在文件管理器中显示路径，Web 端为空实现。 */
  async showPathInFileManager(path: string): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('show_path_in_file_manager', { path }))
  },
  /** 同步收藏夹并返回最新结果。 */
  async syncFavoriteFolder(): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('sync_favorite_folder'))
  },
  /** 检查已下载漫画是否有更新；`force` 为真时忽略冷却。 */
  async checkDownloadedUpdates(force = false): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('check_downloaded_updates', { force }))
  },
  /** 读取已保存的更新检查结果。 */
  async getDownloadedUpdates(): Promise<ComicUpdateStatus[]> {
    return await TAURI_INVOKE<ComicUpdateStatus[]>('get_downloaded_updates')
  },
  /** 获取本地已下载漫画列表。 */
  async getDownloadedComics(): Promise<Comic[]> {
    return await TAURI_INVOKE<Comic[]>('get_downloaded_comics')
  },
  /** 获取单本本地漫画；书架续读用它避免扫描整个库存。 */
  async getLibraryComic(comicId: number): Promise<Comic> {
    return await TAURI_INVOKE<Comic>('get_library_comic', { comicId })
  },
  /** 删除已下载的整本漫画及其本地文件。 */
  async deleteDownloadedComic(comicId: number): Promise<DeleteDownloadResult> {
    return await TAURI_INVOKE<DeleteDownloadResult>('delete_downloaded_comic', { comicId })
  },
  /** 删除已下载漫画中的指定章节。 */
  async deleteDownloadedChapter(comicId: number, chapterId: number): Promise<DeleteDownloadResult> {
    return await TAURI_INVOKE<DeleteDownloadResult>('delete_downloaded_chapter', { comicId, chapterId })
  },
  /** 获取本地已下载/归档章节的阅读页清单。 */
  async getReaderPages(comicId: number, chapterId: number, signal?: AbortSignal): Promise<PageList> {
    return await TAURI_INVOKE<PageList>('get_reader_pages', { comicId, chapterId }, signal)
  },
  /** 获取未下载章节的在线阅读页清单；已读页面会边看边保存到下载目录，但不创建下载任务。 */
  async getOnlineReaderPages(comicId: number, chapterId: number, signal?: AbortSignal): Promise<PageList> {
    return await TAURI_INVOKE<PageList>('get_online_reader_pages', { comicId, chapterId }, signal)
  },
  /** 读取指定章节的阅读进度。 */
  async getReadingProgress(comicId: number, chapterId: number): Promise<ReadingProgress | null> {
    return await TAURI_INVOKE<ReadingProgress | null>('get_reading_progress', { comicId, chapterId })
  },
  /** 保存指定章节的阅读进度，可附带续读所需的漫画与章节名称；`keepalive` 用于页面关闭时尽力提交。 */
  async saveReadingProgress(
    comicId: number,
    chapterId: number,
    page: number,
    pageCount: number,
    completed?: boolean,
    comicName?: string,
    chapterTitle?: string,
    keepalive = false,
  ): Promise<ReadingProgress> {
    return await TAURI_INVOKE<ReadingProgress>('save_reading_progress', {
      comicId,
      chapterId,
      page,
      pageCount,
      completed,
      comicName,
      chapterTitle,
      keepalive,
    })
  },
  /** 按漫画批量读取所有章节的阅读进度。 */
  async getComicProgress(comicId: number): Promise<ReadingProgress[]> {
    return await TAURI_INVOKE<ReadingProgress[]>('get_comic_progress', { comicId })
  },
  /** 获取最近阅读列表，使用游标分页。 */
  async getContinueReading(limit = 12, cursor?: string): Promise<ContinueReadingPage> {
    return await TAURI_INVOKE<ContinueReadingPage>('get_continue_reading', { limit, cursor })
  },
  /** 把整本漫画导出为 CBZ。 */
  async exportCbz(comic: Comic): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('export_cbz', { comic }))
  },
  /** 把整本漫画导出为 PDF。 */
  async exportPdf(comic: Comic): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('export_pdf', { comic }))
  },
  /** 把指定章节导出为 CBZ。 */
  async exportCbzChapters(comic: Comic, chapterIds: number[]): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('export_cbz_chapters', { comic, chapterIds }))
  },
  /** 把指定章节导出为 PDF。 */
  async exportPdfChapters(comic: Comic, chapterIds: number[]): Promise<Result<null, CommandError>> {
    return runCommand<null>(() => TAURI_INVOKE<null>('export_pdf_chapters', { comic, chapterIds }))
  },
  /** 获取最近的导出任务历史，支持刷新与 SSE 重连后恢复导出中心。 */
  async listExports(): Promise<ExportTaskRecord[]> {
    return await TAURI_INVOKE<ExportTaskRecord[]>('list_exports')
  },
  /** 删除一条已结束的导出记录，并清理其位于导出目录内的产物。 */
  async deleteExport(exportId: string): Promise<void> {
    return await TAURI_INVOKE<void>('delete_export', { exportId })
  },
  /** 检查指定本地漫画的章节完整性（空目录、缺页或损坏图片）。 */
  async checkComicIntegrity(comicId: number): Promise<ComicIntegrityReport> {
    return await TAURI_INVOKE<ComicIntegrityReport>('check_comic_integrity', { comicId })
  },
  /** 列出备份目录中的自动备份与恢复前快照。 */
  async listStoredBackups(): Promise<BackupArchiveInfo[]> {
    return await TAURI_INVOKE<BackupArchiveInfo[]>('list_stored_backups')
  },
  /** 获取各数据目录的存储占用概览。 */
  async getStorageOverview(): Promise<StorageOverview> {
    return await TAURI_INVOKE<StorageOverview>('get_storage_overview')
  },
  /** 手动按保留策略清理临时文件、过期导出、日志与阅读缓存。 */
  async cleanupStorage(): Promise<CleanupReport> {
    return await TAURI_INVOKE<CleanupReport>('cleanup_storage')
  },
  /** 统计日志目录占用空间。 */
  async getLogsDirSize(): Promise<Result<number, CommandError>> {
    return runCommand<number>(() => TAURI_INVOKE<number>('get_logs_dir_size'))
  },
  /** 同步单本漫画的本地下载状态。 */
  async getSyncedComic(comic: Comic): Promise<Result<Comic, CommandError>> {
    return runCommand<Comic>(() => TAURI_INVOKE<Comic>('get_synced_comic', { comic }))
  },
  /** 同步收藏夹结果中某本漫画的状态。 */
  async getSyncedComicInFavorite(comic: ComicInFavorite): Promise<Result<ComicInFavorite, CommandError>> {
    return runCommand<ComicInFavorite>(() => TAURI_INVOKE<ComicInFavorite>('get_synced_comic_in_favorite', { comic }))
  },
  /** 同步搜索结果中某本漫画的状态。 */
  async getSyncedComicInSearch(comic: ComicInSearch): Promise<Result<ComicInSearch, CommandError>> {
    return runCommand<ComicInSearch>(() => TAURI_INVOKE<ComicInSearch>('get_synced_comic_in_search', { comic }))
  },
  /** 同步每周必看结果中某本漫画的状态。 */
  async getSyncedComicInWeekly(comic: ComicInWeekly): Promise<Result<ComicInWeekly, CommandError>> {
    return runCommand<ComicInWeekly>(() => TAURI_INVOKE<ComicInWeekly>('get_synced_comic_in_weekly', { comic }))
  },
  /** 打开日志文件；仅加载最近 `limit` 行，默认由服务端返回最近 5000 行。 */
  async openLogFile(path: string, limit?: number): Promise<Result<LogMetadata[], CommandError>> {
    return runCommand<LogMetadata[]>(() => TAURI_INVOKE<LogMetadata[]>('open_log_file', { path, limit }))
  },
  /** 获取当前下载任务快照。 */
  async getDownloadTasks(): Promise<TaskSnapshot[]> {
    return await TAURI_INVOKE<TaskSnapshot[]>('get_download_tasks')
  },
  /** 列出日志文件。 */
  async getLogFiles(): Promise<LogFileInfo[]> {
    return await TAURI_INVOKE<LogFileInfo[]>('get_log_files')
  },
  /** 获取当前 Web 管理员；未登录返回 `null`。 */
  async authMe(): Promise<CurrentUser | null> {
    return await TAURI_INVOKE<CurrentUser | null>('auth_me')
  },
  /** Web 管理员登录。 */
  async authLogin(username: string, password: string): Promise<CurrentUser> {
    return await TAURI_INVOKE<CurrentUser>('auth_login', { username, password })
  },
  /** 退出 Web 管理员登录。 */
  async authLogout(): Promise<void> {
    return await TAURI_INVOKE<void>('auth_logout')
  },
  /** 修改 Web 管理员密码。 */
  async authChangePassword(currentPassword: string, newPassword: string): Promise<void> {
    return await TAURI_INVOKE<void>('auth_change_password', { currentPassword, newPassword })
  },
  /** 清除已保存的 JM 凭据。 */
  async jmClearCredentials(): Promise<Config> {
    return await TAURI_INVOKE<Config>('jm_clear_credentials')
  },
}
