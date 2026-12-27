import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Comic } from '../bindings'
import { clearChapterPagesCache, fetchChapterPages, isChapterLocallyReadable } from './chapter'

const mocks = vi.hoisted(() => ({
  getReaderPages: vi.fn(),
  getOnlineReaderPages: vi.fn(),
}))

vi.mock('../bindings.ts', () => ({
  commands: {
    getReaderPages: mocks.getReaderPages,
    getOnlineReaderPages: mocks.getOnlineReaderPages,
  },
}))

/** 构造只含章节信息的测试漫画。 */
function comicWith(chapters: Comic['chapterInfos']): Comic {
  return { id: 321, name: '测试漫画', chapterInfos: chapters } as Comic
}

describe('章节在线阅读选择', () => {
  beforeEach(() => {
    mocks.getReaderPages.mockReset()
    mocks.getOnlineReaderPages.mockReset()
    clearChapterPagesCache()
  })

  it('只有下载目录或 CBZ 导出标记才算本地可读', () => {
    expect(isChapterLocallyReadable(undefined)).toBe(false)
    expect(isChapterLocallyReadable({ chapterDownloadDir: null, isCbzExported: false })).toBe(false)
    expect(isChapterLocallyReadable({ chapterDownloadDir: '', isCbzExported: false })).toBe(false)
    expect(isChapterLocallyReadable({ chapterDownloadDir: '   ', isCbzExported: false })).toBe(false)
    expect(isChapterLocallyReadable({ chapterDownloadDir: '/data/c1', isCbzExported: false })).toBe(true)
    expect(isChapterLocallyReadable({ chapterDownloadDir: null, isCbzExported: true })).toBe(true)
  })

  it('已下载章节继续使用本地阅读接口', async () => {
    const comic = comicWith([
      { chapterId: 11, chapterTitle: '第1话', order: 1, chapterDownloadDir: '/data/c1', isPdfExported: false, isCbzExported: false },
    ])
    mocks.getReaderPages.mockResolvedValue({ pages: [], pageCount: 0, source: 'directory' })
    await fetchChapterPages(comic, 11)
    expect(mocks.getReaderPages).toHaveBeenCalledWith(321, 11)
    expect(mocks.getOnlineReaderPages).not.toHaveBeenCalled()
  })

  it('未下载章节和缺失章节走在线阅读接口', async () => {
    const comic = comicWith([{ chapterId: 12, chapterTitle: '第2话', order: 2, isPdfExported: false, isCbzExported: false }])
    mocks.getOnlineReaderPages.mockResolvedValue({ pages: [], pageCount: 0, source: 'online' })
    await fetchChapterPages(comic, 12)
    await fetchChapterPages(comic, 99)
    expect(mocks.getOnlineReaderPages).toHaveBeenNthCalledWith(1, 321, 12)
    expect(mocks.getOnlineReaderPages).toHaveBeenNthCalledWith(2, 321, 99)
    expect(mocks.getReaderPages).not.toHaveBeenCalled()
  })

  it('成功返回的非空清单在有效期内复用，过期后重新请求', async () => {
    vi.useFakeTimers()
    try {
      vi.setSystemTime(new Date('2026-01-01T00:00:00Z'))
      const comic = comicWith([{ chapterId: 12, chapterTitle: '第2话', order: 2, isPdfExported: false, isCbzExported: false }])
      const pageList = {
        pages: [{ page: 1, url: '/api/v1/online/comics/321/chapters/12/pages/1' }],
        pageCount: 1,
        source: 'online' as const,
      }
      mocks.getOnlineReaderPages.mockResolvedValue(pageList)
      await expect(fetchChapterPages(comic, 12)).resolves.toEqual(pageList)
      await expect(fetchChapterPages(comic, 12)).resolves.toEqual(pageList)
      expect(mocks.getOnlineReaderPages).toHaveBeenCalledTimes(1)

      vi.setSystemTime(new Date('2026-01-01T00:05:01Z'))
      await fetchChapterPages(comic, 12)
      expect(mocks.getOnlineReaderPages).toHaveBeenCalledTimes(2)
    } finally {
      vi.useRealTimers()
    }
  })

  it('本地状态变化后不会命中在线阅读清单缓存，取消的请求不写缓存', async () => {
    const comic = comicWith([{ chapterId: 12, chapterTitle: '第2话', order: 2, isPdfExported: false, isCbzExported: false }])
    const onlineList = {
      pages: [{ page: 1, url: '/api/v1/online/comics/321/chapters/12/pages/1' }],
      pageCount: 1,
      source: 'online' as const,
    }
    const localList = {
      pages: [{ page: 1, url: '/api/v1/reader/comics/321/chapters/12/pages/1' }],
      pageCount: 1,
      source: 'directory' as const,
    }
    mocks.getOnlineReaderPages.mockResolvedValue(onlineList)
    mocks.getReaderPages.mockResolvedValue(localList)
    await fetchChapterPages(comic, 12)
    const downloadedComic = comicWith([
      { chapterId: 12, chapterTitle: '第2话', order: 2, chapterDownloadDir: '/data/c12', isPdfExported: false, isCbzExported: false },
    ])
    await expect(fetchChapterPages(downloadedComic, 12)).resolves.toEqual(localList)
    expect(mocks.getReaderPages).toHaveBeenCalledTimes(1)

    clearChapterPagesCache()
    const controller = new AbortController()
    mocks.getOnlineReaderPages.mockImplementation(async (_comicId, _chapterId, signal?: AbortSignal) => {
      expect(signal).toBe(controller.signal)
      controller.abort()
      return { pages: [], pageCount: 0, source: 'online' as const }
    })
    await fetchChapterPages(comic, 99, controller.signal)
    expect(mocks.getOnlineReaderPages).toHaveBeenLastCalledWith(321, 99, controller.signal)
    expect(controller.signal.aborted).toBe(true)
  })
})
