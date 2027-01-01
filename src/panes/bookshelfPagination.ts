import type { ContinueReadingItem } from '../bindings'

/**
 * 把新一页书架记录追加到已有列表。
 *
 * 服务端按漫画去重，但阅读进度在两页之间变化时，同一条记录仍可能再次出现；
 * 这里按“漫画 + 章节”去重，避免书架出现重复卡片。返回新数组，方便单元测试。
 */
export function appendContinueItems(
  current: ContinueReadingItem[],
  incoming: ContinueReadingItem[],
): ContinueReadingItem[] {
  const seen = new Set(current.map((item) => `${item.comicId}-${item.chapterId}`))
  const merged = [...current]
  for (const item of incoming) {
    const key = `${item.comicId}-${item.chapterId}`
    if (seen.has(key)) {
      continue
    }
    seen.add(key)
    merged.push(item)
  }
  return merged
}
