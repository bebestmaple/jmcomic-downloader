// @vitest-environment happy-dom
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import DownloadEventsBridge from './DownloadEventsBridge.vue'
import { useStore } from '../store.ts'
import type { Comic } from '../bindings.ts'

type BridgeListener = (event: { payload: { event: string; data: Record<string, unknown> } }) => void | Promise<void>

const mocks = vi.hoisted(() => ({
  getDownloadTasks: vi.fn(),
  getSyncedComic: vi.fn(),
  getSyncedComicInSearch: vi.fn(),
  getSyncedComicInFavorite: vi.fn(),
  getSyncedComicInWeekly: vi.fn(),
  downloadListen: vi.fn(),
  onlineChapterFinalizedListen: vi.fn(),
}))

vi.mock('../bindings.ts', () => ({
  commands: {
    getDownloadTasks: mocks.getDownloadTasks,
    getSyncedComic: mocks.getSyncedComic,
    getSyncedComicInSearch: mocks.getSyncedComicInSearch,
    getSyncedComicInFavorite: mocks.getSyncedComicInFavorite,
    getSyncedComicInWeekly: mocks.getSyncedComicInWeekly,
  },
  events: {
    downloadEvent: { listen: mocks.downloadListen },
    onlineChapterFinalizedEvent: { listen: mocks.onlineChapterFinalizedListen },
  },
}))

let onlineFinalizedListener: BridgeListener | undefined

/** 构造一本漫画；每个对象相互独立，用于验证同步会更新所有持有同一漫画的缓存。 */
function makeComic(tag: string): Comic {
  return {
    id: 901,
    name: `在线阅读漫画-${tag}`,
    author: [],
    tags: [],
    chapterInfos: [
      {
        chapterId: 1,
        chapterTitle: '第1话',
        order: 1,
        isPdfExported: false,
        isCbzExported: false,
      },
    ],
  } as unknown as Comic
}

/** 创建可手动控制完成顺序的 Promise，用于验证连续事件的同步顺序。 */
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((next) => {
    resolve = next
  })
  return { promise, resolve }
}

/** 挂载全局事件桥并等待 SSE 监听注册完成。 */
async function mountBridge() {
  const pinia = createPinia()
  setActivePinia(pinia)
  const wrapper = mount(DownloadEventsBridge, { plugins: [pinia] })
  await flushPromises()
  await vi.waitFor(() => {
    expect(mocks.onlineChapterFinalizedListen).toHaveBeenCalled()
  })
  return { wrapper, store: useStore() }
}

/** 模拟服务端广播在线阅读整章转为正式下载事件。 */
function emitOnlineFinalized(comicId: number, chapterId: number) {
  void onlineFinalizedListener?.({
    payload: { event: 'Finalized', data: { comicId, chapterId } },
  })
}

