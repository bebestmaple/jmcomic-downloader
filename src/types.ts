import { DownloadEvent } from './bindings.ts'

/** 当前主页面标签。 */
export type CurrentTabName =
  'recommend' | 'search' | 'bookshelf' | 'favorite' | 'weekly' | 'downloaded' | 'progress' | 'chapter'
/** 进度页内部的标签页。 */
export type ProgressesPaneTabName = 'uncompleted' | 'completed' | 'export'

/** 下载进度展示数据，含百分比与状态指示文案。 */
export type ProgressData = Extract<DownloadEvent, { event: 'TaskCreate' }>['data'] & {
  /** 下载完成百分比。 */
  percentage: number
  /** 进度状态指示文案。 */
  indicator: string
  /** 失败原因摘要；非失败状态为空。 */
  errorReason: string | null
}

/** 导出任务进度状态。 */
export type ExportProgressState = 'Processing' | 'Error' | 'End'

/** 导出任务进度展示数据，由全局事件桥维护。 */
export type ExportProgressData = {
  /** 导出任务 UUID。 */
  uuid: string
  /** 导出类型。 */
  exportType: 'cbz' | 'pdf'
  /** 当前状态。 */
  state: ExportProgressState
  /** 漫画标题。 */
  comicTitle: string
  /** 当前进度。 */
  current: number
  /** 总数。 */
  total: number
  /** 完成百分比。 */
  percentage: number
  /** 进度状态指示文案。 */
  indicator: string
  /** 可下载的导出文件或目录路径。 */
  chapterExportDir?: string
  /** 所属漫画 ID。 */
  comicId?: number
}
