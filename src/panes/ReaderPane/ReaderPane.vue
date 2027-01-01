<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { commands, type PageInfo, type PageList } from '../../bindings.ts'
import { fetchChapterPages, isChapterLocallyReadable } from '../../utils/chapter.ts'
import { useStore } from '../../store.ts'
import { darkTheme } from 'naive-ui/es/themes/dark'
import { NConfigProvider } from 'naive-ui/es/config-provider/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { GlobalThemeOverrides } from 'naive-ui/es/config-provider/index'
import { PhX } from '@phosphor-icons/vue'
import { readerTapAction, type ReaderTapAction } from './readerGestures.ts'
import {
  DEFAULT_SETTINGS,
  loadSettings,
  normalizePreloadAhead,
  saveSettings,
  type ReaderSettings,
} from './readerSettings.ts'
import { useReaderProgress, type ProgressOverride } from './useReaderProgress.ts'
import { useReaderPrefetch } from './useReaderPrefetch.ts'
import { getPageRatio, loadPageRatios, pageRatioKey, rememberPageRatio, savePageRatios } from './readerPageRatios.ts'
import { leaveReader } from '../../router.ts'
import ReaderHeader from './ReaderHeader.vue'
import ReaderFooter from './ReaderFooter.vue'
import ReaderSettingsPanel from './ReaderSettingsPanel.vue'
import './reader.css'

// 阅读器独立于应用主界面的明暗主题，Naive UI 控件也要跟着切换，否则深色面板里会出现白底输入框。
const readerThemeOverrides: GlobalThemeOverrides = {
  common: {
    primaryColor: '#f97316',
    primaryColorHover: '#fb923c',
    primaryColorPressed: '#ea580c',
    primaryColorSuppl: '#fb923c',
    borderRadius: '8px',
    borderRadiusSmall: '6px',
    fontFamily:
      '-apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", sans-serif',
  },
  Button: {
    paddingSmall: '0 9px',
  },
}

const store = useStore()
const message = useMessage()
const settings = reactive<ReaderSettings>(loadSettings())
const page = ref(1)
const pages = ref<PageInfo[]>([])
const loading = ref(false)
const error = ref('')
const zoom = ref(1)
const settingsShowing = ref(false)
const isFullscreen = ref(false)
const chromeVisible = ref(true)
const systemDark = ref(window.matchMedia('(prefers-color-scheme: dark)').matches)
const webtoonScrollRef = ref<HTMLElement>()
const pagedScrollRef = ref<HTMLElement>()
const readerRootRef = ref<HTMLElement>()
const progressOverride = ref<ProgressOverride>()
const failedPage = ref<PageInfo>()
const pageSources = ref<Record<number, string>>({})
const webtoonPageHeights = ref<Record<number, number>>({})
const pageRatios = loadPageRatios()
const pageSource = ref<PageList['source']>('directory')

let pageRatiosSaveTimer: number | undefined
let loadSeq = 0
let loadController: AbortController | undefined
let scrollFrame: number | undefined
let programmaticScroll = false
let failedChapterRequest: { chapterId: number; page?: number } | undefined
let retryCounts = new Map<number, number>()
let resizeFrame: number | undefined
let touchStartX = 0
let touchStartY = 0
let touchActive = false
let previousBodyOverflow = ''
let webtoonPageElements: HTMLElement[] = []
let themeMediaQuery: MediaQueryList | undefined
let suppressTapUntil = 0

