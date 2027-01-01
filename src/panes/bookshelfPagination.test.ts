import { describe, expect, it } from 'vitest'
import type { ContinueReadingItem } from '../bindings'
import { appendContinueItems } from './bookshelfPagination'

/** 构造一条书架记录，只填写测试关心的字段。 */
function item(comicId: number, chapterId: number, page = 1): ContinueReadingItem {
  return {
    comicId,
    comicName: `漫画${comicId}`,
    coverUrl: `/cover/${comicId}`,
    chapterId,
    chapterTitle: `第${chapterId}话`,
    page,
    pageCount: 10,
    updatedAt: 1_700_000_000,
    online: false,
  }
}

describe('appendContinueItems', () => {
  it('按顺序追加新记录', () => {
    const merged = appendContinueItems([item(1, 10)], [item(2, 20), item(3, 30)])
    expect(merged.map((entry) => entry.comicId)).toEqual([1, 2, 3])
  })

  it('按漫画和章节去重，保留已有记录', () => {
    const existing = item(1, 10, 3)
    const merged = appendContinueItems([existing], [item(1, 10, 8), item(2, 20)])
    expect(merged).toHaveLength(2)
    expect(merged[0]).toBe(existing)
    expect(merged[0].page).toBe(3)
  })

  it('同一本漫画的新章节仍会追加', () => {
    const merged = appendContinueItems([item(1, 10)], [item(1, 11)])
    expect(merged.map((entry) => entry.chapterId)).toEqual([10, 11])
  })

  it('不修改原数组', () => {
    const current = [item(1, 10)]
    const merged = appendContinueItems(current, [item(2, 20)])
    expect(current).toHaveLength(1)
    expect(merged).toHaveLength(2)
  })

  it('空页返回一份副本', () => {
    const current = [item(1, 10)]
    const merged = appendContinueItems(current, [])
    expect(merged).toEqual(current)
    expect(merged).not.toBe(current)
  })
})
