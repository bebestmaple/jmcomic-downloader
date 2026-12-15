import { DownloadEvent } from './bindings.ts'

/** 当前主页面标签。 */
export type CurrentTabName = 'recommend' | 'search' | 'bookshelf' | 'favorite' | 'weekly' | 'downloaded' | 'progress' | 'chapter'
/** 进度页内部的标签页。 */
export type ProgressesPaneTabName = 'uncompleted' | 'completed' | 'export'

/** 下载进度展示数据，含百分比与状态指示文案。 */
export type ProgressData = Extract<DownloadEvent, { event: 'TaskCreate' }>['data'] & {
  /** 下载完成百分比。 */
  percentage: number
  /** 进度状态指示文案。 */
  indicator: string
}