const session = computed(() => store.readerSession)
const comic = computed(() => session.value?.comic)
// 所有章节都进入阅读序列：已下载章节读本地，未下载章节自动走在线阅读。
const chapters = computed(() =>
  (comic.value?.chapterInfos ?? []).slice().sort((left, right) => left.order - right.order),
)
const activeChapter = computed(() =>
  (comic.value?.chapterInfos ?? []).find((chapter) => chapter.chapterId === session.value?.chapterId),
)
const activeChapterIndex = computed(() =>
  chapters.value.findIndex((chapter) => chapter.chapterId === session.value?.chapterId),
)
const hasPreviousChapter = computed(() => activeChapterIndex.value > 0)
const hasNextChapter = computed(
  () => activeChapterIndex.value >= 0 && activeChapterIndex.value < chapters.value.length - 1,
)
const nextChapterInfo = computed(() =>
  hasNextChapter.value ? chapters.value[activeChapterIndex.value + 1] : undefined,
)
const pageCount = computed(() => pages.value.length)
const pageBackground = computed(() => {
  switch (settings.background) {
    case 'gray':
      return '#20242b'
    case 'white':
      return '#f3f4f6'
    default:
      return '#08090d'
  }
})
const imageColor = computed(() => (settings.background === 'white' ? '#172033' : '#f8fafc'))
const isDark = computed(() => {
  if (settings.theme === 'auto') {
    return systemDark.value
  }
  return settings.theme === 'dark'
})
const readerStyle = computed(() => ({
  '--reader-chrome-bg': isDark.value ? 'rgba(0, 0, 0, 0.62)' : 'rgba(255, 255, 255, 0.9)',
  '--reader-chrome-border': isDark.value ? 'rgba(255, 255, 255, 0.1)' : 'rgba(15, 23, 42, 0.12)',
  '--reader-fg': isDark.value ? 'rgba(255, 255, 255, 0.94)' : '#172033',
  '--reader-muted': isDark.value ? 'rgba(255, 255, 255, 0.5)' : 'rgba(23, 32, 51, 0.58)',
  '--reader-hover': isDark.value ? 'rgba(255, 255, 255, 0.1)' : 'rgba(23, 32, 51, 0.08)',
  '--reader-panel': isDark.value ? '#151820' : '#ffffff',
  '--reader-panel-border': isDark.value ? 'rgba(255, 255, 255, 0.1)' : 'rgba(15, 23, 42, 0.12)',
  '--reader-zone': isDark.value ? 'rgba(255, 255, 255, 0.18)' : 'rgba(15, 23, 42, 0.18)',
}))

const currentPageInfo = computed(() => pages.value[page.value - 1])
const visiblePages = computed<PageInfo[]>(() => {
  const current = currentPageInfo.value
  if (current === undefined || settings.mode === 'webtoon') {
    return current === undefined ? [] : [current]
  }
  if (!settings.doublePage || page.value === 1 || page.value >= pageCount.value) {
    return [current]
  }
  const next = pages.value[page.value]
  return next === undefined ? [current] : [current, next]
})
const stageStyle = computed(() => ({
  zoom: String(zoom.value),
  color: imageColor.value,
}))
const imageStyle = computed(() => {
  const double = visiblePages.value.length > 1
  const maxWidth = double ? '50%' : '100%'
  switch (settings.fit) {
    case 'width':
      return { width: maxWidth, height: 'auto', maxHeight: 'none', maxWidth }
    case 'height':
      return { height: '100%', width: 'auto', maxWidth: 'none', maxHeight: '100%' }
    case 'original':
      return { width: 'auto', height: 'auto', maxWidth: 'none', maxHeight: 'none' }
    default:
      return { width: 'auto', height: 'auto', maxWidth, maxHeight: '100%' }
  }
})

const { scheduleSave, persistProgress, flushProgress, markRead, markUnread, flushPendingOnUnmount } = useReaderProgress(
  {
    page,
    pages,
    progressOverride,
  },
)
const { preloadAroundPage, consumePrefetchedChapter, disposePrefetch } = useReaderPrefetch({
  settings,
  page,
  pages,
  session,
  nextChapterInfo,
})

watch(
  settings,
  () => {
    saveSettings(settings)
  },
  { deep: true },
)

watch(
  () => settings.mode,
  async (mode) => {
    if (mode === 'webtoon') {
      await nextTick()
      refreshWebtoonPageElements()
      scrollToPage(page.value)
      preloadAroundPage(true)
    } else {
      await nextTick()
      webtoonPageElements = []
      pagedScrollRef.value?.scrollTo({ top: 0 })
      preloadAroundPage(true)
    }
  },
)

