// @vitest-environment happy-dom
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import DownloadEventsBridge from './DownloadEventsBridge.vue'
import { useStore } from '../store.ts'
import type { Comic } from '../bindings.ts'
import type { ProgressData } from '../types.ts'

type BridgeListener = (event: { payload: { event: string; data: Record<string, unknown> } }) => void | Promise<void>
type ExportBridgeListener = (event: { payload: unknown }) => void | Promise<void>

const mocks = vi.hoisted(() => ({
  getDownloadTasks: vi.fn(),
  getSyncedComic: vi.fn(),
  getSyncedComicInSearch: vi.fn(),
  getSyncedComicInFavorite: vi.fn(),
  getSyncedComicInWeekly: vi.fn(),
  downloadListen: vi.fn(),
  onlineChapterFinalizedListen: vi.fn(),
  exportCbzListen: vi.fn(),
  exportPdfListen: vi.fn(),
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
    exportCbzEvent: { listen: mocks.exportCbzListen },
    exportPdfEvent: { listen: mocks.exportPdfListen },
  },
}))

let onlineFinalizedListener: BridgeListener | undefined
let downloadListener: BridgeListener | undefined
let exportCbzListener: ExportBridgeListener | undefined
let exportPdfListener: ExportBridgeListener | undefined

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
    expect(mocks.exportCbzListen).toHaveBeenCalled()
    expect(mocks.exportPdfListen).toHaveBeenCalled()
  })
  return { wrapper, store: useStore() }
}

/** 模拟服务端广播在线阅读整章转为正式下载事件。 */
function emitOnlineFinalized(comicId: number, chapterId: number) {
  void onlineFinalizedListener?.({
    payload: { event: 'Finalized', data: { comicId, chapterId } },
  })
}

/** 模拟服务端广播 CBZ 导出事件。 */
function emitExportCbz(payload: unknown) {
  void exportCbzListener?.({ payload })
}

/** 模拟服务端广播 PDF 导出事件。 */
function emitExportPdf(payload: unknown) {
  void exportPdfListener?.({ payload })
}

