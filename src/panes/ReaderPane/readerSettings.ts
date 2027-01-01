// 阅读器设置类型、默认值、本地缓存读写与下拉选项。

export type ReaderMode = 'paged' | 'webtoon'
export type ReaderDirection = 'ltr' | 'rtl'
export type ReaderFit = 'screen' | 'width' | 'height' | 'original'
export type ReaderBackground = 'black' | 'gray' | 'white'
export type ReaderTheme = 'auto' | 'light' | 'dark'

export type ReaderSettings = {
  mode: ReaderMode
  direction: ReaderDirection
  fit: ReaderFit
  doublePage: boolean
  background: ReaderBackground
  theme: ReaderTheme
  tapZones: boolean
  chapterTapZones: boolean
  /** Webtoon 当前页之后预取的页数，翻页模式使用固定的小窗口。 */
  preloadAhead: number
}

export const SETTINGS_KEY = 'jmcomic.reader.settings.v1'

/** 低配手机/平板默认少预取，避免刚打开章节就占用过多带宽和解码内存。 */
export function recommendedPreloadAhead(): number {
  const navigatorWithMemory = navigator as Navigator & { deviceMemory?: number }
  const memory = navigatorWithMemory.deviceMemory
  const cores = navigator.hardwareConcurrency
  if ((memory !== undefined && memory <= 2) || (cores !== undefined && cores <= 2)) {
    return 4
  }
  return 8
}

export const DEFAULT_SETTINGS: ReaderSettings = {
  mode: 'paged',
  direction: 'ltr',
  fit: 'screen',
  doublePage: false,
  background: 'black',
  theme: 'auto',
  tapZones: true,
  chapterTapZones: true,
  preloadAhead: recommendedPreloadAhead(),
}

/** 将预加载页数限制在 0-20；非法值使用默认值。 */
export function normalizePreloadAhead(value: unknown, fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return fallback
  }
  return Math.min(20, Math.max(0, Math.trunc(value)))
}

/** 从 localStorage 读取阅读器设置，并做范围校正。 */
export function loadSettings(): ReaderSettings {
  try {
    const raw = window.localStorage.getItem(SETTINGS_KEY)
    if (raw === null) {
      return { ...DEFAULT_SETTINGS }
    }
    const parsed = JSON.parse(raw) as Partial<ReaderSettings>
    return {
      ...DEFAULT_SETTINGS,
      ...parsed,
      preloadAhead: normalizePreloadAhead(parsed.preloadAhead, DEFAULT_SETTINGS.preloadAhead),
    }
  } catch {
    return { ...DEFAULT_SETTINGS }
  }
}

/** 把当前阅读器设置写回 localStorage；存储满或隐私模式失败时忽略，不影响阅读。 */
export function saveSettings(settings: ReaderSettings): void {
  try {
    window.localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings))
  } catch {
    // 设置保存失败不阻断当前阅读会话，下次修改时仍会重试写入。
  }
}

export const themeOptions = [
  { label: '跟随系统', value: 'auto' },
  { label: '白天模式', value: 'light' },
  { label: '夜晚模式', value: 'dark' },
]
export const fitOptions = [
  { label: '适应屏幕', value: 'screen' },
  { label: '适应宽度', value: 'width' },
  { label: '适应高度', value: 'height' },
  { label: '原始尺寸', value: 'original' },
]
export const modeOptions = [
  { label: '翻页', value: 'paged' },
  { label: '纵向滚动', value: 'webtoon' },
]
export const directionOptions = [
  { label: '从左到右', value: 'ltr' },
  { label: '从右到左', value: 'rtl' },
]
export const backgroundOptions: Array<{ label: string; value: ReaderBackground }> = [
  { label: '深黑', value: 'black' },
  { label: '深灰', value: 'gray' },
  { label: '浅色', value: 'white' },
]
