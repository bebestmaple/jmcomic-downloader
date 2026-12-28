<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { commands, type Comic, type PageInfo, type PageList } from '../../bindings.ts'
import { fetchChapterPages, isChapterLocallyReadable } from '../../utils/chapter.ts'
import { ReadingProgressSaveQueue, type ReadingProgressSnapshot } from './progressSaveQueue.ts'
import { useStore } from '../../store.ts'
import { darkTheme } from 'naive-ui/es/themes/dark'
import { NConfigProvider } from 'naive-ui/es/config-provider/index'
import { NButton } from 'naive-ui/es/button/index'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NInputNumber } from 'naive-ui/es/input-number/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSlider } from 'naive-ui/es/slider/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { NSwitch } from 'naive-ui/es/switch/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { GlobalThemeOverrides } from 'naive-ui/es/config-provider/index'
import { PhArrowLeft, PhArrowsOut, PhCaretLeft, PhCaretRight, PhCheckCircle, PhGearSix, PhMoon, PhSkipBack, PhSkipForward, PhSun, PhX } from '@phosphor-icons/vue'
import { readerTapAction, type ReaderTapAction } from './readerGestures.ts'
import { ImagePrefetchQueue, type PrefetchRequest } from './imagePrefetchQueue.ts'
import { buildPrefetchPages, nextChapterImageLimit, shouldPrefetchNextChapter } from './readerPrefetch.ts'
import { leaveReader } from '../../router.ts'

type ReaderMode = 'paged' | 'webtoon'
type ReaderDirection = 'ltr' | 'rtl'
type ReaderFit = 'screen' | 'width' | 'height' | 'original'
type ReaderBackground = 'black' | 'gray' | 'white'
type ReaderTheme = 'auto' | 'light' | 'dark'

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

type ReaderSettings = {
  mode: ReaderMode
  direction: ReaderDirection
  fit: ReaderFit
  doublePage: boolean
  background: ReaderBackground
  theme: ReaderTheme
  tapZones: boolean
  chapterTapZones: boolean
  /** Webtoon 当前页之后预取的页数，翻页模式使用固定的小窗口。 */
  preloadAhead: number
}

// 低配手机/平板默认少预取，避免刚打开章节就占用过多带宽和解码内存。
function recommendedPreloadAhead(): number {
  const navigatorWithMemory = navigator as Navigator & { deviceMemory?: number }
  const memory = navigatorWithMemory.deviceMemory
  const cores = navigator.hardwareConcurrency
  if ((memory !== undefined && memory <= 2) || (cores !== undefined && cores <= 2)) {
    return 4
  }
  return 8
}

const SETTINGS_KEY = 'jmcomic.reader.settings.v1'
const DEFAULT_SETTINGS: ReaderSettings = {
  mode: 'paged',
  direction: 'ltr',
  fit: 'screen',
  doublePage: false,
  background: 'black',
  theme: 'auto',
  tapZones: true,
  chapterTapZones: true,
  preloadAhead: recommendedPreloadAhead(),
}