describe('DownloadEventsBridge 全局事件同步', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    onlineFinalizedListener = undefined
    downloadListener = undefined
    exportCbzListener = undefined
    exportPdfListener = undefined
    mocks.getDownloadTasks.mockResolvedValue([])
    mocks.downloadListen.mockImplementation(async (listener: BridgeListener) => {
      downloadListener = listener
      return () => {}
    })
    mocks.onlineChapterFinalizedListen.mockImplementation(async (listener: BridgeListener) => {
      onlineFinalizedListener = listener
      return () => {}
    })
    mocks.exportCbzListen.mockImplementation(async (listener: ExportBridgeListener) => {
      exportCbzListener = listener
      return () => {}
    })
    mocks.exportPdfListen.mockImplementation(async (listener: ExportBridgeListener) => {
      exportPdfListener = listener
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
    expect(store.readerSession?.comic.chapterInfos[0]?.chapterDownloadDir).toBe('/data/downloads/在线阅读漫画/第1话')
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

  it('下载失败事件写入错误原因，重试进入排队后清空', async () => {
    const { wrapper, store } = await mountBridge()
    const progressData = {
      state: 'Downloading',
      comicId: 901,
      comicName: '失败漫画',
      chapterInfo: {
        chapterId: 7,
        chapterTitle: '第7话',
        order: 7,
        isPdfExported: false,
        isCbzExported: false,
      },
      downloadedImgCount: 1,
      totalImgCount: 3,
      percentage: 33.3,
      indicator: '下载中 1/3',
      errorReason: null,
    } as ProgressData
    store.progresses.set(7, progressData)
    downloadListener?.({
      payload: {
        event: 'TaskUpdate',
        data: {
          chapterId: 7,
          state: 'Failed',
          downloadedImgCount: 1,
          totalImgCount: 3,
          errorReason: '下载不完整：总共有 3 张图片，但只下载了 1 张',
        },
      },
    })
    await vi.waitFor(() => expect(progressData.errorReason).toContain('下载不完整'))
    expect(progressData.state).toBe('Failed')

    downloadListener?.({
      payload: {
        event: 'TaskUpdate',
        data: {
          chapterId: 7,
          state: 'Pending',
          downloadedImgCount: 0,
          totalImgCount: 0,
          errorReason: null,
        },
      },
    })
    await vi.waitFor(() => expect(progressData.state).toBe('Pending'))
    expect(progressData.errorReason).toBeNull()
    wrapper.unmount()
  })

  it('CBZ 导出进度保存在全局 store，导出完成后自动同步漫画并通知库存刷新', async () => {
    const { wrapper, store } = await mountBridge()
    const picked = makeComic('picked')
    store.pickedComic = picked
    const synced = makeComic('synced')
    synced.chapterInfos[0]!.isCbzExported = true
    mocks.getSyncedComic.mockResolvedValue({ status: 'ok', data: synced })
    const libraryChanged = vi.fn()
    window.addEventListener('jm:library-changed', libraryChanged)

    emitExportCbz({ event: 'Start', data: { uuid: 'cbz-1', comicTitle: '导出漫画', total: 4 } })
    expect(store.exportProgresses.get('cbz-1')).toMatchObject({
      exportType: 'cbz',
      state: 'Processing',
      current: 0,
      total: 4,
      percentage: 0,
      indicator: 'CBZ创建中',
    })
    emitExportCbz({ event: 'Progress', data: { uuid: 'cbz-1', current: 2 } })
    expect(store.exportProgresses.get('cbz-1')).toMatchObject({
      percentage: 50,
      indicator: 'CBZ创建中 2/4',
    })

    emitExportCbz({
      event: 'End',
      data: { uuid: 'cbz-1', comicId: 901, chapterExportDir: '/data/exports/导出漫画/第1话.cbz' },
    })

    await vi.waitFor(() => {
      expect(picked.chapterInfos[0]?.isCbzExported).toBe(true)
      expect(mocks.getSyncedComic).toHaveBeenCalledWith(picked)
      expect(libraryChanged).toHaveBeenCalledWith(expect.objectContaining({ detail: { comicId: 901 } }))
    })
    expect(store.exportProgresses.get('cbz-1')).toMatchObject({
      state: 'End',
      current: 4,
      percentage: 100,
      chapterExportDir: '/data/exports/导出漫画/第1话.cbz',
      comicId: 901,
      indicator: 'CBZ创建完成',
    })
    window.removeEventListener('jm:library-changed', libraryChanged)
    wrapper.unmount()
  })

  it('PDF 导出覆盖创建、合并与失败状态，并在章节创建和合并完成时同步状态', async () => {
    const { wrapper, store } = await mountBridge()
    const picked = makeComic('picked')
    store.pickedComic = picked
    mocks.getSyncedComic.mockResolvedValue({ status: 'ok', data: picked })
    const libraryChanged = vi.fn()
    window.addEventListener('jm:library-changed', libraryChanged)

    emitExportPdf({ event: 'CreateStart', data: { uuid: 'pdf-1', comicTitle: '合并漫画', total: 2 } })
    emitExportPdf({ event: 'CreateProgress', data: { uuid: 'pdf-1', current: 1 } })
    expect(store.exportProgresses.get('pdf-1')).toMatchObject({
      exportType: 'pdf',
      state: 'Processing',
      percentage: 50,
      indicator: 'PDF创建中 1/2',
    })
    emitExportPdf({
      event: 'CreateEnd',
      data: { uuid: 'pdf-1', comicId: 901, chapterExportDir: '/data/exports/合并漫画/第1话.pdf' },
    })
    await vi.waitFor(() => expect(libraryChanged).toHaveBeenCalledTimes(1))
    expect(store.exportProgresses.get('pdf-1')?.indicator).toBe('PDF创建完成')

    emitExportPdf({ event: 'MergeStart', data: { uuid: 'pdf-1', comicTitle: '合并漫画', total: 1 } })
    emitExportPdf({ event: 'MergeProgress', data: { uuid: 'pdf-1', current: 1 } })
    emitExportPdf({
      event: 'MergeEnd',
      data: { uuid: 'pdf-1', comicId: 901, chapterExportDir: '/data/exports/合并漫画/合并漫画.pdf' },
    })
    await vi.waitFor(() => expect(libraryChanged).toHaveBeenCalledTimes(2))
    expect(store.exportProgresses.get('pdf-1')).toMatchObject({
      state: 'End',
      percentage: 100,
      chapterExportDir: '/data/exports/合并漫画/合并漫画.pdf',
      indicator: 'PDF合并完成',
    })

    emitExportPdf({ event: 'CreateStart', data: { uuid: 'pdf-2', comicTitle: '失败漫画', total: 2 } })
    emitExportPdf({ event: 'CreateError', data: { uuid: 'pdf-2' } })
    expect(store.exportProgresses.get('pdf-2')).toMatchObject({
      state: 'Error',
      indicator: '创建PDF失败',
    })
    emitExportPdf({ event: 'MergeStart', data: { uuid: 'pdf-2', comicTitle: '失败漫画', total: 1 } })
    emitExportPdf({ event: 'MergeError', data: { uuid: 'pdf-2' } })
    expect(store.exportProgresses.get('pdf-2')?.indicator).toBe('PDF合并失败')
    window.removeEventListener('jm:library-changed', libraryChanged)
    wrapper.unmount()
  })

  it('同一本漫画连续下载完成与导出完成事件合并为排队同步', async () => {
    const { wrapper, store } = await mountBridge()
    const picked = makeComic('merge')
    store.pickedComic = picked
    const first = deferred<{ status: 'ok'; data: Comic }>()
    const second = deferred<{ status: 'ok'; data: Comic }>()
    mocks.getSyncedComic.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)
    const libraryChanged = vi.fn()
    window.addEventListener('jm:library-changed', libraryChanged)
    for (const chapterId of [11, 12]) {
      store.progresses.set(chapterId, {
        state: 'Downloading',
        comicId: 901,
        comicName: '合并漫画',
        chapterInfo: {
          chapterId,
          chapterTitle: `第${chapterId}话`,
          order: chapterId,
          isPdfExported: false,
          isCbzExported: false,
        },
        downloadedImgCount: 1,
        totalImgCount: 3,
        percentage: 33.3,
        indicator: '下载中 1/3',
        errorReason: null,
      } as ProgressData)
    }

    downloadListener?.({
      payload: {
        event: 'TaskUpdate',
        data: {
          chapterId: 11,
          state: 'Completed',
          downloadedImgCount: 3,
          totalImgCount: 3,
          errorReason: null,
        },
      },
    })
    await vi.waitFor(() => expect(mocks.getSyncedComic).toHaveBeenCalledTimes(1))
    downloadListener?.({
      payload: {
        event: 'TaskUpdate',
        data: {
          chapterId: 12,
          state: 'Completed',
          downloadedImgCount: 3,
          totalImgCount: 3,
          errorReason: null,
        },
      },
    })
    emitExportCbz({
      event: 'End',
      data: { uuid: 'cbz-merge', comicId: 901, chapterExportDir: '/data/exports/合并漫画/第1话.cbz' },
    })
    // 前一次同步未完成时，后续下载完成和导出完成事件合并等待，不重复发四组同步请求。
    expect(mocks.getSyncedComic).toHaveBeenCalledTimes(1)

    first.resolve({ status: 'ok', data: makeComic('first') })
    await vi.waitFor(() => expect(mocks.getSyncedComic).toHaveBeenCalledTimes(2))
    second.resolve({ status: 'ok', data: makeComic('second') })
    await vi.waitFor(() => expect(libraryChanged).toHaveBeenCalledTimes(2))
    expect(store.progresses.get(11)?.chapterInfo.isDownloaded).toBe(true)
    expect(store.progresses.get(12)?.chapterInfo.isDownloaded).toBe(true)
    window.removeEventListener('jm:library-changed', libraryChanged)
    wrapper.unmount()
  })
})
