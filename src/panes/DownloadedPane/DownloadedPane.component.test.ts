// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import DownloadedPane from './DownloadedPane.vue'
import { useStore } from '../../store.ts'
import type { Comic } from '../../bindings.ts'

const mocks = vi.hoisted(() => ({
  getDownloadedComicsSnapshot: vi.fn(),
  getContinueReading: vi.fn(),
  getDownloadedUpdates: vi.fn(),
  listenCheckDownloadedUpdates: vi.fn(),
}))

vi.mock('../../bindings.ts', () => ({
  getDownloadedComicsSnapshot: mocks.getDownloadedComicsSnapshot,
  commands: {
    getContinueReading: mocks.getContinueReading,
    getDownloadedUpdates: mocks.getDownloadedUpdates,
  },
  events: {
    checkDownloadedUpdatesEvent: { listen: mocks.listenCheckDownloadedUpdates },
  },
}))

/** 构造库存列表里的一本测试漫画。 */
function makeComic(id: number, downloaded: boolean): Comic {
  return {
    id,
    name: `库存漫画${id}`,
    author: [],
    tags: [],
    chapterInfos: [
      {
        chapterId: id * 10,
        chapterTitle: '第1话',
        order: 1,
        isPdfExported: false,
        isCbzExported: false,
        isDownloaded: downloaded,
        chapterDownloadDir: downloaded ? `/data/downloads/库存漫画${id}/第1话` : null,
      },
    ],
  } as unknown as Comic
}

describe('DownloadedPane 在线阅读落盘自动刷新', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mocks.getContinueReading.mockResolvedValue({ items: [], hasMore: false })
    mocks.getDownloadedUpdates.mockResolvedValue([])
    mocks.listenCheckDownloadedUpdates.mockResolvedValue(() => {})
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('收到整章转正式事件后静默重拉库存与继续阅读', async () => {
    mocks.getDownloadedComicsSnapshot
      .mockResolvedValueOnce({ comics: [makeComic(1, false)], stale: false })
      .mockResolvedValueOnce({ comics: [makeComic(1, true), makeComic(2, true)], stale: false })
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useStore()
    store.currentTabName = 'downloaded'
    const wrapper = mount(
      {
        render() {
          return h(NMessageProvider, null, { default: () => h(DownloadedPane) })
        },
      },
      { plugins: [pinia], attachTo: document.body },
    )
    await vi.waitFor(() => expect(store.downloadedComics).toHaveLength(1))
    await vi.waitFor(() => expect(mocks.getContinueReading).toHaveBeenCalledTimes(1))

    window.dispatchEvent(new CustomEvent('jm:library-changed', { detail: { comicId: 1 } }))

    await vi.waitFor(() => {
      expect(store.downloadedComics).toHaveLength(2)
      expect(mocks.getContinueReading).toHaveBeenCalledTimes(2)
    })
    expect(store.downloadedComics[0]?.chapterInfos[0]?.isDownloaded).toBe(true)
    expect(mocks.getDownloadedComicsSnapshot).toHaveBeenCalledTimes(2)
    wrapper.unmount()
  })
})
