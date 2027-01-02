// Webtoon 布局 composable：窗口内图片测量、比例缓存、滚动定位与可视页检测。

import { nextTick, ref, type ComputedRef, type Ref } from 'vue'
import type { PageInfo } from '../../bindings.ts'
import { getPageRatio, loadPageRatios, pageRatioKey, rememberPageRatio, savePageRatios } from './readerPageRatios.ts'
import type { ReaderSettings } from './readerSettings.ts'
import { shouldMountWebtoonPage as inMountWindow } from './readerWebtoonWindow.ts'
import type { useStore } from '../../store.ts'

type ReaderSession = ReturnType<typeof useStore>['readerSession']

type WebtoonPageStyle = {
  containIntrinsicSize?: string
  aspectRatio?: string
}

export function useReaderWebtoonLayout(params: {
  settings: ReaderSettings
  page: Ref<number>
  pages: Ref<PageInfo[]>
  session: ComputedRef<ReaderSession>
  pagedScrollRef: Ref<HTMLElement | undefined>
  webtoonScrollRef: Ref<HTMLElement | undefined>
  onVisiblePageChange: (visiblePage: number) => void
}) {
  const { settings, page, pages, session, pagedScrollRef, webtoonScrollRef, onVisiblePageChange } = params
  const pageRatios = loadPageRatios()
  const webtoonPageHeights = ref<Record<number, number>>({})
  let pageRatiosSaveTimer: number | undefined
  let scrollFrame: number | undefined
  let resizeFrame: number | undefined
  let programmaticScroll = false
  let webtoonPageElements: HTMLElement[] = []

  /** 刷新 Webtoon 模式下的页面占位元素引用；窗口外图片虽未挂载，占位元素仍然存在。 */
  function refreshWebtoonPageElements(): void {
    webtoonPageElements = Array.from(webtoonScrollRef.value?.querySelectorAll<HTMLElement>('[data-page]') ?? [])
  }

  /** 清空页面元素引用，切回分页模式或卸载时释放 DOM 引用。 */
  function clearWebtoonPageElements(): void {
    webtoonPageElements = []
  }

  /** 清空章节切换后的页面高度缓存。 */
  function clearWebtoonHeights(): void {
    webtoonPageHeights.value = {}
  }

  /** 判断指定页是否应该挂载图片节点；其余页仅保留带比例的占位元素。 */
  function shouldMountWebtoonPage(pageNumber: number): boolean {
    return inMountWindow(pageNumber, page.value, settings.preloadAhead, pages.value.length)
  }

  /** 把指定页滚动到视口顶部；等待下一次渲染让目标页图片先挂载。 */
  async function scrollToPage(target: number): Promise<void> {
    if (settings.mode === 'webtoon' && webtoonScrollRef.value !== undefined) {
      programmaticScroll = true
      await nextTick()
      if (webtoonPageElements.length === 0) {
        refreshWebtoonPageElements()
      }
      const element = webtoonPageElements[target - 1]
      element?.scrollIntoView({ block: 'start' })
      window.setTimeout(() => {
        programmaticScroll = false
      }, 50)
    } else {
      pagedScrollRef.value?.scrollTo({ top: 0 })
    }
  }

  /** 监听 Webtoon 滚动，二分查找当前页并更新页码。 */
  function onWebtoonScroll(): void {
    if (programmaticScroll || scrollFrame !== undefined || webtoonScrollRef.value === undefined) {
      return
    }
    scrollFrame = window.requestAnimationFrame(() => {
      scrollFrame = undefined
      const container = webtoonScrollRef.value
      if (container === undefined) {
        return
      }
      if (webtoonPageElements.length === 0) {
        refreshWebtoonPageElements()
      }
      const containerTop = container.getBoundingClientRect().top
      let visiblePage = 1
      // 页面位置随滚动单调递增，用二分查找代替逐页遍历，长章节滚动时避免每帧 O(n) 布局查询。
      let low = 0
      let high = webtoonPageElements.length - 1
      while (low <= high) {
        // 二分查找当前可见页。
        const middle = (low + high) >> 1
        const element = webtoonPageElements[middle]
        const top = element.getBoundingClientRect().top - containerTop
        if (top <= 72) {
          visiblePage = Number(element.dataset.page ?? visiblePage)
          low = middle + 1
        } else {
          high = middle - 1
        }
      }
      if (visiblePage !== page.value) {
        page.value = visiblePage
        onVisiblePageChange(visiblePage)
      }
    })
  }

  /** 当前会话指定页码的宽高比缓存键。 */
  function currentPageRatioKey(pageNumber: number): string | undefined {
    const activeSession = session.value
    return activeSession === undefined
      ? undefined
      : pageRatioKey(activeSession.comic.id, activeSession.chapterId, pageNumber)
  }

  /** 合并短时间内的比例变化后再写 localStorage，避免连续加载页面时反复序列化。 */
  function schedulePageRatiosSave(): void {
    if (pageRatiosSaveTimer !== undefined) {
      window.clearTimeout(pageRatiosSaveTimer)
    }
    pageRatiosSaveTimer = window.setTimeout(() => {
      pageRatiosSaveTimer = undefined
      savePageRatios(pageRatios)
    }, 500)
  }

  /** 记录 Webtoon 页面高度与宽高比，供滚动定位和下次进入预先占位。 */
  function updateWebtoonPageHeight(item: Pick<PageInfo, 'page'>, image: HTMLImageElement): void {
    if (settings.mode !== 'webtoon' || image.naturalWidth <= 0 || image.clientWidth <= 0) {
      return
    }
    const key = currentPageRatioKey(item.page)
    if (key !== undefined && rememberPageRatio(pageRatios, key, image.naturalWidth, image.naturalHeight)) {
      schedulePageRatiosSave()
    }
    webtoonPageHeights.value[item.page] = Math.round((image.naturalHeight / image.naturalWidth) * image.clientWidth)
  }

  /** 重新计算当前已挂载图片的 Webtoon 页面高度。 */
  function refreshWebtoonHeights(): void {
    if (settings.mode !== 'webtoon' || webtoonScrollRef.value === undefined) {
      return
    }
    for (const pageElement of webtoonPageElements) {
      const image = pageElement.querySelector('img')
      const pageNumber = Number(pageElement.dataset.page)
      if (!(image instanceof HTMLImageElement) || !Number.isFinite(pageNumber)) {
        continue
      }
      updateWebtoonPageHeight({ page: pageNumber }, image)
    }
  }

  /** 返回 Webtoon 页面的占位尺寸样式；有缓存比例时直接按比例预留高度，减少未加载页撑开后位置漂移。 */
  function webtoonPageStyle(pageNumber: number): WebtoonPageStyle {
    const style: WebtoonPageStyle = {}
    const height = webtoonPageHeights.value[pageNumber]
    if (height !== undefined) {
      style.containIntrinsicSize = `auto ${height}px`
    }
    const key = currentPageRatioKey(pageNumber)
    const ratio = key === undefined ? undefined : getPageRatio(pageRatios, key)
    if (ratio !== undefined) {
      style.aspectRatio = String(1 / ratio)
    }
    return style
  }

  /** 窗口尺寸变化时刷新页面元素引用与已挂载图片高度。 */
  function onWindowResize(): void {
    if (resizeFrame !== undefined) {
      return
    }
    resizeFrame = window.requestAnimationFrame(() => {
      resizeFrame = undefined
      refreshWebtoonPageElements()
      refreshWebtoonHeights()
    })
  }

  /** 停止帧回调并立即刷盘比例缓存。 */
  function flushPageRatios(): void {
    if (pageRatiosSaveTimer !== undefined) {
      window.clearTimeout(pageRatiosSaveTimer)
      pageRatiosSaveTimer = undefined
      savePageRatios(pageRatios)
    }
  }

  /** 卸载时释放帧、定时器与 DOM 引用。 */
  function disposeWebtoonLayout(): void {
    if (scrollFrame !== undefined) {
      window.cancelAnimationFrame(scrollFrame)
      scrollFrame = undefined
    }
    if (resizeFrame !== undefined) {
      window.cancelAnimationFrame(resizeFrame)
      resizeFrame = undefined
    }
    flushPageRatios()
    webtoonPageElements = []
  }

  return {
    clearWebtoonHeights,
    clearWebtoonPageElements,
    disposeWebtoonLayout,
    onWebtoonScroll,
    onWindowResize,
    refreshWebtoonHeights,
    refreshWebtoonPageElements,
    scrollToPage,
    shouldMountWebtoonPage,
    updateWebtoonPageHeight,
    webtoonPageStyle,
  }
}
