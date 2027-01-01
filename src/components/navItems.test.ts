import { describe, expect, it } from 'vitest'
import {
  MOBILE_PRIMARY_ITEMS,
  MOBILE_PRIMARY_TABS,
  MOBILE_SECONDARY_ITEMS,
  NAV_ITEMS,
  findNavItem,
} from './navItems.ts'

describe('导航项定义', () => {
  it('每个页面的标签唯一且都有短标题', () => {
    const names = NAV_ITEMS.map((item) => item.name)
    expect(new Set(names).size).toBe(names.length)
    for (const item of NAV_ITEMS) {
      expect(item.shortLabel.length).toBeGreaterThan(0)
      expect(item.label.length).toBeGreaterThanOrEqual(item.shortLabel.length)
    }
  })

  it('手机主标签全部能在导航项里找到，且顺序保持稳定', () => {
    expect(MOBILE_PRIMARY_ITEMS.map((item) => item.name)).toEqual(MOBILE_PRIMARY_TABS)
  })

  it('主标签与“更多”面板互不重叠，并覆盖全部页面', () => {
    const primary = new Set(MOBILE_PRIMARY_ITEMS.map((item) => item.name))
    for (const item of MOBILE_SECONDARY_ITEMS) {
      expect(primary.has(item.name)).toBe(false)
    }
    const merged = [...MOBILE_PRIMARY_ITEMS, ...MOBILE_SECONDARY_ITEMS].map((item) => item.name)
    expect(new Set(merged)).toEqual(new Set(NAV_ITEMS.map((item) => item.name)))
  })

  it('章节页不在导航中，查询返回 undefined', () => {
    expect(findNavItem('chapter')).toBeUndefined()
    expect(findNavItem('bookshelf')?.label).toBe('书架')
  })
})