/** 从 localStorage 读取阅读器设置，并做范围校正。 */
function loadSettings(): ReaderSettings {
  try {
    const raw = window.localStorage.getItem(SETTINGS_KEY)
    if (raw === null) {
      return { ...DEFAULT_SETTINGS }
    }
    const parsed = JSON.parse(raw) as Partial<ReaderSettings>
    const preloadAhead =
      typeof parsed.preloadAhead === 'number' && Number.isFinite(parsed.preloadAhead)
        ? Math.min(20, Math.max(0, Math.trunc(parsed.preloadAhead)))
        : DEFAULT_SETTINGS.preloadAhead
    return { ...DEFAULT_SETTINGS, ...parsed, preloadAhead }
  } catch {
    return { ...DEFAULT_SETTINGS }
  }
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
const progressOverride = ref<{ page: number; completed: boolean }>()
const failedPage = ref<PageInfo>()
const pageSources = ref<Record<number, string>>({})
const webtoonPageHeights = ref<Record<number, number>>({})
const pageSource = ref<PageList['source']>('directory')

let loadSeq = 0
let loadController: AbortController | undefined
let saveTimer: number | undefined
// 阅读进度写入串行执行，后排队的最新快照覆盖旧快照，避免慢请求晚到覆盖新进度。
// 队列同时记住最近快照：浏览器后退先清空会话再卸载组件时也能补交未落盘的进度。
let progressSaveQueue: ReadingProgressSaveQueue
let scrollFrame: number | undefined
let programmaticScroll = false
// 预取图片限制并发并按窗口取消，避免预读占满服务端上游名额拖慢当前页。
const preloadQueue = new ImagePrefetchQueue(2)
const nextChapterQueue = new ImagePrefetchQueue(1)
let preloadWindowStart = 0
let preloadWindowEnd = 0
let prefetchedChapter: { chapterId: number; pages: PageInfo[]; source: PageList['source'] } | undefined
let nextChapterPrefetch:
  | {
      chapterId: number
      controller: AbortController
      promise: Promise<{ pages: PageInfo[]; source: PageList['source'] } | null>
    }
  | undefined
let nextChapterImagesReady = false
let nextChapterPrefetchTimer: number | undefined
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
const themeOptions = [
  { label: '跟随系统', value: 'auto' },
  { label: '白天模式', value: 'light' },
  { label: '夜晚模式', value: 'dark' },
]
const fitOptions = [
  { label: '适应屏幕', value: 'screen' },
  { label: '适应宽度', value: 'width' },
  { label: '适应高度', value: 'height' },
  { label: '原始尺寸', value: 'original' },
]
const modeOptions = [
  { label: '翻页', value: 'paged' },
  { label: '纵向滚动', value: 'webtoon' },
]
const directionOptions = [
  { label: '从左到右', value: 'ltr' },
  { label: '从右到左', value: 'rtl' },
]
const backgroundOptions: Array<{ label: string; value: ReaderBackground }> = [
  { label: '深黑', value: 'black' },
  { label: '深灰', value: 'gray' },
  { label: '浅色', value: 'white' },
]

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

watch(
  settings,
  () => {
    window.localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings))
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
    if (typeof value !== 'number' || !Number.isFinite(value)) {
      settings.preloadAhead = DEFAULT_SETTINGS.preloadAhead
      return
    }
    const clamped = Math.min(20, Math.max(0, Math.trunc(value)))
    if (clamped !== value) {
      settings.preloadAhead = clamped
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

/** 保存指定章节进度，同时记录漫画名称与章节标题供书架续读。 */
function saveChapterProgress(
  targetComic: Comic,
  chapterId: number,
  targetPage: number,
  targetPageCount: number,
  targetCompleted: boolean,
  keepalive = false,
) {
  const chapterTitle = targetComic.chapterInfos.find((chapter) => chapter.chapterId === chapterId)?.chapterTitle
  return commands.saveReadingProgress(
    targetComic.id,
    chapterId,
    targetPage,
    targetPageCount,
    targetCompleted,
    targetComic.name,
    chapterTitle,
    keepalive,
  )
}

progressSaveQueue = new ReadingProgressSaveQueue((snapshot, keepalive) =>
  saveChapterProgress(
    snapshot.comic,
    snapshot.chapterId,
    snapshot.page,
    snapshot.pageCount,
    snapshot.completed,
    keepalive,
  ),
)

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

/** 采集当前会话的阅读进度快照；会话不存在时返回 undefined。 */
function captureProgressSnapshot(completed?: boolean): ReadingProgressSnapshot | undefined {
  const activeSession = store.readerSession
  if (activeSession === undefined || pages.value.length === 0) {
    return undefined
  }
  const override = progressOverride.value
  return {
    comic: activeSession.comic,
    chapterId: activeSession.chapterId,
    page: completed === true ? pages.value.length : (override?.page ?? page.value),
    pageCount: pages.value.length,
    completed: completed ?? override?.completed ?? page.value >= pages.value.length,
  }
}

/** 防抖安排一次阅读进度保存。 */
function scheduleSave() {
  const snapshot = captureProgressSnapshot()
  if (snapshot !== undefined) {
    progressSaveQueue.remember(snapshot)
  }
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer)
  }
  saveTimer = window.setTimeout(() => {
    saveTimer = undefined
    void persistProgress()
  }, 900)
}

