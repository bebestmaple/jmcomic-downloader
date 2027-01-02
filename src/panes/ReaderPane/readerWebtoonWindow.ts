// Webtoon 模式图片挂载窗口计算：只保留当前页附近的图片节点，其余页面仅保留占位元素。

/** 当前页之前保留挂载的页数，避免快速向上滚动时出现空白。 */
const MOUNT_BEHIND_PAGES = 2

/** 当前页之后至少保留挂载的页数，避免预取窗口过小时下一屏图片未挂载。 */
const MOUNT_AHEAD_MIN_PAGES = 2

/** 返回应挂载图片的页码闭区间 `[start, end]`；空章节返回 `start > end`。 */
export function webtoonMountWindow(
  currentPage: number,
  preloadAhead: number,
  pageCount: number,
): { start: number; end: number } {
  const total = Math.max(0, Math.trunc(pageCount))
  if (total === 0) {
    return { start: 0, end: -1 }
  }
  const current = Math.min(Math.max(1, Math.trunc(currentPage) || 1), total)
  const ahead = Math.max(MOUNT_AHEAD_MIN_PAGES, Math.trunc(preloadAhead) || 0)
  return {
    start: Math.max(1, current - MOUNT_BEHIND_PAGES),
    end: Math.min(total, current + ahead),
  }
}

/** 判断指定页是否在 Webtoon 图片挂载窗口内。 */
export function shouldMountWebtoonPage(
  pageNumber: number,
  currentPage: number,
  preloadAhead: number,
  pageCount: number,
): boolean {
  if (!Number.isInteger(pageNumber)) {
    return false
  }
  const { start, end } = webtoonMountWindow(currentPage, preloadAhead, pageCount)
  return pageNumber >= start && pageNumber <= end
}
