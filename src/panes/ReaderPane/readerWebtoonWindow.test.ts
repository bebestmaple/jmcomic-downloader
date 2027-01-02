import { describe, expect, it } from 'vitest'
import { shouldMountWebtoonPage, webtoonMountWindow } from './readerWebtoonWindow.ts'

describe('readerWebtoonWindow', () => {
  it('当前页附近按前后窗口挂载图片，窗口外不挂载', () => {
    const window = webtoonMountWindow(10, 8, 30)
    expect(window).toEqual({ start: 8, end: 18 })
    expect(shouldMountWebtoonPage(7, 10, 8, 30)).toBe(false)
    expect(shouldMountWebtoonPage(8, 10, 8, 30)).toBe(true)
    expect(shouldMountWebtoonPage(18, 10, 8, 30)).toBe(true)
    expect(shouldMountWebtoonPage(19, 10, 8, 30)).toBe(false)
  })

  it('边界页码、小预取窗口与空章节保持稳定', () => {
    expect(webtoonMountWindow(1, 0, 5)).toEqual({ start: 1, end: 3 })
    expect(webtoonMountWindow(5, 4, 5)).toEqual({ start: 3, end: 5 })
    expect(webtoonMountWindow(99, 8, 12)).toEqual({ start: 10, end: 12 })
    expect(webtoonMountWindow(1, 8, 0)).toEqual({ start: 0, end: -1 })
    expect(shouldMountWebtoonPage(1, 1, 8, 0)).toBe(false)
    expect(shouldMountWebtoonPage(1.5, 1, 8, 5)).toBe(false)
  })
})
