/** 单页预取窗口向前后展开时，按离当前页由近到远生成页码列表；同距离时优先后面的页。 */
export function buildPrefetchPages(current: number, total: number, ahead: number, behind = 0): number[] {
  if (total <= 0) {
    return []
  }
  const forward = Math.max(0, Math.trunc(ahead))
  const backward = Math.max(0, Math.trunc(behind))
  const result: number[] = []
  for (let offset = 1; offset <= Math.max(forward, backward); offset += 1) {
    const next = current + offset
    if (offset <= forward && next <= total) {
      result.push(next)
    }
    const previous = current - offset
    if (offset <= backward && previous >= 1) {
      result.push(previous)
    }
  }
  return result
}

/** 距离章末剩余页数达到预读提前量时开始准备下一章，至少留到第 2 页再触发。 */
export function shouldPrefetchNextChapter(current: number, total: number, lead = 4): boolean {
  if (total <= 1) {
    return false
  }
  const safeLead = Math.max(1, Math.trunc(lead))
  const startPage = Math.max(2, total - safeLead + 1)
  return current >= startPage
}

/** 下一章预取的图片数量：低配预取设置为 2 张，常规为 3 张，避免进入下一章后等待后续页。 */
export function nextChapterImageLimit(preloadAhead: number): number {
  return preloadAhead <= 4 ? 2 : 3
}
