// 阅读器图片预取 composable：当前页邻域预取、下一章清单与首图预取、切换章节时复用缓存。

import type { ComputedRef, Ref } from 'vue'
import type { ChapterInfo, PageInfo, PageList } from '../../bindings.ts'
import { fetchChapterPages } from '../../utils/chapter.ts'
import { ImagePrefetchQueue, type PrefetchRequest } from './imagePrefetchQueue.ts'
import { buildPrefetchPages, nextChapterImageLimit, shouldPrefetchNextChapter } from './readerPrefetch.ts'
import type { ReaderSettings } from './readerSettings.ts'
import type { useStore } from '../../store.ts'

export type PrefetchedChapter = {
  chapterId: number
  pages: PageInfo[]
  source: PageList['source']
}

type ReaderSession = ReturnType<typeof useStore>['readerSession']

export function useReaderPrefetch(params: {
  settings: ReaderSettings
  page: Ref<number>
  pages: Ref<PageInfo[]>
  session: ComputedRef<ReaderSession>
  nextChapterInfo: ComputedRef<ChapterInfo | undefined>
}) {
  const { settings, page, pages, session, nextChapterInfo } = params
  // 预取图片限制并发并按窗口取消，避免预读占满服务端上游名额拖慢当前页。
  const preloadQueue = new ImagePrefetchQueue(2)
  const nextChapterQueue = new ImagePrefetchQueue(1)
  let preloadWindowStart = 0
  let preloadWindowEnd = 0
  let prefetchedChapter: PrefetchedChapter | undefined
  let nextChapterPrefetch:
    | {
        chapterId: number
        controller: AbortController
        promise: Promise<{ pages: PageInfo[]; source: PageList['source'] } | null>
      }
    | undefined
  let nextChapterImagesReady = false
  let nextChapterPrefetchTimer: number | undefined

  /** 清理下一章预取的定时器和图片队列，释放内存。 */
  function clearNextChapterPrefetchArtifacts(): void {
    if (nextChapterPrefetchTimer !== undefined) {
      window.clearTimeout(nextChapterPrefetchTimer)
      nextChapterPrefetchTimer = undefined
    }
    nextChapterQueue.clear()
    nextChapterImagesReady = false
  }

  /** 取消进行中的下一章清单预取，避免切章或退出后继续占用网络。 */
  function cancelNextChapterPrefetch(clearResult = true): void {
    clearNextChapterPrefetchArtifacts()
    if (nextChapterPrefetch !== undefined) {
      const pending = nextChapterPrefetch
      nextChapterPrefetch = undefined
      pending.controller.abort()
    }
    if (clearResult) {
      prefetchedChapter = undefined
    }
  }

  /** 清理当前章节的预加载状态。 */
  function clearPreloads() {
    preloadQueue.clear()
    preloadWindowStart = 0
    preloadWindowEnd = 0
    clearNextChapterPrefetchArtifacts()
  }

  /** 按顺序预取下一章前几张图片，减少切章后等待后续页。 */
  function prefetchNextChapterImages(list: PageInfo[]): void {
    if (list.length === 0) {
      return
    }
    const limit = nextChapterImageLimit(settings.preloadAhead)
    const requests: PrefetchRequest[] = list.slice(0, limit).map((item, index) => ({
      key: `next-${item.page}`,
      url: item.url,
      priority: index === 0 ? 'auto' : 'low',
    }))
    nextChapterImagesReady = true
    nextChapterQueue.update(requests)
  }

  /** 预取下一章页面清单和前几张图片。 */
  function prefetchNextChapter(): void {
    const activeSession = session.value
    const next = nextChapterInfo.value
    if (activeSession === undefined || next === undefined || pages.value.length === 0) {
      return
    }
    if (!shouldPrefetchNextChapter(page.value, pages.value.length)) {
      return
    }
    if (prefetchedChapter?.chapterId === next.chapterId) {
      prefetchNextChapterImages(prefetchedChapter.pages)
      return
    }
    if (nextChapterPrefetch?.chapterId === next.chapterId) {
      return
    }
    const chapterId = next.chapterId
    const controller = new AbortController()
    const promise = fetchChapterPages(activeSession.comic, chapterId, controller.signal)
      .then((pageList) => {
        if (controller.signal.aborted || pageList.pages.length === 0) {
          return null
        }
        prefetchedChapter = {
          chapterId,
          pages: pageList.pages,
          source: pageList.source,
        }
        return { pages: pageList.pages, source: pageList.source }
      })
      .catch(() => null)
    nextChapterPrefetch = { chapterId, controller, promise }
    void promise
      .then((result) => {
        if (result === null || controller.signal.aborted) {
          return
        }
        if (session.value?.comic.id !== activeSession.comic.id || nextChapterInfo.value?.chapterId !== chapterId) {
          return
        }
        prefetchNextChapterImages(result.pages)
      })
      .finally(() => {
        if (nextChapterPrefetch?.promise === promise) {
          nextChapterPrefetch = undefined
        }
      })
  }

  /** 在接近章节末尾时安排下一章预取。 */
  function scheduleNextChapterPrefetch(): void {
    if (nextChapterPrefetchTimer !== undefined || nextChapterImagesReady || nextChapterPrefetch !== undefined) {
      return
    }
    // 让当前页先发请求，下一章清单和图片稍后再占用网络。
    nextChapterPrefetchTimer = window.setTimeout(() => {
      nextChapterPrefetchTimer = undefined
      prefetchNextChapter()
    }, 300)
  }

  /** 预取当前页前后的图片，避免翻页空白。 */
  function preloadAroundPage(force = false) {
    if (pages.value.length === 0) {
      return
    }
    // 翻页模式只需要左右各两页；Webtoon 向后阅读为主，按用户设置预取更多页。
    const isWebtoon = settings.mode === 'webtoon'
    const ahead = isWebtoon ? settings.preloadAhead : 2
    const behind = isWebtoon ? 0 : 2
    const start = Math.max(1, page.value - behind)
    const end = Math.min(pages.value.length, page.value + ahead)
    if (!force && start === preloadWindowStart && end === preloadWindowEnd) {
      return
    }

    // 按离当前页由近到远排队；窗口移动时队列会取消已经跑远的请求并优先加载近页。
    const requests: PrefetchRequest[] = []
    for (const preloadPage of buildPrefetchPages(page.value, pages.value.length, ahead, behind)) {
      const target = pages.value[preloadPage - 1]
      if (target === undefined) {
        continue
      }
      requests.push({
        key: String(preloadPage),
        url: target.url,
        // 下一张优先，远处预取降级，避免和当前可见页抢带宽。
        priority: preloadPage === page.value + 1 ? 'auto' : 'low',
      })
    }
    preloadQueue.update(requests)
    preloadWindowStart = start
    preloadWindowEnd = end
    if (shouldPrefetchNextChapter(page.value, pages.value.length)) {
      scheduleNextChapterPrefetch()
    }
  }

  /** 取出并清理当前章节的预取状态，供加载章节时复用下一章缓存。 */
  function consumePrefetchedChapter(chapterId: number): PrefetchedChapter | undefined {
    const cached = prefetchedChapter?.chapterId === chapterId ? prefetchedChapter : undefined
    cancelNextChapterPrefetch(true)
    clearPreloads()
    return cached
  }

  /** 卸载阅读器时中止所有预取。 */
  function disposePrefetch(): void {
    cancelNextChapterPrefetch(true)
    clearPreloads()
  }

  return { preloadAroundPage, consumePrefetchedChapter, disposePrefetch }
}
