// 前端 API 类型定义：与 Rust 侧 DTO 及 SSE 事件结构对应。

/** JM API 域名选择模式。 */
export type ApiDomainMode = 'Domain1' | 'Domain2' | 'Domain3' | 'Domain4' | 'Domain5' | 'Custom'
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
export type ChapterInfo = {
  chapterId: number
  chapterTitle: string
  order: number
  /**
   * 是否曾导出过 PDF
   */
  isPdfExported: boolean
  /**
   * 是否曾导出过 CBZ
   */
  isCbzExported: boolean
  isDownloaded?: boolean | null
  chapterDownloadDir?: string | null
}
/** 漫画详情与章节列表。 */
export type Comic = {
  id: number
  name: string
  addtime: string
  description: string
  total_views: string
  likes: string
  chapterInfos: ChapterInfo[]
  series_id: string
  comment_total: string
  author: string[]
  tags: string[]
  works: string[]
  actors: string[]
  related_list: RelatedListRespData[]
  liked: boolean
  is_favorite: boolean
  is_aids: boolean
  isDownloaded?: boolean | null
  comicDownloadDir?: string | null
}
/** 收藏夹中的漫画条目。 */
export type ComicInFavorite = {
  id: number
  author: string
  description: string | null
  name: string
  latestEp: string | null
  latestEpAid: string | null
  image: string
  category: CategoryRespData
  categorySub: CategorySubRespData
  isDownloaded: boolean
  comicDownloadDir: string
}
/** 搜索/推荐列表中的漫画条目。 */
export type ComicInSearch = {
  id: number
  author: string
  name: string
  image: string
  category: CategoryRespData
  categorySub: CategorySubRespData
  liked: boolean
  isFavorite: boolean
  updateAt: number
  isDownloaded: boolean
  comicDownloadDir: string
}
/** 每周必看中的漫画条目。 */
export type ComicInWeekly = {
  id: number
  author: string
  description: string
  name: string
  image: string
  category: Category
  category_sub: CategorySub
  liked: boolean
  is_favorite: boolean
  update_at: number
  is_downloaded: boolean
  comic_download_dir: string
}
/** 已下载漫画的更新检查结果。 */
export type ComicUpdateStatus = {
  comicId: number
  checkedAt: number
  localChapters: number
  remoteChapters: number
  missingChapters: number
  latestChapterTitle: string | null
  hasUpdate: boolean
  error: string | null
}
/** 检查已下载漫画更新的事件。 */
export type CheckDownloadedUpdatesEvent =
  | { event: 'Start'; data: { total: number } }
  | {
      event: 'Progress'
      data: {
        current: number
        total: number
        comicId: number
        comicTitle: string
        remoteChapters: number
        localChapters: number
        missingChapters: number
        latestChapterTitle: string | null
        hasUpdate: boolean
      }
    }
  | { event: 'End'; data: { checked: number; updated: number; failed: number; skipped: number } }