watch(
  () => settings.doublePage,
  () => {
    if (settings.mode === 'paged') {
      setPage(normalizePage(page.value), { scroll: false })
    }
  },
)

watch(
  () => settings.preloadAhead,
  (value) => {
    const normalized = normalizePreloadAhead(value, DEFAULT_SETTINGS.preloadAhead)
    if (normalized !== value) {
      settings.preloadAhead = normalized
      return
    }
    if (settings.mode === 'webtoon') {
      preloadAroundPage(true)
    }
  },
)

/** 把页码限制在 1 到总页数之间。 */
function clampPage(value: number): number {
  return Math.min(Math.max(1, Math.trunc(value || 1)), Math.max(1, pageCount.value))
}

/** 按单双页模式把页码对齐到双页起始页。 */
function normalizePage(value: number): number {
  const clamped = clampPage(value)
  if (settings.mode !== 'paged' || !settings.doublePage || clamped <= 1) {
    return clamped
  }
  // 第一页单独显示；总页数为奇数时，最后一页并进上一组双页，避免重复展示。
  if (pageCount.value % 2 === 1 && clamped === pageCount.value) {
    return clamped - 1
  }
  return clamped % 2 === 1 ? clamped - 1 : clamped
}

/** 从命令抛出的 Error 或 Web API 错误对象中提取可展示文案。 */
function errorMessage(reason: unknown, fallback: string): string {
  if (reason instanceof Error) {
    return reason.message
  }
  if (typeof reason === 'object' && reason !== null && 'message' in reason) {
    const message = (reason as { message?: unknown }).message
    if (typeof message === 'string' && message !== '') {
      return message
    }
  }
  return fallback
}

/** 返回页面当前使用的图片地址，失败重试时带缓存破坏参数。 */
function pageImageUrl(item: PageInfo): string {
  return pageSources.value[item.page] ?? item.url
}

/** 给图片 URL 追加重试计数参数，绕过浏览器缓存。 */
function withRetryParameter(url: string, attempt: number): string {
  const separator = url.includes('?') ? '&' : '?'
  return `${url}${separator}_retry=${attempt}`
}

/** 单页加载失败后重试并清理错误状态。 */
function retryPage(item: PageInfo): void {
  // 当前页累计重试次数。
  const attempt = (retryCounts.get(item.page) ?? 0) + 1
  retryCounts.set(item.page, attempt)
  pageSources.value = { ...pageSources.value, [item.page]: withRetryParameter(item.url, attempt) }
  if (failedPage.value?.page === item.page) {
    failedPage.value = undefined
  }
  error.value = ''
}

/** 清空页面重试计数和失败状态。 */
function resetPageRetries(): void {
  failedPage.value = undefined
  pageSources.value = {}
  retryCounts = new Map()
}

/** 切换页码，可选滚动定位和保存进度。 */
function setPage(value: number, options: { scroll?: boolean; save?: boolean } = {}) {
  if (pageCount.value === 0) {
    return
  }
  const next = normalizePage(value)
  if (next === page.value && !options.scroll) {
    return
  }
  if (error.value.startsWith('第 ')) {
    error.value = ''
    failedPage.value = undefined
  }
  progressOverride.value = undefined
  page.value = next
  zoom.value = 1
  store.updateReaderPage(next)
  if (options.scroll !== false) {
    scrollToPage(next)
  }
  preloadAroundPage()
  if (options.save !== false) {
    scheduleSave()
  } else {
    void persistProgress()
  }
}

/** 刷新 Webtoon 模式下页面元素的引用。 */
function refreshWebtoonPageElements() {
  webtoonPageElements = Array.from(webtoonScrollRef.value?.querySelectorAll<HTMLElement>('[data-page]') ?? [])
}

