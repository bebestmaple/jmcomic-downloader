import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Comic } from '../bindings'
import { fetchChapterPages, isChapterLocallyReadable } from './chapter'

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
})
