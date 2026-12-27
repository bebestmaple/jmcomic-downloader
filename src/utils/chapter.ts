import { commands, type ChapterInfo, type Comic, type PageList } from '../bindings'

/** 判断章节是否已有本地可读文件（下载目录或已导出 CBZ）。 */
export function isChapterLocallyReadable(
  chapter: Pick<ChapterInfo, 'chapterDownloadDir' | 'isCbzExported'> | undefined,
): boolean {
  if (chapter === undefined) {
    return false
  }
  const hasDownloadDir = typeof chapter.chapterDownloadDir === 'string' && chapter.chapterDownloadDir.trim() !== ''
  return hasDownloadDir || chapter.isCbzExported === true
}

/**
 * 按章节本地状态选择阅读来源：已下载/已导出走本地接口，否则走在线阅读接口。
 * 章节不存在时交给在线阅读接口返回明确错误。
 */
export async function fetchChapterPages(comic: Comic, chapterId: number): Promise<PageList> {
  const chapter = comic.chapterInfos.find((item) => item.chapterId === chapterId)
  if (isChapterLocallyReadable(chapter)) {
    return commands.getReaderPages(comic.id, chapterId)
  }
  return commands.getOnlineReaderPages(comic.id, chapterId)
}
