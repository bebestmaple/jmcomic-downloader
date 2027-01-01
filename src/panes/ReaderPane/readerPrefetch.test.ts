import { describe, expect, it } from 'vitest'
import { buildPrefetchPages, nextChapterImageLimit, shouldPrefetchNextChapter } from './readerPrefetch.ts'

describe('阅读器预取窗口', () => {
  it('按离当前页由近到远排列，同距离时优先后面的页', () => {
    expect(buildPrefetchPages(3, 10, 2, 2)).toEqual([4, 2, 5, 1])
    expect(buildPrefetchPages(1, 10, 2, 2)).toEqual([2, 3])
    expect(buildPrefetchPages(10, 10, 2, 2)).toEqual([9, 8])
    expect(buildPrefetchPages(1, 0, 8, 0)).toEqual([])
  })

  it('Webtoon 只向后预取，翻页模式在页数不足时截断', () => {
    expect(buildPrefetchPages(2, 5, 4, 0)).toEqual([3, 4, 5])
    expect(buildPrefetchPages(2, 2, 2, 2)).toEqual([1])
  })

  it('接近章末提前量时触发下一章预取，极短章节不会第一页就切章预取', () => {
    expect(shouldPrefetchNextChapter(96, 100, 4)).toBe(false)
    expect(shouldPrefetchNextChapter(97, 100, 4)).toBe(true)
    expect(shouldPrefetchNextChapter(1, 3, 4)).toBe(false)
    expect(shouldPrefetchNextChapter(2, 3, 4)).toBe(true)
    expect(shouldPrefetchNextChapter(1, 1, 4)).toBe(false)
  })

  it('低配设备下一章少预取一张图片', () => {
    expect(nextChapterImageLimit(4)).toBe(2)
    expect(nextChapterImageLimit(0)).toBe(2)
    expect(nextChapterImageLimit(8)).toBe(3)
    expect(nextChapterImageLimit(20)).toBe(3)
  })
})