/** 把指定页滚动到视口顶部。 */
function scrollToPage(target: number) {
  if (settings.mode === 'webtoon' && webtoonScrollRef.value !== undefined) {
    programmaticScroll = true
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

/** 监听 Webtoon 滚动，更新当前页并触发预取。 */
function onWebtoonScroll() {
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
      store.updateReaderPage(visiblePage)
      preloadAroundPage()
      scheduleSave()
    }
  })
}

/** 加载指定章节的页面清单、进度和图片。 */
async function loadChapter(chapterId: number, targetPage?: number) {
  const activeSession = store.readerSession
  if (activeSession === undefined) {
    return
  }
  loadController?.abort()
  const controller = new AbortController()
  loadController = controller
  const requestId = ++loadSeq
  loading.value = true
  error.value = ''
  progressOverride.value = undefined
  const cached = consumePrefetchedChapter(chapterId)
  const requestedChapter = activeSession.comic.chapterInfos.find((chapter) => chapter.chapterId === chapterId)
  const requestedLocal = isChapterLocallyReadable(requestedChapter)
  try {
    // 页面清单和阅读进度互不依赖，并发请求减少一次往返等待。
    const pageListPromise = cached
      ? Promise.resolve({ pages: cached.pages, pageCount: cached.pages.length, source: cached.source })
      : fetchChapterPages(activeSession.comic, chapterId, controller.signal)
    const [pageList, progress] = await Promise.all([
      pageListPromise,
      commands.getReadingProgress(activeSession.comic.id, chapterId).catch(() => null),
    ])
    if (requestId !== loadSeq) {
      return
    }
    if (pageList.pages.length === 0) {
      throw new Error('这一话没有可阅读的图片')
    }
    pages.value = pageList.pages
    pageSource.value = pageList.source
    failedChapterRequest = undefined
    resetPageRetries()
    webtoonPageHeights.value = {}
    const preferredPage =
      targetPage !== undefined && targetPage > 0 ? targetPage : progress?.page && progress.page > 0 ? progress.page : 1
    page.value = normalizePage(preferredPage)
    zoom.value = 1
    activeSession.chapterId = chapterId
    activeSession.page = page.value
    store.updateReaderPage(page.value)
    await nextTick()
    refreshWebtoonPageElements()
    scrollToPage(page.value)
    preloadAroundPage(true)
    if (progress === null || progress.page === 0) {
      void persistProgress()
    }
  } catch (reason) {
    if (requestId !== loadSeq || controller.signal.aborted) {
      return
    }
    failedChapterRequest = { chapterId, page: targetPage }
    const text = errorMessage(reason, '加载章节失败')
    if (requestedLocal && /不存在|没有可阅读/.test(text)) {
      // 章节来源是文件系统，用户可能在外部删掉了章节目录或 CBZ，重试不会自愈，提示回库存刷新。
      error.value = `${text}。文件可能已被移动或删除，返回本地库存刷新后再试`
    } else if (!requestedLocal && /没有可阅读/.test(text)) {
      error.value = `${text}，可能站点暂无图片或该章节暂不支持在线阅读`
    } else if (!requestedLocal) {
      error.value = `${text}，请确认 JM 登录状态与站点网络后重试`
    } else {
      error.value = text
    }
  } finally {
    if (requestId === loadSeq) {
      loading.value = false
      if (loadController === controller) {
        loadController = undefined
      }
    }
  }
}

/** 跳转到指定页并保存进度。 */
function goToPage(target: number) {
  if (target < 1) {
    void previousChapter()
    return
  }
  if (target > pageCount.value) {
    void nextChapter()
    return
  }
  setPage(target)
}

/** 翻到下一页；接近末尾时预取下一章。 */
function nextPage() {
  if (settings.mode === 'paged' && settings.doublePage) {
    const step = page.value === 1 ? 1 : 2
    goToPage(page.value + step)
    return
  }
  goToPage(page.value + 1)
}

/** 翻到上一页。 */
function previousPage() {
  if (settings.mode === 'paged' && settings.doublePage) {
    goToPage(page.value <= 2 ? 1 : page.value - 2)
    return
  }
  goToPage(page.value - 1)
}