/** 命令失败时的错误结构。 */
export type CommandError = { err_title: string; message: string }
/** 阅读图片转码目标格式。 */
export type ExportTaskRecord = {
  id: string
  comicId: number
  comicTitle: string
  format: string
  state: 'Running' | 'Pending' | 'Completed' | 'Failed' | 'Interrupted' | string
  outputPath: string | null
  createdAt: number
  updatedAt: number
}
export type ExportProgressState = 'Processing' | 'Error' | 'End'
export type ChapterIntegrityIssue = { chapterId: number; kind: string; detail: string }
export type ComicIntegrityReport = { comicId: number; checkedChapters: number; issues: ChapterIntegrityIssue[] }
export type BackupArchiveInfo = { name: string; kind: string; sizeBytes: number; modifiedAt: number }
export type ReaderImageTranscodeFormat = 'Auto' | 'Jpeg' | 'Webp' | 'Png'
/** 前端使用的运行配置。 */
export type Config = {
  username: string
  password: string
  downloadDir: string
  exportDir: string
  downloadFormat: DownloadFormat
  dirFmt: string
  proxyMode: ProxyMode
  proxyHost: string
  proxyPort: number
  enableFileLogger: boolean
  logLevel: LogLevel
  chapterConcurrency: number
  chapterDownloadIntervalSec: number
  imgConcurrency: number
  imgDownloadIntervalSec: number
  downloadAllFavoritesIntervalSec: number
  updateDownloadedComicsIntervalSec: number
  dirScanCacheTtlSec: number
  apiDomainMode: ApiDomainMode
  customApiDomain: string
  shouldDownloadCover: boolean
  dirNameNormalization: DirNameNormalization
  createPdfConcurrency: number
  enableMergePdf: boolean
  exportRetentionDays: number
  autoBackupEnabled: boolean
  autoBackupIntervalHours: number
  autoBackupRetentionCount: number
  maintenanceIntervalHours: number
  orphanTempRetentionHours: number
  logRetentionDays: number
  downloadTempZipTtlMinutes: number
  /**
   * 导出跳过模式
   */
  exportSkipMode: ExportSkipMode
  readerImageTranscodeEnabled: boolean
  readerImageTranscodeFormat: ReaderImageTranscodeFormat
  readerImageQuality: number
  readerImageCacheTtlHours: number
  readerImageCacheMaxMb: number
  readerImageMaxPixelsMegapixels: number
  comicUpdateCheckDelaySec: number
  comicUpdateCheckMinIntervalHours: number
  comicUpdateCheckBatchSize: number
  comicUpdateCheckCooldownMinutes: number
  comicUpdateCheckAutoHours: number
}
/**
 * 目录名简繁转换
 */
/** 下载目录名简繁转换策略。 */
export type DirNameNormalization = 'Disabled' | 'Simplified' | 'Traditional'
/** 一键下载收藏夹的后台事件。 */
export type DownloadAllFavoritesEvent =
  | { event: 'GetFavoritesStart' }
  | { event: 'GetComicsProgress'; data: { current: number; total: number } }
  | { event: 'StartCreateDownloadTasks'; data: { comicId: number; comicTitle: string; current: number; total: number } }
  | { event: 'CreatingDownloadTask'; data: { comicId: number; current: number } }
  | { event: 'EndCreateDownloadTasks'; data: { comicId: number } }
  | { event: 'GetComicsEnd' }
/** 下载任务事件。 */
export type DownloadEvent =
  | { event: 'Speed'; data: { speed: string } }
  | { event: 'Sleeping'; data: { chapterId: number; remainingSec: number } }
  | {
      event: 'TaskCreate'
      data: {
        state: DownloadTaskState
        comicId: number
        comicName: string
        chapterInfo: ChapterInfo
        downloadedImgCount: number
        totalImgCount: number
      }
    }
  | { event: 'TaskDelete'; data: { chapterId: number } }
  | {
      event: 'TaskUpdate'
      data: {
        chapterId: number
        state: DownloadTaskState
        downloadedImgCount: number
        totalImgCount: number
        errorReason: string | null
      }
    }
/** 下载图片格式。 */
export type DownloadFormat = 'Jpeg' | 'Png' | 'Webp'
/** 下载任务状态。 */
export type DownloadTaskState = 'Pending' | 'Downloading' | 'Paused' | 'Completed' | 'Failed'
/** CBZ 导出事件。 */
export type ExportCbzEvent =
  | { event: 'Start'; data: { uuid: string; comicTitle: string; total: number } }
  | { event: 'Progress'; data: { uuid: string; current: number } }
  | { event: 'Error'; data: { uuid: string } }
  | { event: 'End'; data: { uuid: string; comicId: number; chapterExportDir: string } }
