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

/** 章节页清单缓存时间：短时间内来回切章无需重复请求服务端。 */
const CHAPTER_PAGES_CACHE_TTL_MS = 5 * 60 * 1000
/** 前端最多缓存最近使用的章节清单数量，避免长会话占用内存。 */
const CHAPTER_PAGES_CACHE_MAX_ENTRIES = 12
/** 单次章节页清单请求的超时时间，避免上游或本地接口长时间无响应一直转圈。 */
export const CHAPTER_PAGES_FETCH_TIMEOUT_MS = 20_000

type CachedChapterPages = {
  pageList: PageList
  expiresAt: number
}

const chapterPagesCache = new Map<string, CachedChapterPages>()

/** 清空前端章节页清单缓存，主要供测试和切换账号时隔离状态。 */
export function clearChapterPagesCache(): void {
  chapterPagesCache.clear()
}

/** 写入最近使用的章节清单，超过容量时淘汰最久未用的条目。 */
function cacheChapterPages(key: string, pageList: PageList): void {
  chapterPagesCache.delete(key)
  chapterPagesCache.set(key, { pageList, expiresAt: Date.now() + CHAPTER_PAGES_CACHE_TTL_MS })
  while (chapterPagesCache.size > CHAPTER_PAGES_CACHE_MAX_ENTRIES) {
    const oldestKey = chapterPagesCache.keys().next().value
    if (oldestKey === undefined) {
      break
    }
    chapterPagesCache.delete(oldestKey)
  }
}

/** 读取仍在有效期内的章节清单，命中时刷新最近使用顺序。 */
function readCachedChapterPages(key: string): PageList | undefined {
  const cached = chapterPagesCache.get(key)
  if (cached === undefined) {
    return undefined
  }
  if (cached.expiresAt <= Date.now()) {
    chapterPagesCache.delete(key)
    return undefined
  }
  chapterPagesCache.delete(key)
  chapterPagesCache.set(key, cached)
  return cached.pageList
}

/** 带超时并联动外部取消信号的请求包装；超时会中止底层请求并给出可读错误。 */
async function requestWithTimeout<T>(
  request: (signal: AbortSignal) => Promise<T>,
  externalSignal: AbortSignal | undefined,
  timeoutMessage: string,
): Promise<T> {
  const controller = new AbortController()
  const abortFromExternal = () => controller.abort()
  if (externalSignal?.aborted) {
    controller.abort()
  } else {
    externalSignal?.addEventListener('abort', abortFromExternal, { once: true })
  }
  let timedOut = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      timedOut = true
      controller.abort()
      reject(new Error(timeoutMessage))
    }, CHAPTER_PAGES_FETCH_TIMEOUT_MS)
  })
  try {
    return await Promise.race([request(controller.signal), timeout])
  } catch (reason) {
    if (timedOut) {
      throw new Error(timeoutMessage)
    }
    throw reason
  } finally {
    if (timer !== undefined) {
      clearTimeout(timer)
    }
    externalSignal?.removeEventListener('abort', abortFromExternal)
  }
}

/**
 * 按章节本地状态选择阅读来源：已下载/已导出走本地接口，否则走在线阅读接口。
 * 成功返回的非空清单会在前端短暂缓存，来回切章时可直接复用；章节不存在时交给在线阅读接口返回明确错误。
 */
export async function fetchChapterPages(comic: Comic, chapterId: number, signal?: AbortSignal): Promise<PageList> {
  const chapter = comic.chapterInfos.find((item) => item.chapterId === chapterId)
  const local = isChapterLocallyReadable(chapter)
  // 来源状态变化后使用不同缓存键，避免下载完成后仍命中旧的在线阅读清单。
  const cacheKey = `${local ? 'local' : 'online'}:${comic.id}:${chapterId}`
  const cached = readCachedChapterPages(cacheKey)
  if (cached !== undefined) {
    return cached
  }
  const timeoutMessage = local ? '加载本地章节超时' : '加载在线章节超时'
  const pageList = await requestWithTimeout(
    (requestSignal) =>
      local
        ? commands.getReaderPages(comic.id, chapterId, requestSignal)
        : commands.getOnlineReaderPages(comic.id, chapterId, requestSignal),
    signal,
    timeoutMessage,
  )
  if (!signal?.aborted && pageList.pages.length > 0) {
    cacheChapterPages(cacheKey, pageList)
  }
  return pageList
}