/** 采集并排队保存当前阅读进度。 */
function persistProgress(completed?: boolean, keepalive = false): Promise<void> {
  const snapshot = captureProgressSnapshot(completed)
  if (snapshot === undefined) {
    return progressSaveQueue.whenIdle()
  }
  return progressSaveQueue.persist(snapshot, keepalive)
}

/** 立即保存进度，用于关闭阅读器、页面隐藏或刷新。 */
async function flushProgress(completed?: boolean, keepalive = false) {
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer)
    saveTimer = undefined
  }
  await persistProgress(completed, keepalive)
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
  const activeSession = store.readerSession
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
  const cached = prefetchedChapter?.chapterId === chapterId ? prefetchedChapter : undefined
  cancelNextChapterPrefetch(true)
  clearPreloads()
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
    prefetchedChapter = undefined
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

/** 把当前章节标记为已读。 */
async function markRead() {
  const activeSession = store.readerSession
  if (activeSession === undefined || pages.value.length === 0) {
    return
  }
  try {
    await flushProgress()
    await saveChapterProgress(
      activeSession.comic,
      activeSession.chapterId,
      pages.value.length,
      pages.value.length,
      true,
    )
    // 用户显式标记后，关闭阅读器时不能被“当前页自动完成”逻辑覆盖。
    progressOverride.value = { page: pages.value.length, completed: true }
    message.success('已标记本话为已读')
  } catch (reason) {
    message.error(reason instanceof Error ? reason.message : '标记失败')
  }
}

