// @vitest-environment happy-dom
import { computed, reactive, ref } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ChapterInfo, Comic, PageInfo } from '../../bindings.ts'
import { useStore } from '../../store.ts'
import { DEFAULT_SETTINGS, type ReaderSettings } from './readerSettings.ts'
import { useReaderPrefetch } from './useReaderPrefetch.ts'

const mocks = vi.hoisted(() => ({
  fetchChapterPages: vi.fn(),
}))

vi.mock('../../utils/chapter.ts', () => ({
  fetchChapterPages: mocks.fetchChapterPages,
}))

const chapterInfos = [
  { chapterId: 1, chapterTitle: '第 1 话', order: 1 },
  { chapterId: 2, chapterTitle: '第 2 话', order: 2 },
] as ChapterInfo[]

const comic = { id: 50, name: '预取测试漫画', chapterInfos } as unknown as Comic

function makePages(count: number, prefix = 'page'): PageInfo[] {
  return Array.from({ length: count }, (_, index) => ({
    page: index + 1,
    url: `/${prefix}-${index + 1}.png`,
  })) as PageInfo[]
}

function setup(overrides: Partial<ReaderSettings> = {}) {
  setActivePinia(createPinia())
  const store = useStore()
  store.readerSession = { comic, chapterId: 1, page: 10, returnTab: 'search' }
  const settings = reactive<ReaderSettings>({ ...DEFAULT_SETTINGS, mode: 'webtoon', preloadAhead: 4, ...overrides })
  const page = ref(10)
  const pages = ref(makePages(10))
  const session = computed(() => store.readerSession)
  const nextChapterInfo = computed(() => chapterInfos[1] as ChapterInfo | undefined)
  const prefetch = useReaderPrefetch({ settings, page, pages, session, nextChapterInfo })
  return { store, settings, page, pages, prefetch }
}

describe('useReaderPrefetch 阅读器预取 composable', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.clearAllMocks()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('接近章末时延迟预取下一章清单，并在切章时复用缓存', async () => {
    mocks.fetchChapterPages.mockResolvedValue({ pages: makePages(2, 'next'), source: 'online', pageCount: 2 })
    const { prefetch } = setup()

    prefetch.preloadAroundPage(true)
    expect(mocks.fetchChapterPages).not.toHaveBeenCalled()

    await vi.advanceTimersByTimeAsync(300)
    await vi.waitFor(() => expect(mocks.fetchChapterPages).toHaveBeenCalledTimes(1))
    expect(mocks.fetchChapterPages.mock.calls[0]?.[0]).toMatchObject({ id: 50, name: '预取测试漫画' })
    expect(mocks.fetchChapterPages.mock.calls[0]?.[1]).toBe(2)
    expect(mocks.fetchChapterPages.mock.calls[0]?.[2]).toBeInstanceOf(AbortSignal)

    // 下一章已经预取完成后再次触发窗口更新，只复用清单和图片，不再重复请求。
    prefetch.preloadAroundPage(true)
    await vi.advanceTimersByTimeAsync(300)
    await vi.waitFor(() => expect(mocks.fetchChapterPages).toHaveBeenCalledTimes(1))

    const cached = prefetch.consumePrefetchedChapter(2)
    expect(cached?.pages.map((item) => item.url)).toEqual(['/next-1.png', '/next-2.png'])
    expect(cached?.source).toBe('online')
    expect(prefetch.consumePrefetchedChapter(2)).toBeUndefined()
  })

  it('窗口移动到已预取章节之外或提前消费时不会返回旧章节清单', async () => {
    mocks.fetchChapterPages.mockResolvedValue({ pages: makePages(1, 'next'), source: 'online', pageCount: 1 })
    const { prefetch } = setup()
    prefetch.preloadAroundPage(true)
    await vi.advanceTimersByTimeAsync(300)
    await vi.waitFor(() => expect(mocks.fetchChapterPages).toHaveBeenCalledTimes(1))

    expect(prefetch.consumePrefetchedChapter(999)).toBeUndefined()
    expect(prefetch.consumePrefetchedChapter(2)).toBeUndefined()
  })

  it('卸载清理会取消尚未发出的下一章预取任务', async () => {
    mocks.fetchChapterPages.mockResolvedValue({ pages: makePages(1, 'next'), source: 'online', pageCount: 1 })
    const { prefetch } = setup()
    prefetch.preloadAroundPage(true)
    prefetch.disposePrefetch()

    await vi.advanceTimersByTimeAsync(1000)
    expect(mocks.fetchChapterPages).not.toHaveBeenCalled()
  })

  it('没有页面清单时安全跳过预取，翻页模式仍可按章节边界预取下一章', async () => {
    mocks.fetchChapterPages.mockResolvedValue({ pages: makePages(1, 'next'), source: 'online', pageCount: 1 })
    const { prefetch, pages } = setup()
    pages.value = []
    prefetch.preloadAroundPage(true)
    await vi.advanceTimersByTimeAsync(500)
    expect(mocks.fetchChapterPages).not.toHaveBeenCalled()

    const paged = setup({ mode: 'paged' })
    paged.prefetch.preloadAroundPage(true)
    await vi.advanceTimersByTimeAsync(300)
    await vi.waitFor(() => expect(mocks.fetchChapterPages).toHaveBeenCalledTimes(1))
    expect(paged.prefetch.consumePrefetchedChapter(2)?.pages).toHaveLength(1)
    paged.prefetch.disposePrefetch()
  })
})
