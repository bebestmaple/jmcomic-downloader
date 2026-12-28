// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import DownloadedComicCard from './components/DownloadedComicCard.vue'
import { commands } from '../../bindings.ts'
import { useStore } from '../../store.ts'
import type { Comic } from '../../bindings.ts'

vi.mock('../../bindings.ts', () => ({
  commands: {
    exportCbz: vi.fn(),
    exportPdf: vi.fn(),
  },
}))

/** 构造一本带两个可阅读章节的库存漫画。 */
function makeComic(): Comic {
  return {
    id: 88,
    name: '库存测试漫画',
    author: ['作者甲', '作者乙'],
    tags: ['标签一', '标签二', '标签三', '标签四'],
    chapterInfos: [
      { chapterId: 202, chapterTitle: '第2话', order: 2, chapterDownloadDir: '/data/downloads/c2' },
      { chapterId: 201, chapterTitle: '第1话', order: 1, chapterDownloadDir: '/data/downloads/c1' },
      { chapterId: 203, chapterTitle: '第3话', order: 3 },
    ],
  } as unknown as Comic
}

/** 挂载库存卡片并注入 Pinia 与消息容器。 */
function mountCard(overrides: Record<string, unknown> = {}) {
  const pinia = createPinia()
  setActivePinia(pinia)
  const handlers = {
    checkboxChecked: vi.fn(() => false),
    handleCheckboxClick: vi.fn(),
    handleContextMenu: vi.fn(),
    handleDeleteComic: vi.fn(),
  }
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, {
          default: () =>
            h(DownloadedComicCard, {
              comic: makeComic(),
              ...handlers,
              ...overrides,
            }),
        })
      },
    },
    { plugins: [pinia], attachTo: document.body },
  )
  return { wrapper, handlers, store: useStore() }
}

/** 按按钮 title 查找卡片操作按钮。 */
function buttonByTitle(wrapper: ReturnType<typeof mount>, title: string) {
  const button = wrapper.find(`button[title="${title}"]`)
  expect(button.exists(), `找不到按钮 ${title}`).toBe(true)
  return button
}