describe('DownloadEventsBridge 在线阅读整章转正式同步', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    onlineFinalizedListener = undefined
    mocks.getDownloadTasks.mockResolvedValue([])
    mocks.downloadListen.mockResolvedValue(() => {})
    mocks.onlineChapterFinalizedListen.mockImplementation(async (listener: BridgeListener) => {
      onlineFinalizedListener = listener
      return () => {}
    })
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('同步当前详情、阅读会话、漫画缓存和各列表状态，并通知库存与书架刷新', async () => {
    const { wrapper, store } = await mountBridge()
    const picked = makeComic('picked')
    const cached = makeComic('cached')
    const session = makeComic('session')
    const searchComic = { id: 901, isDownloaded: false } as never
    const favoriteComic = { id: 901, isDownloaded: false } as never
    const weeklyComic = { id: 901, isDownloaded: false } as never
    store.pickedComic = picked
    store.cacheComic(cached)
    store.readerSession = { comic: session, chapterId: 1, page: 1, returnTab: 'search' }
    store.searchResult = { content: [searchComic] } as never
    store.getFavoriteResult = { list: [favoriteComic] } as never
    store.getWeeklyResult = { list: [weeklyComic] } as never

    const synced = makeComic('synced')
    synced.chapterInfos[0]!.isDownloaded = true
    synced.chapterInfos[0]!.chapterDownloadDir = '/data/downloads/在线阅读漫画/第1话'
    mocks.getSyncedComic.mockResolvedValue({ status: 'ok', data: synced })
    mocks.getSyncedComicInSearch.mockResolvedValue({
      status: 'ok',
      data: { id: 901, isDownloaded: true, comicDownloadDir: '/data/downloads/在线阅读漫画' },
    })
    mocks.getSyncedComicInFavorite.mockResolvedValue({
      status: 'ok',
      data: { id: 901, isDownloaded: true, comicDownloadDir: '/data/downloads/在线阅读漫画' },
    })
    mocks.getSyncedComicInWeekly.mockResolvedValue({
      status: 'ok',
      data: { id: 901, isDownloaded: true, comicDownloadDir: '/data/downloads/在线阅读漫画' },
    })
    const libraryChanged = vi.fn()
    window.addEventListener('jm:library-changed', libraryChanged)

    emitOnlineFinalized(901, 1)

    await vi.waitFor(() => {
      expect(picked.chapterInfos[0]?.isDownloaded).toBe(true)
      expect(cached.chapterInfos[0]?.isDownloaded).toBe(true)
      expect(session.chapterInfos[0]?.isDownloaded).toBe(true)
      expect(searchComic).toMatchObject({ isDownloaded: true })
      expect(favoriteComic).toMatchObject({ isDownloaded: true })
      expect(weeklyComic).toMatchObject({ isDownloaded: true })
    })
    expect(mocks.getSyncedComic).toHaveBeenCalledWith(picked)
    expect(store.readerSession?.comic.chapterInfos[0]?.chapterDownloadDir).toBe(
      '/data/downloads/在线阅读漫画/第1话',
    )
    expect(libraryChanged).toHaveBeenCalledTimes(1)
    expect(libraryChanged.mock.calls[0]![0].detail).toEqual({ comicId: 901 })
    window.removeEventListener('jm:library-changed', libraryChanged)
    wrapper.unmount()
  })

  it('同一本漫画连续落盘时，前一次同步未完成也会在完成后补拉最新状态', async () => {
    const { wrapper, store } = await mountBridge()
    const picked = makeComic('picked')
    store.pickedComic = picked
    const first = deferred<{ status: 'ok'; data: Comic }>()
    const second = deferred<{ status: 'ok'; data: Comic }>()
    mocks.getSyncedComic.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)

    emitOnlineFinalized(901, 1)
    await vi.waitFor(() => expect(mocks.getSyncedComic).toHaveBeenCalledTimes(1))
    emitOnlineFinalized(901, 2)
    expect(mocks.getSyncedComic).toHaveBeenCalledTimes(1)

    const firstSynced = makeComic('first')
    firstSynced.chapterInfos[0]!.chapterDownloadDir = '/data/downloads/在线阅读漫画/第1话'
    first.resolve({ status: 'ok', data: firstSynced })
    await vi.waitFor(() => expect(mocks.getSyncedComic).toHaveBeenCalledTimes(2))

    const latest = makeComic('latest')
    latest.chapterInfos.push({
      chapterId: 2,
      chapterTitle: '第2话',
      order: 2,
      isPdfExported: false,
      isCbzExported: false,
      isDownloaded: true,
      chapterDownloadDir: '/data/downloads/在线阅读漫画/第2话',
    })
    second.resolve({ status: 'ok', data: latest })
    await vi.waitFor(() => {
      expect(picked.chapterInfos).toHaveLength(2)
      expect(picked.chapterInfos[1]?.chapterId).toBe(2)
    })
    expect(picked.chapterInfos[1]?.chapterDownloadDir).toBe('/data/downloads/在线阅读漫画/第2话')
    wrapper.unmount()
  })
})