/** PDF 导出事件。 */
export type ExportPdfEvent =
  | { event: 'CreateStart'; data: { uuid: string; comicTitle: string; total: number } }
  | { event: 'CreateProgress'; data: { uuid: string; current: number } }
  | { event: 'CreateError'; data: { uuid: string } }
  | { event: 'CreateEnd'; data: { uuid: string; comicId: number; chapterExportDir: string } }
  | { event: 'MergeStart'; data: { uuid: string; comicTitle: string; total: number } }
  | { event: 'MergeProgress'; data: { uuid: string; current: number } }
  | { event: 'MergeError'; data: { uuid: string } }
  | { event: 'MergeEnd'; data: { uuid: string; comicId: number; chapterExportDir: string } }
/**
 * 导出跳过模式
 */
/** 整本导出时的跳过策略。 */
export type ExportSkipMode =
  /**
   * 每次重新导出所有章节
   */
  | 'None'
  /**
   * 跳过本地已存在的导出文件
   */
  | 'SkipExisting'
  /**
   * 跳过曾导出过的章节（即使本地文件已删除）
   */
  | 'SkipExported'
/** 收藏夹文件夹。 */
export type FavoriteFolderRespData = { FID: string; UID: string; name: string }
/** 收藏夹排序方式。 */
export type FavoriteSort = 'FavoriteTime' | 'UpdateTime'
/** 收藏夹分页结果。 */
export type GetFavoriteResult = {
  list: ComicInFavorite[]
  folderList: FavoriteFolderRespData[]
  total: number
  count: number
}
/** JM 用户资料。 */
export type GetUserProfileRespData = {
  uid: string
  username: string
  email: string
  emailverified: string
  photo: string
  fname: string
  gender: string
  message: string | null
  coin: number
  album_favorites: number
  s: string
  level_name: string
  level: number
  nextLevelExp: number
  exp: string
  expPercent: number
  album_favorites_max: number
  ad_free: boolean
  charge: string
  jar: string
  invitation_qrcode: string
  invitation_url: string
  invited_cnt: string
}
/** 每周必看档期与分类元信息。 */
export type GetWeeklyInfoRespData = { categories: CategoryInWeeklyInfo[]; type: WeeklyType[] }
/** 每周必看结果。 */
export type GetWeeklyResult = { total: number; list: ComicInWeekly[] }
/** 任意 JSON 值。 */
export type JsonValue = null | boolean | number | string | JsonValue[] | { [key in string]: JsonValue }
/** 实时日志事件。 */
export type LogEvent = { jsonRaw: string }
/** 在线阅读整章转为正式下载后广播，前端据此同步漫画详情、列表状态与库存/书架。 */
export type OnlineChapterFinalizedEvent = { event: 'Finalized'; data: { comicId: number; chapterId: number } }
/** 日志级别。 */
export type LogLevel = 'TRACE' | 'DEBUG' | 'INFO' | 'WARN' | 'ERROR'
/** 结构化日志元数据。 */
export type LogMetadata = {
  timestamp: string
  level: LogLevel
  fields: { [key in string]: JsonValue }
  target: string
  filename: string
  line_number: number
  span?: JsonValue
  spans?: LogSpan[]
}
/** 日志关联的 tracing span。 */
export type LogSpan = {
  [key in string]: null | boolean | number | string | JsonValue[] | { [key in string]: JsonValue }
} & { name: string }
/** 网络代理模式。 */
export type ProxyMode = 'System' | 'NoProxy' | 'Custom'
/** 关联漫画条目。 */
export type RelatedListRespData = { id: string; author: string; name: string; image: string }
/** 搜索结果分页数据。 */
export type SearchResult = { searchQuery: string; total: number; content: ComicInSearch[] }
/** 搜索结果是列表还是单本漫画。 */
export type SearchResultVariant = { SearchResult: SearchResult } | { Comic: Comic }
/** 排行榜分类。 */
export type RankingCategory =
  'All' | 'Doujin' | 'Single' | 'Short' | 'Another' | 'Hanman' | 'Meiman' | 'DoujinCosplay' | 'ThreeD' | 'EnglishSite'
