// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getPageRatio, loadPageRatios, pageRatioKey, rememberPageRatio, savePageRatios } from './readerPageRatios.ts'

const STORAGE_KEY = 'jmcomic.reader.page-ratios.v1'

describe('readerPageRatios Webtoon 宽高比缓存', () => {
  beforeEach(() => {
    window.localStorage.clear()
    vi.restoreAllMocks()
  })

  it('按漫画、章节、页码生成隔离缓存键', () => {
    expect(pageRatioKey(1, 2, 3)).toBe('1:2:3')
    expect(pageRatioKey(1, 2, 4)).not.toBe(pageRatioKey(1, 2, 3))
  })

  it('读取时过滤损坏数据和异常比例', () => {
    expect(loadPageRatios()).toEqual({})

    window.localStorage.setItem(STORAGE_KEY, 'not-json')
    expect(loadPageRatios()).toEqual({})

    window.localStorage.setItem(STORAGE_KEY, '[]')
    expect(loadPageRatios()).toEqual({})

    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ a: 1.5, b: 0, c: 'x', d: -1, e: null }))
    expect(loadPageRatios()).toEqual({ a: 1.5 })
  })

  it('忽略非法尺寸，记录有效比例并裁剪超出上限的旧条目', () => {
    const ratios: Record<string, number> = {}
    expect(rememberPageRatio(ratios, 'a', 0, 100)).toBe(false)
    expect(rememberPageRatio(ratios, 'a', 100, 0)).toBe(false)
    expect(rememberPageRatio(ratios, 'a', Number.NaN, 100)).toBe(false)
    expect(rememberPageRatio(ratios, 'a', 100, 5000)).toBe(false)

    expect(rememberPageRatio(ratios, 'a', 1000, 1500)).toBe(true)
    expect(ratios.a).toBe(1.5)
    // 比例基本不变时不重复触发持久化。
    expect(rememberPageRatio(ratios, 'a', 1000, 1500.1)).toBe(false)
    expect(rememberPageRatio(ratios, 'a', 1000, 2000)).toBe(true)
    expect(ratios.a).toBe(2)

    const large: Record<string, number> = {}
    for (let index = 0; index < 1205; index += 1) {
      expect(rememberPageRatio(large, `page-${index}`, 100, 150)).toBe(true)
    }
    expect(Object.keys(large)).toHaveLength(1200)
    expect(large['page-0']).toBeUndefined()
    expect(large['page-1204']).toBe(1.5)
  })

  it('读取有效比例并忽略缓存中的非法值', () => {
    const ratios: Record<string, number> = { valid: 1.75, bad: 0, missing: Number.NaN }
    expect(getPageRatio(ratios, 'valid')).toBe(1.75)
    expect(getPageRatio({ bad: 0 }, 'bad')).toBeUndefined()
    expect(getPageRatio(ratios, 'none')).toBeUndefined()
  })

  it('持久化成功写入，存储不可用时不抛出异常', () => {
    savePageRatios({ a: 1.5 })
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '{}')).toEqual({ a: 1.5 })

    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('quota exceeded')
    })
    expect(() => savePageRatios({ b: 2 })).not.toThrow()
  })
})
