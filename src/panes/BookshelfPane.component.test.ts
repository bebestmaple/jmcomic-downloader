// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import BookshelfPane from './BookshelfPane.vue'
import { useStore } from '../store.ts'
import type { Comic, ContinueReadingItem } from '../bindings.ts'

const mocks = vi.hoisted(() => ({
  getContinueReading: vi.fn(),
  getComic: vi.fn(),
  getLibraryComic: vi.fn(),
}))

vi.mock('../bindings.ts', () => ({
  commands: {
    getContinueReading: mocks.getContinueReading,
    getComic: mocks.getComic,
    getLibraryComic: mocks.getLibraryComic,
  },
}))

/** 构造一条未下载章节的在线续读记录。 */
function onlineItem(): ContinueReadingItem {
  return {
    comicId: 701,
    comicName: '在线书架漫画',
    coverUrl: 'https://cdn.example/cover.jpg',
    chapterId: 303,
    chapterTitle: '第3话',
    page: 2,
    pageCount: 8,
    updatedAt: 1_700_000_000,
    online: true,
  }
}

/** 挂载书架面板并等待首屏加载完成。 */
async function mountShelf() {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  mocks.getContinueReading.mockResolvedValue({ items: [onlineItem()], hasMore: false })
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, { default: () => h(BookshelfPane) })
      },
    },
    { plugins: [pinia], attachTo: document.body },
  )
  await vi.waitFor(() => {
    expect(wrapper.find('button[title="继续阅读 在线书架漫画：第3话"]').exists()).toBe(true)
  })
  return { wrapper, store }
}

describe('BookshelfPane 在线续读', () => {
  beforeEach(() => {
    mocks.getContinueReading.mockReset()
    mocks.getComic.mockReset()
    mocks.getLibraryComic.mockReset()
  })

  it('点击在线续读条目时先获取漫画详情再打开阅读会话', async () => {
    const { wrapper, store } = await mountShelf()
    const comic = {
      id: 701,
      name: '在线书架漫画',
      author: ['作者'],
      tags: [],
      chapterInfos: [
        { chapterId: 303, chapterTitle: '第3话', order: 3, isPdfExported: false, isCbzExported: false },
      ],
    } as unknown as Comic
    mocks.getComic.mockResolvedValue({ status: 'ok', data: comic })

    await wrapper.find('button[title="继续阅读 在线书架漫画：第3话"]').trigger('click')
    await vi.waitFor(() => {
      expect(store.readerSession?.comic.id).toBe(701)
    })

    expect(mocks.getComic).toHaveBeenCalledWith(701)
    expect(mocks.getLibraryComic).not.toHaveBeenCalled()
    expect(store.readerSession?.chapterId).toBe(303)
    expect(store.readerSession?.page).toBe(2)
    wrapper.unmount()
  })

  it('已有漫画详情缓存且章节仍在时不再请求上游', async () => {
    const { wrapper, store } = await mountShelf()
    const comic = {
      id: 701,
      name: '在线书架漫画',
      author: ['作者'],
      tags: [],
      chapterInfos: [
        { chapterId: 303, chapterTitle: '第3话', order: 3, isPdfExported: false, isCbzExported: false },
      ],
    } as unknown as Comic
    store.cacheComic(comic)

    await wrapper.find('button[title="继续阅读 在线书架漫画：第3话"]').trigger('click')
    await vi.waitFor(() => {
      expect(store.readerSession?.comic.id).toBe(701)
    })

    expect(mocks.getComic).not.toHaveBeenCalled()
    expect(store.readerSession?.chapterId).toBe(303)
    wrapper.unmount()
  })
})
