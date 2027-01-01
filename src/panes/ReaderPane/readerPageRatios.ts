// Webtoon 图片宽高比本地缓存：提前按比例占位，减少未加载页高度跳变导致的位置漂移。

/** 宽高比缓存键：按漫画、章节、页码隔离，避免不同章节同页码互相干扰。 */
export function pageRatioKey(comicId: number, chapterId: number, page: number): string {
  return `${comicId}:${chapterId}:${page}`
}

/** 将图片宽高比限制在合理范围内，过滤异常尺寸。 */
function isValidRatio(ratio: unknown): ratio is number {
  return typeof ratio === 'number' && Number.isFinite(ratio) && ratio >= 0.05 && ratio <= 20
}

/** 从 localStorage 读取宽高比缓存；损坏数据或存储不可用时回退为空表。 */
export function loadPageRatios(): Record<string, number> {
  try {
    const raw = window.localStorage.getItem(PAGE_RATIOS_KEY)
    if (raw === null) {
      return {}
    }
    const parsed: unknown = JSON.parse(raw)
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
      return {}
    }
    const result: Record<string, number> = {}
    for (const [key, value] of Object.entries(parsed)) {
      if (isValidRatio(value)) {
        result[key] = value
      }
    }
    return result
  } catch {
    return {}
  }
}

/**
 * 记录一页的宽高比。
 *
 * 返回 true 表示比例有新增或明显变化；同时按插入顺序裁剪超出上限的旧键。
 */
export function rememberPageRatio(
  ratios: Record<string, number>,
  key: string,
  naturalWidth: number,
  naturalHeight: number,
): boolean {
  if (!Number.isFinite(naturalWidth) || !Number.isFinite(naturalHeight) || naturalWidth <= 0 || naturalHeight <= 0) {
    return false
  }
  const ratio = Number((naturalHeight / naturalWidth).toFixed(5))
  if (!isValidRatio(ratio)) {
    return false
  }
  const previous = ratios[key]
  if (previous !== undefined && Math.abs(previous - ratio) < 0.0005) {
    return false
  }
  ratios[key] = ratio
  const keys = Object.keys(ratios)
  for (let index = 0; index < keys.length - PAGE_RATIOS_MAX_ENTRIES; index += 1) {
    const expired = keys[index]
    if (expired !== undefined) {
      delete ratios[expired]
    }
  }
  return true
}

/** 读取指定页缓存的比例；不存在或非法时返回 undefined。 */
export function getPageRatio(ratios: Record<string, number>, key: string): number | undefined {
  const ratio = ratios[key]
  return isValidRatio(ratio) ? ratio : undefined
}

/** 把宽高比缓存写回 localStorage；存储满或隐私模式失败时忽略。 */
export function savePageRatios(ratios: Record<string, number>): void {
  try {
    window.localStorage.setItem(PAGE_RATIOS_KEY, JSON.stringify(ratios))
  } catch {
    // 存储不可用不影响阅读，缺失比例只会回退到默认占位高度。
  }
}

const PAGE_RATIOS_KEY = 'jmcomic.reader.page-ratios.v1'
const PAGE_RATIOS_MAX_ENTRIES = 1200
