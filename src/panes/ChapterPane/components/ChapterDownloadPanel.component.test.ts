// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import ChapterDownloadPanel from './ChapterDownloadPanel.vue'
import { useStore } from '../../../store.ts'
import type { Comic, ReadingProgress } from '../../../bindings.ts'

const mocks = vi.hoisted(() => ({
  createDownloadTask: vi.fn(),
  createDownloadTasks: vi.fn(),
  deleteDownloadedChapter: vi.fn(),
  checkComicIntegrity: vi.fn(),
}))

vi.mock('../../../bindings.ts', () => ({
  commands: {
    createDownloadTask: mocks.createDownloadTask,
    createDownloadTasks: mocks.createDownloadTasks,
    deleteDownloadedChapter: mocks.deleteDownloadedChapter,
    checkComicIntegrity: mocks.checkComicIntegrity,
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
        isDownloaded: true,
        isPdfExported: false,
        isCbzExported: false,
      },
    ],
  } as unknown as Comic
}

function makeProgress(chapterId: number, page: number, pageCount: number, completed: boolean): ReadingProgress {
  return { comicId: 401, chapterId, page, pageCount, completed, updatedAt: 100 } as ReadingProgress
}

/** 挂载章节下载面板并注入状态。 */
function mountPanel(options: { chapterProgresses?: Map<number, ReadingProgress> } = {}) {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  store.pickedComic = makeComic()
  const reload = vi.fn().mockResolvedValue(undefined)
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, {
          default: () =>
            h(ChapterDownloadPanel, {
              reload,
              chapterProgresses: options.chapterProgresses,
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
  return { wrapper, store, reload }
}

describe('ChapterDownloadPanel 在线阅读入口', () => {
  beforeEach(() => {
    mocks.createDownloadTask.mockReset()
    mocks.createDownloadTasks.mockReset()
    mocks.deleteDownloadedChapter.mockReset()
    mocks.checkComicIntegrity.mockReset()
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

  it('展示章节进度标记并支持只看未读完筛选', async () => {
    const progresses = new Map<number, ReadingProgress>([
      [101, makeProgress(101, 3, 10, false)],
      [102, makeProgress(102, 10, 10, true)],
    ])
    const { wrapper } = mountPanel({ chapterProgresses: progresses })
    expect(wrapper.text()).toContain('3/10 页')
    expect(wrapper.text()).toContain('已读')
    expect(wrapper.find('[title="读到第 3 / 10 页"]').exists()).toBe(true)
    expect(wrapper.find('[title="已读完本章"]').exists()).toBe(true)

    const onlyUnreadBox = wrapper.findAll('.n-checkbox').find((box) => box.text().includes('只看未读完'))
    expect(onlyUnreadBox).toBeDefined()
    const checkbox = onlyUnreadBox!.find('input')
    if (checkbox.exists()) {
      await checkbox.setValue(true)
    } else {
      await onlyUnreadBox!.trigger('click')
    }
    await flushPromises()
    expect(wrapper.find('button[aria-label="在线阅读 第1话"]').exists()).toBe(true)
    expect(wrapper.find('button[aria-label="阅读 第2话"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('检查完整性后展示异常明细并可直接重新下载未下载章节', async () => {
    mocks.checkComicIntegrity.mockResolvedValue({
      comicId: 401,
      checkedChapters: 2,
      issues: [{ chapterId: 101, kind: 'corruptImage', detail: '图片损坏或为空：1.jpg' }],
    })
    mocks.createDownloadTask.mockResolvedValue({ status: 'ok', data: null })
    const { wrapper, reload } = mountPanel()
    const checkButton = wrapper.findAll('button').find((button) => button.text().includes('检查完整性'))
    expect(checkButton).toBeDefined()
    await checkButton!.trigger('click')
    await vi.waitFor(() => {
      expect(wrapper.text()).toContain('发现 1 个异常章节')
    })
    expect(wrapper.text()).toContain('图片损坏或为空：1.jpg')
    expect(wrapper.text()).toContain('异常')

    const redownload = wrapper.findAll('button').find((button) => button.text().includes('重新下载'))
    expect(redownload).toBeDefined()
    await redownload!.trigger('click')
    await vi.waitFor(() => {
      expect(mocks.createDownloadTask).toHaveBeenCalledWith(expect.objectContaining({ id: 401 }), 101)
      expect(wrapper.text()).not.toContain('发现 1 个异常章节')
    })
    expect(mocks.deleteDownloadedChapter).not.toHaveBeenCalled()
    expect(reload).toHaveBeenCalled()
    // 异常已清除后摘要切换为未发现异常，但保留检查结果区。
    expect(wrapper.text()).toContain('已检查 2 章，未发现异常')
    wrapper.unmount()
  })

  it('重新下载已下载异常章节时先删除本地文件并处理失败结果', async () => {
    mocks.checkComicIntegrity.mockResolvedValue({
      comicId: 401,
      checkedChapters: 2,
      issues: [{ chapterId: 102, kind: 'missingPages', detail: '缺少页码：2' }],
    })
    mocks.deleteDownloadedChapter.mockResolvedValue({ freedBytes: 10 })
    mocks.createDownloadTask.mockResolvedValue({ status: 'error', error: { message: '任务创建失败' } })
    const { wrapper, reload } = mountPanel()
    await wrapper
      .findAll('button')
      .find((button) => button.text().includes('检查完整性'))!
      .trigger('click')
    await vi.waitFor(() => expect(wrapper.text()).toContain('缺少页码：2'))

    await wrapper
      .findAll('button')
      .find((button) => button.text().includes('重新下载'))!
      .trigger('click')
    await vi.waitFor(() => {
      expect(mocks.createDownloadTask).toHaveBeenCalledWith(expect.objectContaining({ id: 401 }), 102)
    })
    expect(mocks.deleteDownloadedChapter).toHaveBeenCalledWith(401, 102)
    expect(reload).toHaveBeenCalled()
    // 创建任务失败时异常报告仍保留，用户可以再次重试。
    expect(wrapper.text()).toContain('发现 1 个异常章节')
    wrapper.unmount()
  })
})
