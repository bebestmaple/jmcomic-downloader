// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import ChapterPane from './ChapterPane.vue'
import { useStore } from '../../store.ts'
import type { Comic, ReadingProgress } from '../../bindings.ts'

const mocks = vi.hoisted(() => ({
  getComicProgress: vi.fn(),
}))

vi.mock('../../bindings.ts', () => ({
  commands: {
    getComicProgress: mocks.getComicProgress,
  },
}))

/** 构造指定本地状态的测试漫画。 */
function makeComic(localChapterId?: number): Comic {
  return {
    id: 501,
    name: '开始阅读测试漫画',
    author: ['作者'],
    tags: [],
    chapterInfos: [
      {
        chapterId: 301,
        chapterTitle: '第1话',
        order: 1,
        isPdfExported: false,
        isCbzExported: false,
      },
      {
        chapterId: 302,
        chapterTitle: '第2话',
        order: 2,
        isPdfExported: false,
        isCbzExported: false,
        chapterDownloadDir: localChapterId === 302 ? '/data/downloads/c2' : null,
      },
    ],
  } as unknown as Comic
}

function makeProgress(chapterId: number, page: number, completed: boolean, updatedAt = 100): ReadingProgress {
  return {
    comicId: 501,
    chapterId,
    page,
    pageCount: 10,
    completed,
    updatedAt,
  } as ReadingProgress
}

/** 挂载章节面板并注入一本测试漫画。 */
function mountPane(comic: Comic) {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  store.pickedComic = comic
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, { default: () => h(ChapterPane) })
      },
    },
    {
      plugins: [pinia],
      global: {
        stubs: {
          ChapterDownloadPanel: { template: '<div class="chapter-download-stub" />' },
          ChapterExportPanel: { template: '<div class="chapter-export-stub" />' },
        },
      },
      attachTo: document.body,
    },
  )
  return { wrapper, store }
}

describe('ChapterPane 开始阅读入口', () => {
  beforeEach(() => {
    mocks.getComicProgress.mockReset()
    mocks.getComicProgress.mockResolvedValue([])
  })

  it('本地没有可读章节时直接从第一话在线阅读', async () => {
    const { wrapper, store } = mountPane(makeComic())
    expect(wrapper.text()).toContain('共 2 章 · 本地 0 章')
    const startButton = wrapper.findAll('button').find((button) => button.text().includes('开始阅读'))
    expect(startButton?.exists()).toBe(true)

    await startButton?.trigger('click')

    expect(store.readerSession?.chapterId).toBe(301)
    expect(store.readerSession?.comic.id).toBe(501)
    wrapper.unmount()
  })

  it('存在本地章节时优先打开本地已下载章节', async () => {
    const { wrapper, store } = mountPane(makeComic(302))
    mocks.getComicProgress.mockResolvedValue([makeProgress(302, 10, true)])
    await flushPromises()
    const startButton = wrapper.findAll('button').find((button) => button.text().includes('开始阅读'))

    await startButton?.trigger('click')

    expect(store.readerSession?.chapterId).toBe(302)
    expect(store.readerSession?.page).toBe(0)
    wrapper.unmount()
  })

  it('挂载前已有漫画详情时立即加载进度并按最近未读完章节续读', async () => {
    mocks.getComicProgress.mockResolvedValue([
      makeProgress(301, 4, false, 200),
      makeProgress(302, 6, false, 300),
    ])
    const { wrapper, store } = mountPane(makeComic(302))
    await vi.waitFor(() => {
      expect(mocks.getComicProgress).toHaveBeenCalledWith(501)
      expect(wrapper.text()).toContain('继续阅读')
    })
    const resumeButton = wrapper.findAll('button').find((button) => button.text().includes('继续阅读'))

    await resumeButton?.trigger('click')

    expect(store.readerSession?.chapterId).toBe(302)
    expect(store.readerSession?.page).toBe(6)
    wrapper.unmount()
  })

  it('已读完的章节不作为续读目标，切换漫画后重新加载进度', async () => {
    mocks.getComicProgress.mockResolvedValue([makeProgress(302, 10, true, 300)])
    const { wrapper, store } = mountPane(makeComic(302))
    await flushPromises()
    expect(wrapper.text()).toContain('开始阅读')

    const nextComic = { ...makeComic(302), id: 502, name: '下一本漫画' } as Comic
    mocks.getComicProgress.mockResolvedValue([makeProgress(302, 2, false, 500)])
    store.pickedComic = nextComic
    await vi.waitFor(() => {
      expect(mocks.getComicProgress).toHaveBeenLastCalledWith(502)
      expect(wrapper.text()).toContain('继续阅读')
    })
    wrapper.unmount()
  })
})