/** 把当前章节标记为未读。 */
async function markUnread() {
  const activeSession = store.readerSession
  if (activeSession === undefined || pages.value.length === 0) {
    return
  }
  try {
    await flushProgress()
    await saveChapterProgress(activeSession.comic, activeSession.chapterId, 0, pages.value.length, false)
    // 保持 page=0 的未读状态，避免关闭阅读器时把当前最后一页重新写成已读。
    progressOverride.value = { page: 0, completed: false }
    message.success('已标记本话为未读')
  } catch (reason) {
    message.error(reason instanceof Error ? reason.message : '标记失败')
  }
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
  if (loading.value || performance.now() < suppressTapUntil || settingsShowing.value || isInteractiveTarget(event.target)) {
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

/** 记录 Webtoon 页面高度，供滚动定位使用。 */
function updateWebtoonPageHeight(item: PageInfo, image: HTMLImageElement): void {
  if (settings.mode !== 'webtoon' || image.naturalWidth <= 0 || image.clientWidth <= 0) {
    return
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

/** 返回 Webtoon 页面的占位尺寸样式。 */
function webtoonPageStyle(pageNumber: number): { containIntrinsicSize?: string } {
  const height = webtoonPageHeights.value[pageNumber]
  return height === undefined ? {} : { containIntrinsicSize: `auto ${height}px` }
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
  if (saveTimer !== undefined) {
    // 浏览器后退会先清空 readerSession 再卸载组件，这里用最近快照补交防抖中的进度。
    window.clearTimeout(saveTimer)
    saveTimer = undefined
    void progressSaveQueue.flushLatest(true)
  }
  if (scrollFrame !== undefined) {
    window.cancelAnimationFrame(scrollFrame)
  }
  if (resizeFrame !== undefined) {
    window.cancelAnimationFrame(resizeFrame)
  }
  loadSeq += 1
  loadController?.abort()
  loadController = undefined
  cancelNextChapterPrefetch(true)
  clearPreloads()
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
    <header
      class="reader-chrome absolute inset-x-0 top-0 z-40 flex min-h-14 items-center gap-2 border-b px-3 pt-[env(safe-area-inset-top)] backdrop-blur transition duration-200 md:px-5"
      :class="chromeVisible ? 'translate-y-0 opacity-100' : '-translate-y-full opacity-0 pointer-events-none'">
      <button type="button" class="reader-bar-button shrink-0" aria-label="退出阅读" @click="closeReader">
        <n-icon :size="20"><PhArrowLeft /></n-icon>
      </button>

      <div class="min-w-0 flex-1">
        <div class="reader-text truncate text-[13px] font-600 leading-5">
          {{ activeChapter?.chapterTitle ?? '阅读' }}
        </div>
        <div class="reader-muted truncate text-[10px] leading-4">{{ comic?.name }}</div>
      </div>

      <div class="flex shrink-0 items-center gap-1">
        <span class="reader-chip hidden rounded-full px-2 py-1 text-[10px] tabular-nums sm:block">
          {{ page }} / {{ pageCount || '-' }}
        </span>
        <button
          type="button"
          class="reader-bar-button"
          :title="isDark ? '切换到白天模式' : '切换到夜晚模式'"
          :aria-label="isDark ? '切换到白天模式' : '切换到夜晚模式'"
          @click="toggleDayNight">
          <n-icon :size="18">
            <PhSun v-if="isDark" />
            <PhMoon v-else />
          </n-icon>
        </button>
        <button
          type="button"
          class="reader-bar-button"
          :class="{ 'reader-active': settingsShowing }"
          title="阅读设置"
          aria-label="阅读设置"
          @click="settingsShowing = !settingsShowing">
          <n-icon :size="19"><PhGearSix /></n-icon>
        </button>
        <button
          type="button"
          class="reader-bar-button reader-wide-only"
          :class="{ 'reader-active': isFullscreen }"
          title="全屏"
          aria-label="全屏"
          @click="toggleFullscreen">
          <n-icon :size="19"><PhArrowsOut /></n-icon>
        </button>
        <button type="button" class="reader-bar-button" title="关闭" aria-label="关闭" @click="closeReader">
          <n-icon :size="19"><PhX /></n-icon>
        </button>
      </div>
    </header>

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

    <footer
      class="reader-chrome absolute inset-x-0 bottom-0 z-40 border-t px-2 pt-2 pb-[calc(0.5rem+env(safe-area-inset-bottom))] backdrop-blur transition duration-200 md:px-5"
      :class="chromeVisible ? 'translate-y-0 opacity-100' : 'translate-y-full opacity-0 pointer-events-none'">
      <div class="flex items-center gap-1.5 md:gap-3">
        <button
          type="button"
          class="reader-bar-button reader-wide-only"
          :disabled="!hasPreviousChapter"
          title="上一话"
          aria-label="上一话"
          @click="previousChapter">
          <n-icon :size="18"><PhSkipBack /></n-icon>
        </button>

        <button
          type="button"
          class="reader-bar-button"
          :disabled="page <= 1"
          title="上一页"
          aria-label="上一页"
          @click="previousPage">
          <n-icon :size="18"><PhCaretLeft /></n-icon>
        </button>

        <div class="min-w-0 flex-1 px-1">
          <n-slider
            :value="page"
            :min="1"
            :max="Math.max(1, pageCount)"
            :step="1"
            :tooltip="false"
            :disabled="pageCount <= 1"
            @update:value="onSliderChange" />
        </div>

        <span class="reader-text w-[68px] shrink-0 text-center text-[11px] tabular-nums">
          {{ page }} / {{ pageCount || '-' }}
        </span>

        <button
          type="button"
          class="reader-bar-button"
          :disabled="page >= pageCount"
          title="下一页"
          aria-label="下一页"
          @click="nextPage">
          <n-icon :size="18"><PhCaretRight /></n-icon>
        </button>

        <button
          type="button"
          class="reader-bar-button reader-wide-only"
          :disabled="!hasNextChapter"
          title="下一话"
          aria-label="下一话"
          @click="nextChapter">
          <n-icon :size="18"><PhSkipForward /></n-icon>
        </button>
      </div>

      <div class="reader-muted mt-1 flex items-center justify-between px-1 text-[10px]">
        <span class="flex min-w-0 items-center gap-1.5">
          <span class="truncate">{{ activeChapter?.chapterTitle }}</span>
          <span
            v-if="pageSource === 'archive'"
            class="reader-chip shrink-0 rounded-full px-1.5 py-0.5 text-[9px]"
            title="正在直接读取 CBZ/ZIP 归档">
            归档
          </span>
          <span
            v-else-if="pageSource === 'online'"
            class="reader-chip shrink-0 rounded-full px-1.5 py-0.5 text-[9px]"
            title="正在在线阅读，已读页面会自动保存到下载目录">
            在线
          </span>
        </span>
        <span class="hidden md:block">方向键翻页 · F 全屏 · Esc 退出</span>
        <span v-if="settings.tapZones" class="sm:hidden">轻点中间唤出菜单</span>
      </div>
    </footer>

    <div v-if="settingsShowing" class="absolute inset-0 z-50 bg-black/35" @click.self="settingsShowing = false">
      <section
        class="reader-panel absolute inset-x-2 bottom-2 max-h-[72dvh] overflow-y-auto overscroll-contain rounded-2xl border p-4 shadow-2xl sm:inset-x-auto sm:right-3 sm:top-[calc(4.5rem+env(safe-area-inset-top))] sm:bottom-auto sm:w-[min(92vw,340px)] sm:max-h-[calc(100dvh-6.5rem)]">
        <div class="mb-4 flex items-center justify-between">
          <h2 class="reader-text text-[14px] font-700">阅读设置</h2>
          <button
            type="button"
            class="reader-bar-button"
            aria-label="关闭设置"
            @click="settingsShowing = false">
            <n-icon :size="18"><PhX /></n-icon>
          </button>
        </div>

        <div class="space-y-3">
          <label class="block">
            <span class="reader-muted mb-1 block text-[11px]">界面主题</span>
            <n-select v-model:value="settings.theme" size="small" :options="themeOptions" />
          </label>

          <label class="block">
            <span class="reader-muted mb-1 block text-[11px]">阅读模式</span>
            <n-select v-model:value="settings.mode" size="small" :options="modeOptions" />
          </label>

          <label class="block">
            <span class="reader-muted mb-1 block text-[11px]">阅读方向</span>
            <n-select v-model:value="settings.direction" size="small" :options="directionOptions" />
          </label>

          <label class="block">
            <span class="reader-muted mb-1 block text-[11px]">缩放方式</span>
            <n-select
              v-model:value="settings.fit"
              size="small"
              :options="fitOptions"
              :disabled="settings.mode === 'webtoon'" />
          </label>

          <div class="reader-subtle flex items-center justify-between rounded-xl px-3 py-2">
            <div>
              <div class="reader-text text-[12px]">双页模式</div>
              <div class="reader-muted mt-0.5 text-[10px]">第一页单页，奇数尾页并入双页</div>
            </div>
            <n-switch v-model:value="settings.doublePage" size="small" :disabled="settings.mode === 'webtoon'" />
          </div>

          <div class="reader-subtle flex items-center justify-between gap-3 rounded-xl px-3 py-2">
            <div>
              <div class="reader-text text-[12px]">Webtoon 预加载</div>
              <div class="reader-muted mt-0.5 text-[10px]">
                向后预取页数，0 关闭；调大可减少滚动等待，低配设备建议适当调小
              </div>
            </div>
            <n-input-number
              v-model:value="settings.preloadAhead"
              size="small"
              :min="0"
              :max="20"
              :step="1"
              class="w-24 shrink-0" />
          </div>

          <div>
            <div class="reader-muted mb-1 flex items-center justify-between text-[11px]">
              <span>页面缩放{{ settings.mode === 'webtoon' ? '（翻页模式可用）' : '' }}</span>
              <span class="tabular-nums">{{ Math.round(zoom * 100) }}%</span>
            </div>
            <div class="flex items-center gap-2">
              <n-button
                size="tiny"
                secondary
                :disabled="settings.mode === 'webtoon'"
                @click="zoom = Math.max(1, zoom - 0.1)">
                −
              </n-button>
              <n-slider
                v-model:value="zoom"
                :min="1"
                :max="3"
                :step="0.1"
                :tooltip="false"
                :disabled="settings.mode === 'webtoon'" />
              <n-button
                size="tiny"
                secondary
                :disabled="settings.mode === 'webtoon'"
                @click="zoom = Math.min(3, zoom + 0.1)">
                ＋
              </n-button>
            </div>
          </div>

          <div>
            <span class="reader-muted mb-1 block text-[11px]">背景</span>
            <div class="flex gap-2">
              <button
                v-for="option in backgroundOptions"
                :key="option.value"
                type="button"
                class="rounded-lg border px-2.5 py-1 text-[11px] transition"
                :class="
                  settings.background === option.value
                    ? 'border-[#f97316]/60 bg-[#f97316]/15 text-[#fdba74]'
                    : 'reader-border reader-muted hover:opacity-80'
                "
                @click="settings.background = option.value">
                {{ option.label }}
              </button>
            </div>
          </div>

          <div class="reader-border rounded-xl border p-3">
            <div class="flex items-center justify-between gap-3">
              <div>
                <div class="reader-text text-[12px]">点击分区</div>
                <div class="reader-muted mt-0.5 text-[10px]">
                  左侧边缘上一话 · 左区上一页 · 中间唤出菜单 · 右区下一页 · 右侧边缘下一话
                </div>
              </div>
              <n-switch v-model:value="settings.tapZones" size="small" />
            </div>
            <div class="mt-2 flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
              <div class="reader-muted text-[10px]">误触时关闭边缘切章，仍可左右翻页和点中间唤出菜单</div>
              <n-checkbox
                v-model:checked="settings.chapterTapZones"
                size="small"
                :disabled="!settings.tapZones">
                边缘切章
              </n-checkbox>
            </div>
          </div>

          <div class="reader-border grid grid-cols-2 gap-2 border-t pt-3">
            <n-button size="small" secondary @click="markRead">
              <template #icon>
                <n-icon><PhCheckCircle /></n-icon>
              </template>
              标记已读
            </n-button>
            <n-button size="small" quaternary @click="markUnread">标记未读</n-button>
          </div>
        </div>
      </section>
    </div>
  </div>
  </n-config-provider>
</template>

<style scoped>
.reader-chrome {
  background-color: var(--reader-chrome-bg);
  border-color: var(--reader-chrome-border);
  color: var(--reader-fg);
}

.reader-panel {
  background-color: var(--reader-panel);
  border-color: var(--reader-panel-border);
  color: var(--reader-fg);
}

.reader-text {
  color: var(--reader-fg);
}

.reader-muted {
  color: var(--reader-muted);
}

.reader-border {
  border-color: var(--reader-panel-border);
}

.reader-subtle {
  background-color: var(--reader-hover);
}

.reader-chip {
  background-color: var(--reader-hover);
  color: var(--reader-muted);
}

.reader-active {
  background-color: var(--reader-hover);
  color: var(--reader-fg);
}

.reader-bar-button {
  border: 0;
  background-color: transparent;
  color: var(--reader-muted);
  @apply flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-full transition disabled:cursor-not-allowed disabled:opacity-30;
}

.reader-bar-button:hover {
  background-color: var(--reader-hover);
  color: var(--reader-fg);
}

.reader-wide-only {
  display: none;
}

@media (min-width: 640px) {
  .reader-wide-only {
    display: flex;
  }
}

.reader-stage {
  will-change: zoom;
}

/* 长章节只在接近视口时渲染；预估高度保证跳转到已保存页码时仍有可滚动空间。 */
.webtoon-page {
  content-visibility: auto;
  contain-intrinsic-size: auto 1200px;
  /* 消除行内基线带来的额外高度，避免图片底部出现缝隙。 */
  font-size: 0;
  line-height: 0;
}

/*
 * 相邻页向上重叠 2px：不同 DPR（例如 125%、133%、2.625x）下图片高度取整会产生缝隙；
 * content-visibility 还会让每页独立合成，分数像素边缘抗锯齿会透出底色，1px 重叠仍可能看到发丝黑线。
 * 2px 在高分屏和分数缩放屏幕上都能覆盖取整误差与边缘抗锯齿，同时保留 content-visibility 的长章节渲染优化。
 */
.webtoon-page + .webtoon-page {
  margin-top: -2px;
}

.webtoon-page img {
  display: block;
  width: 100%;
  height: auto;
  vertical-align: top;
  margin: 0;
  padding: 0;
}
</style>
