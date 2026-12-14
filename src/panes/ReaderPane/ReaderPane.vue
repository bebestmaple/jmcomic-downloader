<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { commands, PageInfo } from '../../bindings.ts'
import { useStore } from '../../store.ts'
import { NButton, NIcon, NSelect, NSlider, NSpin, NSwitch, useMessage } from 'naive-ui'
import { PhArrowLeft, PhArrowsOut, PhCaretLeft, PhCaretRight, PhCheckCircle, PhGearSix, PhX } from '@phosphor-icons/vue'

type ReaderMode = 'paged' | 'webtoon'
type ReaderDirection = 'ltr' | 'rtl'
type ReaderFit = 'screen' | 'width' | 'height' | 'original'
type ReaderBackground = 'black' | 'gray' | 'white'

type ReaderSettings = {
  mode: ReaderMode
  direction: ReaderDirection
  fit: ReaderFit
  doublePage: boolean
  background: ReaderBackground
}

const SETTINGS_KEY = 'jmcomic.reader.settings.v1'
const DEFAULT_SETTINGS: ReaderSettings = {
  mode: 'paged',
  direction: 'ltr',
  fit: 'screen',
  doublePage: false,
  background: 'black',
}

function loadSettings(): ReaderSettings {
  try {
    const raw = window.localStorage.getItem(SETTINGS_KEY)
    if (raw === null) {
      return { ...DEFAULT_SETTINGS }
    }
    const parsed = JSON.parse(raw) as Partial<ReaderSettings>
    return { ...DEFAULT_SETTINGS, ...parsed }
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
const webtoonScrollRef = ref<HTMLElement>()
const pagedScrollRef = ref<HTMLElement>()
const readerRootRef = ref<HTMLElement>()
const progressOverride = ref<{ page: number; completed: boolean }>()

let loadSeq = 0
let saveTimer: number | undefined
let scrollFrame: number | undefined
let programmaticScroll = false
let preloadImages: HTMLImageElement[] = []
let touchStartX = 0
let touchStartY = 0
let touchActive = false
let previousBodyOverflow = ''
let webtoonPageElements: HTMLElement[] = []

const session = computed(() => store.readerSession)
const comic = computed(() => session.value?.comic)
const chapters = computed(() =>
  (comic.value?.chapterInfos ?? [])
    .filter((chapter) => chapter.isDownloaded === true && chapter.chapterDownloadDir != null)
    .slice()
    .sort((left, right) => left.order - right.order),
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
    } else {
      await nextTick()
      webtoonPageElements = []
      pagedScrollRef.value?.scrollTo({ top: 0 })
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

function clampPage(value: number): number {
  return Math.min(Math.max(1, Math.trunc(value || 1)), Math.max(1, pageCount.value))
}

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
  }
  progressOverride.value = undefined
  page.value = next
  zoom.value = 1
  store.updateReaderPage(next)
  if (options.scroll !== false) {
    scrollToPage(next)
  }
  preloadAdjacent()
  if (options.save !== false) {
    scheduleSave()
  } else {
    void persistProgress()
  }
}

function scheduleSave() {
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer)
  }
  saveTimer = window.setTimeout(() => {
    saveTimer = undefined
    void persistProgress()
  }, 900)
}

async function persistProgress(completed?: boolean) {
  const activeSession = store.readerSession
  if (activeSession === undefined || pages.value.length === 0) {
    return
  }
  const override = progressOverride.value
  const targetPage = completed === true ? pages.value.length : (override?.page ?? page.value)
  const targetCompleted = completed ?? override?.completed ?? page.value >= pages.value.length
  try {
    await commands.saveReadingProgress(
      activeSession.comic.id,
      activeSession.chapterId,
      targetPage,
      pages.value.length,
      targetCompleted,
    )
  } catch (reason) {
    console.warn('保存阅读进度失败', reason)
  }
}

async function flushProgress(completed?: boolean) {
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer)
    saveTimer = undefined
  }
  await persistProgress(completed)
}

function refreshWebtoonPageElements() {
  webtoonPageElements = Array.from(webtoonScrollRef.value?.querySelectorAll<HTMLElement>('[data-page]') ?? [])
}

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

function preloadAdjacent() {
  for (const image of preloadImages) {
    image.src = ''
  }
  preloadImages = []
  const urls = pages.value
    .slice(Math.max(0, page.value - 2), Math.min(pages.value.length, page.value + 2))
    .map((item) => item.url)
  for (const url of urls) {
    const image = new Image()
    image.src = url
    preloadImages.push(image)
  }
}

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
      scheduleSave()
    }
  })
}

