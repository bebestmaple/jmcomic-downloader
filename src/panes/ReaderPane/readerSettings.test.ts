// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_SETTINGS,
  SETTINGS_KEY,
  loadSettings,
  normalizePreloadAhead,
  recommendedPreloadAhead,
  saveSettings,
} from './readerSettings.ts'

describe('readerSettings 阅读器设置本地缓存', () => {
  beforeEach(() => {
    window.localStorage.clear()
    vi.restoreAllMocks()
    // 还原可能被测试修改的设备能力字段。
    Reflect.deleteProperty(navigator, 'deviceMemory')
  })

  it('没有缓存或缓存损坏时返回默认设置', () => {
    expect(loadSettings()).toEqual(DEFAULT_SETTINGS)

    window.localStorage.setItem(SETTINGS_KEY, '{bad json')
    expect(loadSettings()).toEqual(DEFAULT_SETTINGS)
  })

  it('读取已保存设置并校正预加载页数范围', () => {
    window.localStorage.setItem(SETTINGS_KEY, JSON.stringify({ mode: 'webtoon', preloadAhead: 999, theme: 'dark' }))
    const settings = loadSettings()
    expect(settings.mode).toBe('webtoon')
    expect(settings.theme).toBe('dark')
    expect(settings.preloadAhead).toBe(20)

    expect(normalizePreloadAhead(-3, 8)).toBe(0)
    expect(normalizePreloadAhead(4.8, 8)).toBe(4)
    expect(normalizePreloadAhead('8', 8)).toBe(8)
    expect(normalizePreloadAhead(Number.NaN, 8)).toBe(8)
  })

  it('低配设备推荐更小的预加载页数', () => {
    Object.defineProperty(navigator, 'deviceMemory', { configurable: true, value: 2 })
    Object.defineProperty(navigator, 'hardwareConcurrency', { configurable: true, value: 8 })
    expect(recommendedPreloadAhead()).toBe(4)

    Object.defineProperty(navigator, 'deviceMemory', { configurable: true, value: 8 })
    Object.defineProperty(navigator, 'hardwareConcurrency', { configurable: true, value: 2 })
    expect(recommendedPreloadAhead()).toBe(4)

    Object.defineProperty(navigator, 'hardwareConcurrency', { configurable: true, value: 8 })
    expect(recommendedPreloadAhead()).toBe(8)
  })

  it('保存成功写入 localStorage，存储异常时不阻塞阅读', () => {
    const settings = { ...DEFAULT_SETTINGS, mode: 'webtoon' as const }
    saveSettings(settings)
    expect(JSON.parse(window.localStorage.getItem(SETTINGS_KEY) ?? '{}')).toMatchObject({ mode: 'webtoon' })

    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('quota exceeded')
    })
    expect(() => saveSettings({ ...DEFAULT_SETTINGS, mode: 'paged' })).not.toThrow()
  })
})