/** 切换到上一章。 */
async function previousChapter() {
  if (!hasPreviousChapter.value) {
    return
  }
  await flushProgress()
  const target = chapters.value[activeChapterIndex.value - 1]
  await loadChapter(target.chapterId, 1)
}

/** 切换到下一章。 */
async function nextChapter() {
  if (!hasNextChapter.value) {
    return
  }
  await flushProgress()
  const target = chapters.value[activeChapterIndex.value + 1]
  await loadChapter(target.chapterId, 1)
}

/** 处理页码滑块变化。 */
function onSliderChange(value: number | number[]) {
  if (Array.isArray(value)) {
    return
  }
  setPage(value)
}

/** 切换阅读器工具栏/控制条的显示。 */
function toggleChrome() {
  settingsShowing.value = false
  chromeVisible.value = !chromeVisible.value
}

/** 在浅色、深色和跟随系统主题之间切换。 */
function toggleDayNight() {
  settings.theme = isDark.value ? 'light' : 'dark'
}

/** 系统主题变化时更新阅读器主题。 */
function onSystemThemeChange(event: MediaQueryListEvent) {
  systemDark.value = event.matches
}

/** 根据点击位置和阅读方向执行翻页或显示菜单。 */
function handleReaderTap(event: MouseEvent) {
  if (
    loading.value ||
    performance.now() < suppressTapUntil ||
    settingsShowing.value ||
    isInteractiveTarget(event.target)
  ) {
    return
  }
  if (!settings.tapZones) {
    return
  }
  const container = event.currentTarget
  if (!(container instanceof HTMLElement)) {
    return
  }
  const rect = container.getBoundingClientRect()
  if (rect.width <= 0) {
    return
  }
  // 点击位置在阅读区宽度中的比例。
  const ratio = (event.clientX - rect.left) / rect.width
  const action: ReaderTapAction = readerTapAction(ratio, settings.direction, settings.chapterTapZones)
  if (action === 'none') {
    return
  }
  if (action === 'menu') {
    toggleChrome()
    return
  }
  // 点中翻页/切章区域后自动收起菜单，避免遮挡画面。
  chromeVisible.value = false
  switch (action) {
    case 'previousChapter':
      void previousChapter()
      break
    case 'previousPage':
      previousPage()
      break
    case 'nextPage':
      nextPage()
      break
    case 'nextChapter':
      void nextChapter()
      break
  }
}

/** 判断点击目标是否是可交互控件，避免误触翻页。 */
function isInteractiveTarget(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    target.closest('button, a, input, textarea, select, [role="slider"], [contenteditable="true"]') !== null
  )
}

/** 记录触摸起点并判断是否为纵向滑动。 */
function onTouchStart(event: TouchEvent) {
  if (event.touches.length !== 1 || isInteractiveTarget(event.target)) {
    touchActive = false
    return
  }
  touchActive = true
  touchStartX = event.touches[0]?.clientX ?? 0
  touchStartY = event.touches[0]?.clientY ?? 0
}

/** 根据触摸位移执行翻页或退出全屏。 */
function onTouchEnd(event: TouchEvent) {
  if (!touchActive || event.changedTouches.length !== 1) {
    touchActive = false
    return
  }
  touchActive = false
  const end = event.changedTouches[0]
  if (end === undefined) {
    return
  }
  const dx = end.clientX - touchStartX
  const dy = end.clientY - touchStartY
  if (Math.abs(dx) > 12 || Math.abs(dy) > 12) {
    // 浏览器在 touchend 后还会补发 click；滑动翻页不能再次触发点击分区。
    suppressTapUntil = performance.now() + 400
  }
  if (settings.mode !== 'paged') {
    return
  }
  // 只处理明确水平滑动，避免和浏览器纵向滚动、返回手势冲突。
  if (Math.abs(dx) < 48 || Math.abs(dx) < Math.abs(dy) * 1.2) {
    return
  }
  const next = settings.direction === 'rtl' ? dx > 0 : dx < 0
  if (next) {
    nextPage()
  } else {
    previousPage()
  }
}