async function loadChapter(chapterId: number, targetPage?: number) {
  const activeSession = store.readerSession
  if (activeSession === undefined) {
    return
  }
  const requestId = ++loadSeq
  loading.value = true
  error.value = ''
  progressOverride.value = undefined
  pages.value = []
  try {
    // 页面清单和阅读进度互不依赖，并发请求减少一次往返等待。
    const [pageList, progress] = await Promise.all([
      commands.getReaderPages(activeSession.comic.id, chapterId),
      commands.getReadingProgress(activeSession.comic.id, chapterId).catch(() => null),
    ])
    if (requestId !== loadSeq) {
      return
    }
    if (pageList.pages.length === 0) {
      throw new Error('这一话没有可阅读的图片，可能尚未下载完成')
    }
    pages.value = pageList.pages
    const preferredPage =
      targetPage !== undefined && targetPage > 0 ? targetPage : progress?.page && progress.page > 0 ? progress.page : 1
    page.value = normalizePage(preferredPage)
    activeSession.chapterId = chapterId
    activeSession.page = page.value
    store.updateReaderPage(page.value)
    await nextTick()
    refreshWebtoonPageElements()
    scrollToPage(page.value)
    preloadAdjacent()
    if (progress === null || progress.page === 0) {
      void persistProgress()
    }
  } catch (reason) {
    if (requestId !== loadSeq) {
      return
    }
    error.value = reason instanceof Error ? reason.message : '加载章节失败'
  } finally {
    if (requestId === loadSeq) {
      loading.value = false
    }
  }
}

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

function nextPage() {
  if (settings.mode === 'paged' && settings.doublePage) {
    const step = page.value === 1 ? 1 : 2
    goToPage(page.value + step)
    return
  }
  goToPage(page.value + 1)
}

function previousPage() {
  if (settings.mode === 'paged' && settings.doublePage) {
    goToPage(page.value <= 2 ? 1 : page.value - 2)
    return
  }
  goToPage(page.value - 1)
}

async function previousChapter() {
  if (!hasPreviousChapter.value) {
    return
  }
  await flushProgress()
  const target = chapters.value[activeChapterIndex.value - 1]
  await loadChapter(target.chapterId, 1)
}

async function nextChapter() {
  if (!hasNextChapter.value) {
    return
  }
  await flushProgress()
  const target = chapters.value[activeChapterIndex.value + 1]
  await loadChapter(target.chapterId, 1)
}

async function markRead() {
  const activeSession = store.readerSession
  if (activeSession === undefined || pages.value.length === 0) {
    return
  }
  try {
    await commands.saveReadingProgress(
      activeSession.comic.id,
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

async function markUnread() {
  const activeSession = store.readerSession
  if (activeSession === undefined || pages.value.length === 0) {
    return
  }
  try {
    await commands.saveReadingProgress(activeSession.comic.id, activeSession.chapterId, 0, pages.value.length, false)
    // 保持 page=0 的未读状态，避免关闭阅读器时把当前最后一页重新写成已读。
    progressOverride.value = { page: 0, completed: false }
    message.success('已标记本话为未读')
  } catch (reason) {
    message.error(reason instanceof Error ? reason.message : '标记失败')
  }
}

function onSliderChange(value: number | number[]) {
  if (Array.isArray(value)) {
    return
  }
  setPage(value)
}

function isInteractiveTarget(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    target.closest('button, a, input, textarea, select, [role="slider"], [contenteditable="true"]') !== null
  )
}

function onTouchStart(event: TouchEvent) {
  if (settings.mode !== 'paged' || event.touches.length !== 1 || isInteractiveTarget(event.target)) {
    touchActive = false
    return
  }
  touchActive = true
  touchStartX = event.touches[0]?.clientX ?? 0
  touchStartY = event.touches[0]?.clientY ?? 0
}

function onTouchEnd(event: TouchEvent) {
  if (!touchActive || settings.mode !== 'paged' || event.changedTouches.length !== 1) {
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

function onTouchCancel() {
  touchActive = false
}

function onImageError(item: PageInfo) {
  if (error.value !== '') {
    return
  }
  if (settings.mode === 'webtoon' || visiblePages.value.some((pageInfo) => pageInfo.page === item.page)) {
    error.value = `第 ${item.page} 页加载失败`
  }
}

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

function onFullscreenChange() {
  isFullscreen.value = document.fullscreenElement !== null
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false
  }
  return ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName) || target.isContentEditable
}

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

async function closeReader() {
  await flushProgress()
  window.dispatchEvent(new CustomEvent('jm:reading-progress'))
  store.closeReader()
}

function retry() {
  const activeSession = store.readerSession
  if (activeSession !== undefined) {
    void loadChapter(activeSession.chapterId, 1)
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onKeydown)
  window.addEventListener('pagehide', onPageHide)
  document.addEventListener('fullscreenchange', onFullscreenChange)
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

function onPageHide() {
  void flushProgress()
}

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown)
  window.removeEventListener('pagehide', onPageHide)
  document.removeEventListener('fullscreenchange', onFullscreenChange)
  document.body.style.overflow = previousBodyOverflow
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer)
  }
  if (scrollFrame !== undefined) {
    window.cancelAnimationFrame(scrollFrame)
  }
  for (const image of preloadImages) {
    image.src = ''
  }
  preloadImages = []
  webtoonPageElements = []
})
</script>

