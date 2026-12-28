// @vitest-environment happy-dom
import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Comic } from './bindings.ts'
import {
  buildChapterPath,
  buildReaderPath,
  buildTabPath,
  enterReaderFromChapter,
  enterReaderFromTab,
  initializeRouter,
  leaveReader,
  navigateToTab,
  openChapter,
  parseRoute,
  queryEnum,
  queryNumber,
  readScrollPosition,
  replaceTabQuery,
  resetRouterForTests,
  saveScrollPosition,
  syncReaderUrl,
} from './router.ts'
import { useStore } from './store.ts'

const mocks = vi.hoisted(() => ({
  getComic: vi.fn(),
  getLibraryComic: vi.fn(),
}))

vi.mock('./bindings.ts', () => ({
  commands: {
    getComic: mocks.getComic,
    getLibraryComic: mocks.getLibraryComic,
  },
}))

function makeComic(id = 42): Comic {
  return {
    id,
    name: `路由测试漫画${id}`,
    author: ['作者'],
    tags: [],
    chapterInfos: [
      { chapterId: 1, chapterTitle: '第1话', order: 1, isPdfExported: false, isCbzExported: false },
      { chapterId: 2, chapterTitle: '第2话', order: 2, isPdfExported: false, isCbzExported: false },
    ],
  } as unknown as Comic
}

function setup(url: string) {
  window.history.replaceState({}, '', url)
  const pinia = createPinia()
  setActivePinia(pinia)
  return { store: useStore(), pinia }
}