/** 清理触摸手势状态。 */
function onTouchCancel() {
  touchActive = false
}

/** 图片加载失败时切换到错误占位。 */
function onImageError(item: PageInfo): void {
  if (error.value !== '') {
    return
  }
  if (settings.mode === 'webtoon' || visiblePages.value.some((pageInfo) => pageInfo.page === item.page)) {
    failedPage.value = item
    error.value = `第 ${item.page} 页加载失败`
  }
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
function updateWebtoonPageHeight(item: PageInfo, image: HTMLImageElement): void {
  if (settings.mode !== 'webtoon' || image.naturalWidth <= 0 || image.clientWidth <= 0) {
    return
  }
  const key = currentPageRatioKey(item.page)
  if (key !== undefined && rememberPageRatio(pageRatios, key, image.naturalWidth, image.naturalHeight)) {
    schedulePageRatiosSave()
  }
  webtoonPageHeights.value[item.page] = Math.round((image.naturalHeight / image.naturalWidth) * image.clientWidth)
}

/** 重新计算 Webtoon 页面高度。 */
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
    updateWebtoonPageHeight({ page: pageNumber, url: image.currentSrc }, image)
  }
}

/** 返回 Webtoon 页面的占位尺寸样式；有缓存比例时直接按比例预留高度，减少未加载页撑开后位置漂移。 */
function webtoonPageStyle(pageNumber: number): { containIntrinsicSize?: string; aspectRatio?: string } {
  const style: { containIntrinsicSize?: string; aspectRatio?: string } = {}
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

/** 图片加载完成后更新页面高度和布局。 */
function onImageLoad(item: PageInfo, event: Event): void {
  if (failedPage.value?.page === item.page) {
    failedPage.value = undefined
    error.value = ''
  }
  if (event.currentTarget instanceof HTMLImageElement) {
    updateWebtoonPageHeight(item, event.currentTarget)
  }
}

/** 窗口尺寸变化时刷新阅读器布局。 */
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

/** 进入或退出浏览器全屏。 */
async function toggleFullscreen() {
  try {
    if (document.fullscreenElement !== null) {
      await document.exitFullscreen()
    } else {
      const target = readerRootRef.value ?? document.documentElement
      await target.requestFullscreen()
    }
  } catch {
    message.warning('当前浏览器不支持全屏，可使用浏览器自身的全屏功能')
  }
}

/** 同步全屏状态到界面。 */
function onFullscreenChange() {
  isFullscreen.value = document.fullscreenElement !== null
}

/** 判断焦点是否在输入框等可编辑元素中。 */
function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false
  }
  return ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName) || target.isContentEditable
}

/** 处理阅读器键盘快捷键。 */
function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    if (settingsShowing.value) {
      settingsShowing.value = false
      return
    }
    // Esc 在浏览器里首先用于退出全屏，不能同时把阅读器也关掉。
    if (document.fullscreenElement !== null) {
      event.preventDefault()
      void document.exitFullscreen()
      return
    }
    void closeReader()
    return
  }
  if (isEditableTarget(event.target) || event.ctrlKey || event.metaKey || event.altKey) {
    return
  }
  if ((event.key === ' ' || event.key === 'Enter') && isInteractiveTarget(event.target)) {
    return
  }
  if (
    event.target instanceof HTMLElement &&
    event.target.closest('[role="slider"], [role="combobox"], [role="listbox"]') !== null
  ) {
    return
  }
  if (event.key === 'f' || event.key === 'F') {
    event.preventDefault()
    void toggleFullscreen()
    return
  }
  if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
    event.preventDefault()
    const next = settings.direction === 'rtl' ? event.key === 'ArrowLeft' : event.key === 'ArrowRight'
    if (next) {
      nextPage()
    } else {
      previousPage()
    }
    return
  }
  if (event.key === 'ArrowDown' || event.key === 'PageDown' || event.key === ' ') {
    event.preventDefault()
    nextPage()
    return
  }
  if (event.key === 'ArrowUp' || event.key === 'PageUp') {
    event.preventDefault()
    previousPage()
  }
}

