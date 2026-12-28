// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import ChapterDownloadPanel from './ChapterDownloadPanel.vue'
import { useStore } from '../../../store.ts'
import type { Comic } from '../../../bindings.ts'

const mocks = vi.hoisted(() => ({
  createDownloadTasks: vi.fn(),
  deleteDownloadedChapter: vi.fn(),
}))

vi.mock('../../../bindings.ts', () => ({
  commands: {
    createDownloadTasks: mocks.createDownloadTasks,
    deleteDownloadedChapter: mocks.deleteDownloadedChapter,
  },
}))

/** 构造一本含未下载章节与本地已下载章节的漫画。 */
function makeComic(): Comic {
  return {
    id: 401,
    name: '在线阅读测试漫画',
    author: ['作者'],
    tags: [],
    chapterInfos: [
      {
        chapterId: 101,
        chapterTitle: '第1话',
        order: 1,
        isPdfExported: false,
        isCbzExported: false,
      },
      {
        chapterId: 102,
        chapterTitle: '第2话',
        order: 2,
        chapterDownloadDir: '/data/downloads/c2',
        isPdfExported: false,
        isCbzExported: false,
      },
    ],
  } as unknown as Comic
}

/** 挂载章节下载面板并注入状态。 */
function mountPanel() {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  store.pickedComic = makeComic()
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, {
          default: () =>
            h(ChapterDownloadPanel, {
              reload: vi.fn(),
              chapterPaneMode: 'download',
              'onUpdate:chapterPaneMode': vi.fn(),
            }),
        })
      },
    },
    {
      plugins: [pinia],
      global: { stubs: { SelectionArea: true } },
      attachTo: document.body,
    },
  )
  return { wrapper, store }
}

describe('ChapterDownloadPanel 在线阅读入口', () => {
  beforeEach(() => {
    mocks.createDownloadTasks.mockReset()
    mocks.deleteDownloadedChapter.mockReset()
  })

  it('未下载章节显示“在线读”并在点击后直接打开阅读会话', async () => {
    const { wrapper, store } = mountPanel()
    const onlineButton = wrapper.find('button[aria-label="在线阅读 第1话"]')
    expect(onlineButton.exists()).toBe(true)
    expect(onlineButton.text()).toContain('在线读')
    // 本地已下载章节仍保留本地阅读入口。
    expect(wrapper.find('button[aria-label="阅读 第2话"]').exists()).toBe(true)

    await onlineButton.trigger('click')

    expect(store.readerSession?.chapterId).toBe(101)
    expect(store.readerSession?.comic.id).toBe(401)
    expect(mocks.createDownloadTasks).not.toHaveBeenCalled()
    wrapper.unmount()
  })
})
