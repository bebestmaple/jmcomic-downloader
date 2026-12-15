import { describe, expect, it } from 'vitest'
import { readerTapAction } from './readerGestures.ts'

describe('readerTapAction', () => {
  it('从左到右依次命中上一话、上一页、菜单、下一页、下一话', () => {
    expect(readerTapAction(0.05, 'ltr')).toBe('previousChapter')
    expect(readerTapAction(0.2, 'ltr')).toBe('previousPage')
    expect(readerTapAction(0.5, 'ltr')).toBe('menu')
    expect(readerTapAction(0.75, 'ltr')).toBe('nextPage')
    expect(readerTapAction(0.95, 'ltr')).toBe('nextChapter')
  })

  it('右到左只交换翻页方向，切章边缘保持物理位置', () => {
    expect(readerTapAction(0.05, 'rtl')).toBe('previousChapter')
    expect(readerTapAction(0.2, 'rtl')).toBe('nextPage')
    expect(readerTapAction(0.5, 'rtl')).toBe('menu')
    expect(readerTapAction(0.75, 'rtl')).toBe('previousPage')
    expect(readerTapAction(0.95, 'rtl')).toBe('nextChapter')
  })

  it('关闭切章区域后，左右只翻页，中间仍唤出菜单', () => {
    expect(readerTapAction(0.1, 'ltr', false)).toBe('previousPage')
    expect(readerTapAction(0.1, 'rtl', false)).toBe('nextPage')
    expect(readerTapAction(0.5, 'ltr', false)).toBe('menu')
    expect(readerTapAction(0.9, 'ltr', false)).toBe('nextPage')
    expect(readerTapAction(0.9, 'rtl', false)).toBe('previousPage')
  })

  it('比例超出阅读区时按边界截断', () => {
    expect(readerTapAction(-10, 'ltr')).toBe('previousChapter')
    expect(readerTapAction(10, 'ltr')).toBe('nextChapter')
  })

  it('边界值归属于右侧区间，避免同一像素同时命中两个动作', () => {
    expect(readerTapAction(0.12, 'ltr')).toBe('previousPage')
    expect(readerTapAction(0.38, 'ltr')).toBe('menu')
    expect(readerTapAction(0.62, 'ltr')).toBe('nextPage')
    expect(readerTapAction(0.88, 'ltr')).toBe('nextChapter')
  })

  it('比例不是有效数字时回到中间菜单', () => {
    expect(readerTapAction(Number.NaN, 'ltr')).toBe('menu')
    expect(readerTapAction(Number.POSITIVE_INFINITY, 'ltr')).toBe('menu')
  })
})