/** 关闭阅读器并保存进度。 */
async function closeReader() {
  await flushProgress()
  window.dispatchEvent(new CustomEvent('jm:reading-progress'))
  leaveReader()
}

/** 重新加载失败页，或按失败时记录的章节与页码重试切章。 */
function retry() {
  if (failedPage.value !== undefined) {
    retryPage(failedPage.value)
    return
  }
  const target = failedChapterRequest
  if (target !== undefined) {
    void loadChapter(target.chapterId, target.page)
    return
  }
  const activeSession = store.readerSession
  if (activeSession !== undefined) {
    void loadChapter(activeSession.chapterId, activeSession.page > 0 ? activeSession.page : undefined)
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onKeydown)
  window.addEventListener('pagehide', onPageHide)
  document.addEventListener('visibilitychange', onVisibilityChange)
  window.addEventListener('resize', onWindowResize)
  document.addEventListener('fullscreenchange', onFullscreenChange)
  themeMediaQuery = window.matchMedia('(prefers-color-scheme: dark)')
  themeMediaQuery.addEventListener('change', onSystemThemeChange)
  previousBodyOverflow = document.body.style.overflow
  document.body.style.overflow = 'hidden'
  await nextTick()
  readerRootRef.value?.focus()
  const activeSession = store.readerSession
  if (activeSession === undefined) {
    store.closeReader()
    return
  }
  await loadChapter(activeSession.chapterId, activeSession.page > 0 ? activeSession.page : undefined)
})

/** 页面隐藏（切后台或锁屏）时立即保存进度。 */
function onVisibilityChange() {
  if (document.visibilityState === 'hidden') {
    void flushProgress()
  }
}

/** 页面关闭或刷新时用 keepalive 尽力提交最新进度。 */
function onPageHide() {
  void flushProgress(undefined, true)
}

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown)
  window.removeEventListener('pagehide', onPageHide)
  document.removeEventListener('visibilitychange', onVisibilityChange)
  window.removeEventListener('resize', onWindowResize)
  document.removeEventListener('fullscreenchange', onFullscreenChange)
  themeMediaQuery?.removeEventListener('change', onSystemThemeChange)
  document.body.style.overflow = previousBodyOverflow
  flushPendingOnUnmount()
  if (scrollFrame !== undefined) {
    window.cancelAnimationFrame(scrollFrame)
  }
  if (resizeFrame !== undefined) {
    window.cancelAnimationFrame(resizeFrame)
  }
  if (pageRatiosSaveTimer !== undefined) {
    window.clearTimeout(pageRatiosSaveTimer)
    pageRatiosSaveTimer = undefined
    savePageRatios(pageRatios)
  }
  loadSeq += 1
  loadController?.abort()
  loadController = undefined
  disposePrefetch()
  failedChapterRequest = undefined
  webtoonPageElements = []
})
</script>