describe('前端 URL 路由', () => {
  beforeEach(() => {
    resetRouterForTests()
    mocks.getComic.mockReset()
    mocks.getLibraryComic.mockReset()
    window.sessionStorage.clear()
    window.history.replaceState({}, '', '/')
  })

  it('解析路径与查询参数并过滤非法值', () => {
    const root = parseRoute('/', '?keyword=海贼&page=2')
    expect(root.kind).toBe('tab')
    if (root.kind === 'tab') {
      expect(root.tab).toBe('search')
      expect(root.query.get('keyword')).toBe('海贼')
    }
    expect(parseRoute('/downloaded/', '?q=a&sort=name')).toMatchObject({ kind: 'tab', tab: 'downloaded' })
    expect(parseRoute('/comics/12', '?from=favorite')).toMatchObject({ kind: 'chapter', comicId: 12 })
    expect(parseRoute('/reader/12/34', '?page=3&source=tab')).toMatchObject({
      kind: 'reader',
      comicId: 12,
      chapterId: 34,
    })
    expect(parseRoute('/unknown').kind).toBe('unknown')

    const query = new URLSearchParams({ keyword: '海贼', page: '3', sort: '', scope: 'all', time: 'x' })
    expect(queryNumber(query, 'page', 1)).toBe(3)
    expect(queryNumber(query, 'missing', 5)).toBe(5)
    expect(queryNumber(new URLSearchParams('page=NaN'), 'page', 1)).toBe(1)
    expect(queryEnum(query, 'scope', ['all', 'author'] as const, 'all')).toBe('all')
    expect(queryEnum(query, 'time', ['day', 'week'] as const, 'week')).toBe('week')
    expect(queryEnum(query, 'missing', ['day'] as const, 'day')).toBe('day')

    const searchPath = buildTabPath('search', {
      keyword: '海贼',
      page: 2,
      sort: '',
      scope: undefined,
      time: null,
      invalid: 'drop-me',
    })
    const parsed = new URL(searchPath, 'http://localhost')
    expect(parsed.pathname).toBe('/search')
    expect(parsed.searchParams.get('keyword')).toBe('海贼')
    expect(parsed.searchParams.get('page')).toBe('2')
    expect(parsed.searchParams.has('invalid')).toBe(false)
    expect(buildTabPath('recommend')).toBe('/recommend')
    expect(buildChapterPath(12)).toBe('/comics/12')
    expect(buildChapterPath(12, 'favorite')).toBe('/comics/12?from=favorite')
    const readerPath = buildReaderPath(12, 34, 3, 'bookshelf', 'tab')
    const readerUrl = new URL(readerPath, 'http://localhost')
    expect(readerUrl.pathname).toBe('/reader/12/34')
    expect(readerUrl.searchParams.get('page')).toBe('3')
    expect(readerUrl.searchParams.get('from')).toBe('bookshelf')
    expect(readerUrl.searchParams.get('source')).toBe('tab')
    expect(buildReaderPath(12, 34, 0, 'search')).toBe('/reader/12/34')
  })

  it('初始根路径会整理为 /search 并保留合法查询参数', async () => {
    const { store } = setup('/?keyword=海贼&page=2&unknown=1')
    expect(await initializeRouter(store)).toBeNull()
    expect(store.currentTabName).toBe('search')
    expect(window.location.pathname).toBe('/search')
    expect(window.location.search).toBe('?keyword=%E6%B5%B7%E8%B4%BC&page=2')
    expect((window.history.state as { jm?: boolean }).jm).toBe(true)
  })

  it('刷新章节详情与阅读器地址可以恢复来源和页码', async () => {
    const { store } = setup('/comics/42?from=downloaded')
    mocks.getLibraryComic.mockResolvedValue(makeComic())
    expect(await initializeRouter(store)).toBeNull()
    expect(store.routeReady).toBe(true)
    expect(store.currentTabName).toBe('chapter')
    expect(store.chapterReturnTab).toBe('downloaded')
    expect(store.pickedComic?.id).toBe(42)
    expect(mocks.getLibraryComic).toHaveBeenCalledWith(42)
    expect(mocks.getComic).not.toHaveBeenCalled()

    resetRouterForTests()
    const reader = setup('/reader/42/2?page=3&from=bookshelf&source=tab')
    mocks.getComic.mockResolvedValue({ status: 'ok', data: makeComic() })
    expect(await initializeRouter(reader.store)).toBeNull()
    expect(reader.store.currentTabName).toBe('bookshelf')
    expect(reader.store.readerSession).toMatchObject({
      chapterId: 2,
      page: 3,
      returnTab: 'bookshelf',
    })
    expect(reader.store.pickedComic?.id).toBe(42)
  })

  it('详情缺失或章节不存在时回退到来源页面并给出提示', async () => {
    const missing = setup('/comics/99?from=favorite')
    mocks.getComic.mockResolvedValue({ status: 'error', error: { message: 'not found' } })
    expect(await initializeRouter(missing.store)).toContain('未找到这本漫画')
    expect(missing.store.currentTabName).toBe('favorite')
    expect(window.location.pathname).toBe('/favorite')

    resetRouterForTests()
    const badChapter = setup('/reader/42/999?from=search')
    mocks.getComic.mockResolvedValue({ status: 'ok', data: makeComic() })
    expect(await initializeRouter(badChapter.store)).toContain('章节不存在')
    expect(badChapter.store.currentTabName).toBe('chapter')
    expect(badChapter.store.readerSession).toBeUndefined()
    expect(window.location.pathname).toBe('/comics/42')

    resetRouterForTests()
    const badTab = setup('/reader/42/999?from=bookshelf&source=tab')
    mocks.getComic.mockResolvedValue({ status: 'ok', data: makeComic() })
    expect(await initializeRouter(badTab.store)).toContain('章节不存在')
    expect(badTab.store.currentTabName).toBe('bookshelf')
    expect(window.location.pathname).toBe('/bookshelf')
  })

  it('切换标签、打开详情和进入阅读器会写入历史并保留返回地址', async () => {
    const { store } = setup('/search?keyword=abc')
    await initializeRouter(store)
    navigateToTab('downloaded', { q: '海贼', page: 2 })
    expect(window.location.pathname).toBe('/downloaded')
    expect(new URLSearchParams(window.location.search).get('q')).toBe('海贼')
    expect(store.currentTabName).toBe('downloaded')

    replaceTabQuery('downloaded', { q: '新词', filter: 'all' })
    expect(window.location.search).toContain('q=')
    expect(window.location.search).toContain('filter=all')

    openChapter(makeComic(), 'favorite')
    expect(store.currentTabName).toBe('chapter')
    expect(store.chapterReturnTab).toBe('favorite')
    expect(window.location.pathname).toBe('/comics/42')
    expect(window.location.search).toBe('?from=favorite')

    expect(enterReaderFromChapter(makeComic(), 2, 0)).toBe(true)
    expect(store.readerSession?.chapterId).toBe(2)
    expect(window.location.pathname).toBe('/reader/42/2')
    expect((window.history.state as { readerBack?: string }).readerBack).toBe('/comics/42?from=favorite')

    store.updateReaderPage(4)
    syncReaderUrl()
    expect(new URLSearchParams(window.location.search).get('page')).toBe('4')
    expect((window.history.state as { readerBack?: string }).readerBack).toBe('/comics/42?from=favorite')

    const backSpy = vi.spyOn(window.history, 'back').mockImplementation(() => {})
    leaveReader()
    expect(backSpy).toHaveBeenCalledTimes(1)
    backSpy.mockRestore()
  })

  it('直接打开阅读器关闭时按来源返回详情或列表，书架续读保留列表来源', async () => {
    const { store } = setup('/reader/42/1?from=search')
    mocks.getComic.mockResolvedValue({ status: 'ok', data: makeComic() })
    await initializeRouter(store)
    leaveReader()
    expect(store.readerSession).toBeUndefined()
    expect(store.currentTabName).toBe('chapter')
    expect(window.location.pathname).toBe('/comics/42')

    resetRouterForTests()
    const tab = setup('/search')
    await initializeRouter(tab.store)
    expect(enterReaderFromTab(makeComic(), 1, 2, 'bookshelf')).toBe(true)
    expect(window.location.pathname).toBe('/reader/42/1')
    expect(new URLSearchParams(window.location.search).get('source')).toBe('tab')
    expect((window.history.state as { readerBack?: string }).readerBack).toBe('/search')

    // 去掉 readerBack 模拟直接打开链接后的关闭流程。
    window.history.replaceState({ jm: true }, '', window.location.href)
    leaveReader()
    expect(tab.store.currentTabName).toBe('bookshelf')
    expect(window.location.pathname).toBe('/bookshelf')
    expect(enterReaderFromTab(makeComic(), 999, 0, 'search')).toBe(false)
  })

  it('浏览器前进后退会重新应用地址并清除旧的阅读会话', async () => {
    const { store } = setup('/search?keyword=abc')
    await initializeRouter(store)
    openChapter(makeComic(), 'search')
    enterReaderFromChapter(makeComic(), 1, 2)
    const versionBefore = store.routeVersion
    window.history.replaceState({ jm: true }, '', '/favorite?page=3&sort=name&folderId=9')
    window.dispatchEvent(new PopStateEvent('popstate'))
    await vi.waitFor(() => {
      expect(store.currentTabName).toBe('favorite')
      expect(store.routeVersion).toBeGreaterThan(versionBefore)
    })
    expect(store.readerSession).toBeUndefined()

    window.history.replaceState({ jm: true }, '', '/comics/42?from=weekly')
    mocks.getComic.mockResolvedValue({ status: 'ok', data: makeComic() })
    window.dispatchEvent(new PopStateEvent('popstate'))
    await vi.waitFor(() => {
      expect(store.currentTabName).toBe('chapter')
      expect(store.chapterReturnTab).toBe('weekly')
    })
    expect(store.pickedComic?.id).toBe(42)
  })

  it('滚动位置按地址记录并在异常存储内容下安全降级', () => {
    window.history.replaceState({}, '', '/search?keyword=a')
    expect(readScrollPosition()).toBe(0)
    saveScrollPosition(240)
    expect(readScrollPosition()).toBe(240)
    expect(readScrollPosition('/downloaded')).toBe(0)
    window.sessionStorage.setItem('jm:scroll-positions', '{bad')
    expect(readScrollPosition()).toBe(0)
    saveScrollPosition(10)
    expect(readScrollPosition()).toBe(0)
  })
})