describe('DownloadedComicCard 组件交互', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })
  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('展示元信息与继续阅读入口，阅读时进入上次章节页码', async () => {
    const { wrapper, store } = mountCard({
      continueItem: { comicId: 88, chapterId: 202, page: 5, chapterTitle: '第2话' },
    })
    expect(wrapper.text()).toContain('库存测试漫画')
    expect(wrapper.text()).toContain('作者甲 / 作者乙')
    expect(wrapper.text()).toContain('可阅读 2 / 3')
    expect(wrapper.text()).toContain('继续阅读')

    const readButton = wrapper.findAll('button').find((button) => button.text() === '继续阅读')
    await readButton!.trigger('click')
    expect(store.readerSession).toMatchObject({ chapterId: 202, page: 5 })
  })

  it('没有继续记录时回退到排序最前的可阅读章节', async () => {
    const { wrapper, store } = mountCard()
    expect(wrapper.text()).toContain('阅读')
    const readButton = wrapper.findAll('button').find((button) => button.text() === '阅读')
    await readButton!.trigger('click')
    expect(store.readerSession).toMatchObject({ chapterId: 201, page: 1 })
  })

  it('没有任何可阅读章节时阅读按钮禁用且提示不可读', async () => {
    const comic = {
      ...makeComic(),
      chapterInfos: [{ chapterId: 1, chapterTitle: '第1话', order: 1 }],
    } as unknown as Comic
    const { wrapper, store } = mountCard({ comic })
    const readButton = wrapper.findAll('button').find((button) => button.text() === '阅读')
    expect(readButton!.attributes('disabled')).toBeDefined()
    // 直接调用按钮事件不会产生阅读会话。
    await readButton!.trigger('click')
    expect(store.readerSession).toBeUndefined()
  })

  it('点击封面或标题进入章节详情，复选框不会冒泡到详情', async () => {
    const { wrapper, handlers, store } = mountCard()
    await wrapper.find('img').trigger('click')
    expect(store.pickedComic?.id).toBe(88)
    expect(store.currentTabName).toBe('chapter')
    expect(store.chapterReturnTab).toBe('downloaded')

    await wrapper.find('.n-checkbox').trigger('click')
    expect(handlers.handleCheckboxClick).toHaveBeenCalledTimes(1)

    await wrapper.find('article').trigger('contextmenu')
    expect(handlers.handleContextMenu).toHaveBeenCalledTimes(1)
  })

  it('封面加载失败时切换到 CDN 兜底地址', async () => {
    const { wrapper } = mountCard()
    const img = wrapper.find('img')
    expect(img.attributes('src')).toBe('/api/v1/library/comics/88/cover?w=320')
    await img.trigger('error')
    expect(wrapper.find('img').attributes('src')).toBe(
      'https://cdn-msp2.jmapiproxy2.cc/media/albums/88_3x4.jpg',
    )
  })

  it('导出 CBZ/PDF 创建任务并切到进度页，失败时提示错误', async () => {
    vi.mocked(commands.exportCbz).mockResolvedValue({ status: 'ok', data: null } as never)
    vi.mocked(commands.exportPdf).mockResolvedValue({
      status: 'error',
      error: { message: '磁盘已满' },
    } as never)
    const { wrapper, store } = mountCard()
    await buttonByTitle(wrapper, '导出 CBZ').trigger('click')
    await flushPromises()
    expect(commands.exportCbz).toHaveBeenCalledTimes(1)
    expect(store.progressesPaneTabName).toBe('export')
    expect(store.currentTabName).toBe('progress')
    expect(document.body.textContent).toContain('已创建 CBZ 导出任务')

    await buttonByTitle(wrapper, '导出 PDF').trigger('click')
    await flushPromises()
    expect(commands.exportPdf).toHaveBeenCalledTimes(1)
    expect(document.body.textContent).toContain('磁盘已满')

    vi.mocked(commands.exportPdf).mockResolvedValue({
      status: 'error',
      error: { message: '' },
    } as never)
    await buttonByTitle(wrapper, '导出 PDF').trigger('click')
    await flushPromises()
    expect(document.body.textContent).toContain('创建 PDF 导出任务失败')
  })

  it('删除按钮需要确认后才回调，且确认文案说明进度会被清除', async () => {
    const { wrapper, handlers } = mountCard()
    await buttonByTitle(wrapper, '删除本地漫画').trigger('click')
    await flushPromises()
    expect(document.body.textContent).toContain('阅读进度会同步清除')
    const confirm = Array.from(document.body.querySelectorAll('button')).find(
      (button) => button.textContent?.trim() === '删除',
    )
    expect(confirm).toBeDefined()
    confirm!.click()
    await flushPromises()
    expect(handlers.handleDeleteComic).toHaveBeenCalledWith(makeComic())
  })

  it('展示更新检查角标：检查失败、待复核、有更新与已下载', async () => {
    const { wrapper } = mountCard({
      updateStatus: {
        comicId: 88,
        checkedAt: 100,
        localChapters: 1,
        remoteChapters: 3,
        missingChapters: 2,
        latestChapterTitle: '第3话',
        hasUpdate: true,
        error: 'timeout',
      },
    })
    expect(wrapper.text()).toContain('检查失败')
    expect(wrapper.text()).toContain('已下载')
    expect(wrapper.find('[title*="检查失败"]').exists()).toBe(true)

    const stale = mountCard({
      updateStatus: {
        comicId: 88,
        checkedAt: 100,
        localChapters: 1,
        remoteChapters: 3,
        missingChapters: 2,
        latestChapterTitle: '第3话',
        hasUpdate: true,
        error: null,
      },
    })
    expect(stale.wrapper.text()).toContain('待复核')
    expect(stale.wrapper.text()).toContain('更新 +2')
  })
})