/** 排行榜周期。 */
export type RankingPeriod = 'Day' | 'Week' | 'Month'
/** 搜索范围。 */
export type SearchScope = 'Site' | 'Work' | 'Author' | 'Tag' | 'Actor'
/** 搜索结果排序。 */
export type SearchSort = 'Latest' | 'View' | 'Picture' | 'Like'
/** 搜索时间范围。 */
export type SearchTime = 'All' | 'Day' | 'Week' | 'Month'
/** 批量更新本地库存的后台事件。 */
export type UpdateDownloadedComicsEvent =
  | { event: 'GetComicStart'; data: { total: number } }
  | { event: 'GetComicProgress'; data: { current: number; total: number } }
  | { event: 'CreateDownloadTasksStart'; data: { comicId: number; comicTitle: string; current: number; total: number } }
  | { event: 'CreateDownloadTaskProgress'; data: { comicId: number; current: number } }
  | { event: 'CreateDownloadTasksEnd'; data: { comicId: number } }
  | { event: 'GetComicEnd' }
/** 每周必看分类。 */
export type WeeklyType = { id: string; title: string }

/** 当前 Web 管理员。 */
export type CurrentUser = { id: number; username: string }
/** 下载任务快照。 */
export type TaskSnapshot = {
  state: DownloadTaskState
  comicId: number
  comicName: string
  chapterInfo: ChapterInfo
  downloadedImgCount: number
  totalImgCount: number
  errorReason: string | null
}
/** 日志文件元信息。 */
export type LogFileInfo = { name: string; path: string; size: number; modifiedAt: number }
/** 单个存储分区的占用统计。 */
export type StorageBucket = { bytes: number; files: number }
/** 下载目录所在文件系统的容量信息。 */
export type DiskUsage = {
  totalBytes: number
  availableBytes: number
  usedBytes: number
  availablePercent: number
  lowSpace: boolean
}
/** 各数据目录的存储占用总览。 */
export type StorageOverview = {
  downloads: StorageBucket
  onlineStaging: StorageBucket
  exports: StorageBucket
  temp: StorageBucket
  logs: StorageBucket
  readerCache: StorageBucket
  database: StorageBucket
  secrets: StorageBucket
  totalBytes: number
  totalFiles: number
  disk?: DiskUsage | null
}
/** 删除本地库存后的释放统计。 */
export type DeleteDownloadResult = { freedBytes: number; freedFiles: number }
/** 手动清理结果统计。 */
export type CleanupReport = {
  orphanTempDirs: number
  tempFiles: number
  exportFiles: number
  logFiles: number
  readerCacheFiles: number
  readerCacheFreedBytes: number
}
/** 阅读器单页信息。 */
export type PageInfo = { page: number; url: string }
/** 章节阅读页清单。 */
export type PageList = { pages: PageInfo[]; pageCount: number; source: 'directory' | 'archive' | 'online' }
/** 章节阅读进度。 */
export type ReadingProgress = {
  comicId: number
  chapterId: number
  page: number
  pageCount: number
  completed: boolean
  updatedAt: number
}
/** 继续阅读条目。 */
export type ContinueReadingItem = {
  comicId: number
  comicName: string
  coverUrl: string
  chapterId: number
  chapterTitle: string
  page: number
  pageCount: number
  updatedAt: number
  online: boolean
}
/** 继续阅读分页结果。 */
export type ContinueReadingPage = { items: ContinueReadingItem[]; hasMore: boolean; nextCursor?: string }

/** 本地库存快照：`stale=true` 表示服务端返回了旧缓存并正在后台刷新。 */
export type DownloadedComicsSnapshot = { comics: Comic[]; stale: boolean }

/** 命令结果：成功 `data` 或失败 `error`。 */
export type Result<T, E> = { status: 'ok'; data: T } | { status: 'error'; error: E }