<template>
  <div
    ref="readerRootRef"
    tabindex="-1"
    class="fixed inset-0 z-[120] flex flex-col bg-[#08090d] text-white outline-none"
    role="dialog"
    aria-modal="true"
    :aria-label="comic === undefined ? '阅读器' : `阅读 ${comic.name}`">
    <header
      class="flex h-14 shrink-0 items-center gap-2 border-b border-white/10 bg-black/55 px-3 backdrop-blur md:px-5">
      <button type="button" class="reader-bar-button shrink-0" aria-label="退出阅读" @click="closeReader">
        <n-icon :size="20"><PhArrowLeft /></n-icon>
      </button>

      <div class="min-w-0 flex-1">
        <div class="truncate text-[13px] font-600 leading-5 text-white/95">
          {{ activeChapter?.chapterTitle ?? '阅读' }}
        </div>
        <div class="truncate text-[10px] leading-4 text-white/45">{{ comic?.name }}</div>
      </div>

      <div class="flex shrink-0 items-center gap-1.5">
        <span class="hidden rounded-full bg-white/8 px-2 py-1 text-[10px] tabular-nums text-white/55 sm:block">
          {{ page }} / {{ pageCount || '-' }}
        </span>
        <button
          type="button"
          class="reader-bar-button"
          :class="{ 'bg-white/15': settingsShowing }"
          title="阅读设置"
          aria-label="阅读设置"
          @click="settingsShowing = !settingsShowing">
          <n-icon :size="19"><PhGearSix /></n-icon>
        </button>
        <button
          type="button"
          class="reader-bar-button hidden sm:flex"
          :class="{ 'bg-white/15': isFullscreen }"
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
      class="relative min-h-0 flex-1"
      :style="{ backgroundColor: pageBackground }"
      @touchstart.passive="onTouchStart"
      @touchend.passive="onTouchEnd"
      @touchcancel.passive="onTouchCancel">
      <div v-if="settings.mode === 'paged'" ref="pagedScrollRef" class="h-full w-full overflow-auto overscroll-contain">
        <div class="flex h-full min-h-full w-full items-center justify-center p-2 md:p-4">
          <div
            class="reader-stage flex h-full w-full items-center justify-center gap-0"
            :class="{ 'flex-row-reverse': settings.direction === 'rtl' && visiblePages.length > 1 }"
            :style="stageStyle">
            <img
              v-for="item in visiblePages"
              :key="item.page"
              :src="item.url"
              :alt="`第 ${item.page} 页`"
              class="block h-auto w-auto max-h-full max-w-full object-contain select-none"
              :style="imageStyle"
              draggable="false"
              decoding="async"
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
          <div v-for="item in pages" :key="item.page" :data-page="item.page" class="webtoon-page w-full">
            <img
              :src="item.url"
              :alt="`第 ${item.page} 页`"
              class="block h-auto w-full select-none"
              :loading="item.page <= 2 || Math.abs(item.page - page) <= 2 ? 'eager' : 'lazy'"
              decoding="async"
              draggable="false"
              @error="onImageError(item)" />
          </div>
          <div class="h-10 w-full shrink-0" />
        </div>
      </div>

      <div v-if="loading" class="absolute inset-0 flex items-center justify-center bg-black/45 backdrop-blur-sm">
        <n-spin size="large" />
      </div>

      <div
        v-if="error !== ''"
        class="absolute inset-x-4 top-4 z-10 mx-auto flex max-w-xl items-start gap-3 rounded-2xl border border-red-400/20 bg-[#2a1518]/95 p-3 text-red-100 shadow-2xl">
        <div class="min-w-0 flex-1 text-[12px] leading-5">{{ error }}</div>
        <button type="button" class="shrink-0 text-[11px] font-600 text-red-200 underline" @click="retry">重试</button>
        <button
          type="button"
          class="shrink-0 border-0 bg-transparent text-red-200/70"
          aria-label="关闭错误提示"
          @click="error = ''">
          <n-icon :size="16"><PhX /></n-icon>
        </button>
      </div>
    </main>

    <footer class="shrink-0 border-t border-white/10 bg-black/60 px-2 py-2 backdrop-blur md:px-5">
      <div class="flex items-center gap-1.5 md:gap-3">
        <button
          type="button"
          class="reader-bar-button hidden sm:flex"
          :disabled="!hasPreviousChapter"
          title="上一话"
          aria-label="上一话"
          @click="previousChapter">
          <n-icon :size="18"><PhCaretLeft /></n-icon>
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

        <span class="w-[68px] shrink-0 text-center text-[11px] tabular-nums text-white/70">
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
          class="reader-bar-button hidden sm:flex"
          :disabled="!hasNextChapter"
          title="下一话"
          aria-label="下一话"
          @click="nextChapter">
          <n-icon :size="18"><PhCaretRight /></n-icon>
        </button>
      </div>

      <div class="mt-1 flex items-center justify-between px-1 text-[10px] text-white/40">
        <span class="truncate">{{ activeChapter?.chapterTitle }}</span>
        <span class="hidden sm:block">方向键翻页 · F 全屏 · Esc 退出</span>
      </div>
    </footer>

    <div v-if="settingsShowing" class="absolute inset-0 z-30 bg-black/35" @click.self="settingsShowing = false">
      <section
        class="absolute right-2 top-16 max-h-[calc(100vh-5rem)] w-[min(92vw,330px)] overflow-y-auto overscroll-contain rounded-2xl border border-white/10 bg-[#151820] p-4 text-white shadow-2xl md:right-4">
        <div class="mb-4 flex items-center justify-between">
          <h2 class="text-[14px] font-700">阅读设置</h2>
          <button
            type="button"
            class="border-0 bg-transparent text-white/55 hover:text-white"
            aria-label="关闭设置"
            @click="settingsShowing = false">
            <n-icon :size="18"><PhX /></n-icon>
          </button>
        </div>

        <div class="space-y-3">
          <label class="block">
            <span class="mb-1 block text-[11px] text-white/55">阅读模式</span>
            <n-select v-model:value="settings.mode" size="small" :options="modeOptions" />
          </label>

          <label class="block">
            <span class="mb-1 block text-[11px] text-white/55">阅读方向</span>
            <n-select v-model:value="settings.direction" size="small" :options="directionOptions" />
          </label>

          <label class="block">
            <span class="mb-1 block text-[11px] text-white/55">缩放方式</span>
            <n-select
              v-model:value="settings.fit"
              size="small"
              :options="fitOptions"
              :disabled="settings.mode === 'webtoon'" />
          </label>

          <div class="flex items-center justify-between rounded-xl bg-white/5 px-3 py-2">
            <div>
              <div class="text-[12px] text-white/80">双页模式</div>
              <div class="mt-0.5 text-[10px] text-white/35">第一页单页，奇数尾页并入双页</div>
            </div>
            <n-switch v-model:value="settings.doublePage" size="small" :disabled="settings.mode === 'webtoon'" />
          </div>

          <div>
            <div class="mb-1 flex items-center justify-between text-[11px] text-white/55">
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
            <span class="mb-1 block text-[11px] text-white/55">背景</span>
            <div class="flex gap-2">
              <button
                v-for="option in backgroundOptions"
                :key="option.value"
                type="button"
                class="rounded-lg border px-2.5 py-1 text-[11px] transition"
                :class="
                  settings.background === option.value
                    ? 'border-[#f97316]/60 bg-[#f97316]/15 text-[#fdba74]'
                    : 'border-white/10 bg-transparent text-white/55 hover:border-white/25'
                "
                @click="settings.background = option.value">
                {{ option.label }}
              </button>
            </div>
          </div>

          <div class="grid grid-cols-2 gap-2 border-t border-white/10 pt-3">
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
</template>

<style scoped>
.reader-bar-button {
  border: 0;
  background-color: transparent;
  @apply flex h-9 w-9 cursor-pointer items-center justify-center rounded-full text-white/65 transition hover:bg-white/10 hover:text-white disabled:cursor-not-allowed disabled:opacity-30;
}

.reader-stage {
  will-change: zoom;
}

/* 长章节只在接近视口时渲染；预估高度保证跳转到已保存页码时仍有可滚动空间。 */
.webtoon-page {
  content-visibility: auto;
  contain-intrinsic-size: auto 1200px;
}
</style>
