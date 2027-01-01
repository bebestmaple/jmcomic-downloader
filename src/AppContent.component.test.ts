// @vitest-environment happy-dom
import { h, nextTick } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import AppContent from './AppContent.vue'
import { useStore } from './store.ts'
import type { Config } from './bindings.ts'
import { resetConfigSaveStateForTests } from './utils/configSave.ts'

const mocks = vi.hoisted(() => ({
  getConfig: vi.fn(),
  saveConfig: vi.fn(),
  getUserProfile: vi.fn(),
  initializeRouter: vi.fn(),
  navigateToTab: vi.fn(),
  openChapter: vi.fn(),
  syncReaderUrl: vi.fn(),
  logout: vi.fn(),
}))

vi.mock('./bindings.ts', () => ({
  commands: {
    getConfig: mocks.getConfig,
    saveConfig: mocks.saveConfig,
    getUserProfile: mocks.getUserProfile,
  },
}))

vi.mock('./router.ts', () => ({
  initializeRouter: mocks.initializeRouter,
  navigateToTab: mocks.navigateToTab,
  openChapter: mocks.openChapter,
  syncReaderUrl: mocks.syncReaderUrl,
}))

vi.mock('./auth.ts', () => ({
  logout: mocks.logout,
}))

/** 构造 AppContent 首次加载所需的最小配置。 */
function makeConfig(): Config {
  return {
    username: '',
    password: '',
    imgConcurrency: 8,
    chapterConcurrency: 2,
  } as unknown as Config
}

const stubs = {
  AppNav: true,
  MobileTabBar: true,
  MobileMoreSheet: true,
  DownloadEventsBridge: true,
  PaneLoading: true,
  LoginDialog: true,
  AboutDialog: true,
  LogDialog: true,
  SettingsDialog: true,
  RecommendPane: true,
  BookshelfPane: true,
  SearchPane: true,
  ChapterPane: true,
  ProgressesPane: true,
  FavoritePane: true,
  WeeklyPane: true,
  DownloadedPane: true,
  ReaderPane: true,
}

describe('AppContent 配置自动保存', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    resetConfigSaveStateForTests()
    vi.clearAllMocks()
    document.body.innerHTML = ''
    Object.defineProperty(window, 'requestIdleCallback', {
      configurable: true,
      value: vi.fn(),
    })
    mocks.getConfig.mockResolvedValue(makeConfig())
    mocks.saveConfig.mockResolvedValue({ status: 'ok', data: null })
    mocks.getUserProfile.mockResolvedValue({ status: 'error', error: { message: '未登录' } })
    mocks.initializeRouter.mockImplementation(async (store: ReturnType<typeof useStore>) => {
      store.routeReady = true
      return null
    })
  })

  afterEach(() => {
    vi.useRealTimers()
    document.body.innerHTML = ''
  })

  async function mountAppContent() {
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useStore()
    const wrapper = mount(
      {
        render() {
          return h(NMessageProvider, null, { default: () => h(AppContent) })
        },
      },
      {
        plugins: [pinia],
        attachTo: document.body,
        global: { stubs },
      },
    )
    await flushPromises()
    return { wrapper, store }
  }

  it('初始加载不会写回配置，真实修改后防抖保存一次', async () => {
    const { wrapper, store } = await mountAppContent()
    expect(store.config).toBeDefined()

    await vi.advanceTimersByTimeAsync(1000)
    expect(mocks.saveConfig).not.toHaveBeenCalled()

    store.config!.imgConcurrency = 12
    await nextTick()
    await vi.advanceTimersByTimeAsync(400)

    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
    expect(mocks.saveConfig.mock.calls[0]?.[0]).toMatchObject({ imgConcurrency: 12 })

    // 已保存成功的配置不会再次触发；组件卸载时清理未执行的保存定时器。
    await vi.advanceTimersByTimeAsync(1000)
    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
    store.config!.imgConcurrency = 20
    await nextTick()
    wrapper.unmount()
    await vi.advanceTimersByTimeAsync(1000)
    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
  })

  it('连续修改合并为一次保存并提交最新配置', async () => {
    const { wrapper, store } = await mountAppContent()
    store.config!.imgConcurrency = 10
    await nextTick()
    await vi.advanceTimersByTimeAsync(200)
    store.config!.imgConcurrency = 14
    await nextTick()
    await vi.advanceTimersByTimeAsync(400)

    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
    expect(mocks.saveConfig.mock.calls[0]?.[0]).toMatchObject({ imgConcurrency: 14 })
    wrapper.unmount()
  })
})