<template>
  <n-config-provider :theme="isDark ? darkTheme : null" :theme-overrides="readerThemeOverrides">
    <div
      ref="readerRootRef"
      tabindex="-1"
      class="fixed inset-0 z-[120] overflow-hidden outline-none"
      role="dialog"
      aria-modal="true"
      :aria-label="comic === undefined ? '阅读器' : `阅读 ${comic.name}`"
      :style="[readerStyle, { backgroundColor: pageBackground }]">
      <ReaderHeader
        :comic-name="comic?.name"
        :chapter-title="activeChapter?.chapterTitle"
        :page="page"
        :page-count="pageCount"
        :is-dark="isDark"
        :settings-showing="settingsShowing"
        :is-fullscreen="isFullscreen"
        :chrome-visible="chromeVisible"
        @close="closeReader"
        @toggle-day-night="toggleDayNight"
        @toggle-settings="settingsShowing = !settingsShowing"
        @toggle-fullscreen="toggleFullscreen" />

      <main
        class="absolute inset-0 touch-pan-y"
        :style="{ backgroundColor: pageBackground }"
        @click="handleReaderTap"
        @touchstart.passive="onTouchStart"
        @touchend.passive="onTouchEnd"
        @touchcancel.passive="onTouchCancel">
        <div
          v-if="settings.mode === 'paged'"
          ref="pagedScrollRef"
          class="h-full w-full overflow-auto overscroll-contain">
          <div class="flex h-full min-h-full w-full items-center justify-center p-2 md:p-4">
            <div
              class="reader-stage flex h-full w-full items-center justify-center gap-0"
              :class="{ 'flex-row-reverse': settings.direction === 'rtl' && visiblePages.length > 1 }"
              :style="stageStyle">
              <img
                v-for="item in visiblePages"
                :key="item.page"
                :src="pageImageUrl(item)"
                :alt="`第 ${item.page} 页`"
                class="block h-auto w-auto max-h-full max-w-full object-contain select-none"
                :style="imageStyle"
                :fetchpriority="item.page === page ? 'high' : 'auto'"
                draggable="false"
                decoding="async"
                @load="onImageLoad(item, $event)"
                @error="onImageError(item)" />
            </div>
          </div>
        </div>

        <div
          v-else
          ref="webtoonScrollRef"
          class="h-full w-full overflow-auto overscroll-contain"
          @scroll.passive="onWebtoonScroll">
          <div class="mx-auto flex w-full max-w-[900px] flex-col items-center px-2 py-2 md:px-4">
            <div
              v-for="item in pages"
              :key="item.page"
              :data-page="item.page"
              class="webtoon-page w-full"
              :style="webtoonPageStyle(item.page)">
              <img
                :src="pageImageUrl(item)"
                :alt="`第 ${item.page} 页`"
                class="block h-auto w-full select-none"
                :loading="item.page <= 2 || item.page === page ? 'eager' : 'lazy'"
                :fetchpriority="item.page === page ? 'high' : 'auto'"
                decoding="async"
                draggable="false"
                @load="onImageLoad(item, $event)"
                @error="onImageError(item)" />
            </div>
            <div class="h-10 w-full shrink-0" />
          </div>
        </div>

        <div v-if="loading" class="absolute inset-0 z-20 flex items-center justify-center bg-black/45 backdrop-blur-sm">
          <n-spin size="large" />
        </div>

        <div
          v-if="error !== ''"
          class="absolute inset-x-4 top-[calc(3.75rem+env(safe-area-inset-top))] z-30 mx-auto flex max-w-xl items-start gap-3 rounded-2xl border border-red-400/20 bg-[#2a1518]/95 p-3 text-red-100 shadow-2xl">
          <div class="min-w-0 flex-1 text-[12px] leading-5">{{ error }}</div>
          <button type="button" class="shrink-0 text-[11px] font-600 text-red-200 underline" @click="retry">
            {{ failedPage === undefined ? '重试本章' : '重试本页' }}
          </button>
          <button
            type="button"
            class="shrink-0 border-0 bg-transparent text-red-200/70"
            aria-label="关闭错误提示"
            @click="error = ''">
            <n-icon :size="16"><PhX /></n-icon>
          </button>
        </div>
      </main>

      <ReaderFooter
        :chrome-visible="chromeVisible"
        :page="page"
        :page-count="pageCount"
        :has-previous-chapter="hasPreviousChapter"
        :has-next-chapter="hasNextChapter"
        :chapter-title="activeChapter?.chapterTitle"
        :page-source="pageSource"
        :tap-zones="settings.tapZones"
        @previous-chapter="previousChapter"
        @previous-page="previousPage"
        @next-page="nextPage"
        @next-chapter="nextChapter"
        @change-page="onSliderChange" />

      <ReaderSettingsPanel
        :open="settingsShowing"
        :settings="settings"
        v-model:zoom="zoom"
        @close="settingsShowing = false"
        @mark-read="markRead"
        @mark-unread="markUnread" />
    </div>
  </n-config-provider>
</template>
