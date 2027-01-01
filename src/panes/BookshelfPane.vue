<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { ContinueReadingItem, ContinueReadingPage, commands, type Comic } from '../bindings.ts'
import { appendContinueItems } from './bookshelfPagination.ts'
import { useStore } from '../store.ts'
import { enterReaderFromTab, navigateToTab } from '../router.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { useMessage } from 'naive-ui/es/message/index'
import { PhArrowClockwise, PhBookOpenText } from '@phosphor-icons/vue'

const store = useStore()
const message = useMessage()

/** 书架每页数量；后端单页上限 100，低配设备也不会一次渲染全部记录。 */
const PAGE_SIZE = 50

const loading = ref(false)
const loadingMore = ref(false)
let bookshelfRequestSeq = 0
const hasMore = ref(false)
const nextCursor = ref<string>()
const openingId = ref<number>()

/** 书架只展示未读完的记录，按最近阅读时间倒序。 */
const items = computed(() => store.continueReading)

/** 连续遇到被过滤的空页时最多自动再取几页，避免一次点击发出过多请求。 */
const MAX_EMPTY_PAGE_ATTEMPTS = 5

/**
 * 取一页书架数据。
 *
 * 服务端返回的 `hasMore` 基于数据库候选行，可能整页记录都因文件缺失被过滤。
 * 遇到空页但还有下一页时自动继续，最多重试固定次数。
 */
async function fetchContinuePage(cursor?: string): Promise<ContinueReadingPage> {
  let page = await commands.getContinueReading(PAGE_SIZE, cursor)
  for (
    let attempt = 0;
    attempt < MAX_EMPTY_PAGE_ATTEMPTS && page.items.length === 0 && page.hasMore && page.nextCursor !== undefined;
    attempt += 1
  ) {
    page = await commands.getContinueReading(PAGE_SIZE, page.nextCursor)
  }
  return page
}

/** 加载书架第一页。 */
async function loadBookshelf() {
  const requestId = ++bookshelfRequestSeq
  loading.value = true
  // 刷新首页时作废进行中的“加载更多”，避免旧游标响应追加到新列表。
  loadingMore.value = false
  try {
    const page = await fetchContinuePage()
    if (requestId !== bookshelfRequestSeq) {
      return
    }
    store.continueReading = page.items
    nextCursor.value = page.nextCursor
    hasMore.value = page.hasMore && page.nextCursor !== undefined
  } catch (error) {
    if (requestId === bookshelfRequestSeq) {
      message.error(error instanceof Error ? error.message : '读取书架失败')
    }
  } finally {
    if (requestId === bookshelfRequestSeq) {
      loading.value = false
    }
  }
}

/** 按游标追加下一页；游标由服务端返回，避免 offset 在进度更新后漂移。 */
async function loadMore() {
  if (loading.value || loadingMore.value || !hasMore.value || nextCursor.value === undefined) {
    return
  }
  const requestId = bookshelfRequestSeq
  loadingMore.value = true
  try {
    const page = await fetchContinuePage(nextCursor.value)
    if (requestId !== bookshelfRequestSeq) {
      return
    }
    store.continueReading = appendContinueItems(store.continueReading, page.items)
    nextCursor.value = page.nextCursor
    hasMore.value = page.hasMore && page.nextCursor !== undefined
  } catch (error) {
    if (requestId === bookshelfRequestSeq) {
      message.error(error instanceof Error ? error.message : '加载更多失败')
    }
  } finally {
    if (requestId === bookshelfRequestSeq) {
      loadingMore.value = false
    }
  }
}

/** 滚动到接近底部时自动取下一页；加载中的重复触发由 loadMore 自身拦截。 */
function onScroll(event: Event) {
  const target = event.currentTarget
  if (!(target instanceof HTMLElement)) {
    return
  }
  if (target.scrollHeight - target.scrollTop - target.clientHeight > 320) {
    return
  }
  void loadMore()
}

/** 从书架打开阅读器并续读。 */
async function openItem(item: ContinueReadingItem) {
  if (openingId.value !== undefined) {
    return
  }
  openingId.value = item.comicId
  try {
    let comic: Comic
    if (item.online) {
      // 刚浏览或阅读过的漫画已有详情缓存，且目标章节仍在其中时直接复用，省去一次上游请求。
      const cachedComic = store.comicCache.get(item.comicId)
      if (
        cachedComic !== undefined &&
        cachedComic.chapterInfos.some((chapter) => chapter.chapterId === item.chapterId)
      ) {
        comic = cachedComic
      } else {
        const result = await commands.getComic(item.comicId)
        if (result.status === 'error') {
          message.error(result.error.message || '获取在线漫画信息失败')
          return
        }
        comic = result.data
        store.cacheComic(comic)
      }
    } else {
      // 库存已经加载过时直接复用；否则只取这一本，避免冷启动时扫描整个下载目录。
      const cachedComic = store.downloadedComics.find((candidate) => candidate.id === item.comicId)
      if (cachedComic !== undefined) {
        comic = cachedComic
      } else {
        try {
          comic = await commands.getLibraryComic(item.comicId)
        } catch {
          message.warning('这本漫画已不在本地库存中')
          return
        }
      }
    }
    if (!enterReaderFromTab(comic, item.chapterId, item.page, 'bookshelf')) {
      message.warning('这一章已不存在')
      return
    }
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '打开阅读器失败')
  } finally {
    openingId.value = undefined
  }
}

/** 阅读进度变化后刷新书架。 */
function onReadingProgressChanged() {
  void loadBookshelf()
}

/** 在线阅读整章转为正式下载后刷新书架，更新在线/本地续读状态。 */
function onLibraryChanged() {
  void loadBookshelf()
}

/** 书架卡片只需要小图：本地封面交给服务端生成缩略图，在线封面直接使用 CDN 地址。 */
function coverThumbnail(url: string): string {
  return url.startsWith('/api/') ? `${url}?w=320` : url
}

/** 阅读页的大小换算成进度百分比，异常数据不显示为负数。 */
function progressPercent(item: ContinueReadingItem): string {
  if (item.pageCount <= 0) {
    return '0%'
  }
  const percent = Math.max(0, Math.min(100, Math.round((item.page / item.pageCount) * 100)))
  return `${percent}%`
}

/** 把秒级时间戳格式化成相对时间。 */
function formatUpdatedAt(updatedAt: number): string {
  const timestamp = updatedAt * 1000
  if (!Number.isFinite(timestamp)) {
    return ''
  }
  const diff = Date.now() - timestamp
  if (diff < 60_000) {
    return '刚刚'
  }
  if (diff < 3_600_000) {
    return `${Math.floor(diff / 60_000)} 分钟前`
  }
  if (diff < 86_400_000) {
    return `${Math.floor(diff / 3_600_000)} 小时前`
  }
  if (diff < 7 * 86_400_000) {
    return `${Math.floor(diff / 86_400_000)} 天前`
  }
  return new Date(timestamp).toLocaleDateString('zh-CN', { month: 'numeric', day: 'numeric' })
}

onMounted(() => {
  window.addEventListener('jm:reading-progress', onReadingProgressChanged)
  window.addEventListener('jm:library-changed', onLibraryChanged)
  void loadBookshelf()
})

onBeforeUnmount(() => {
  window.removeEventListener('jm:reading-progress', onReadingProgressChanged)
  window.removeEventListener('jm:library-changed', onLibraryChanged)
  bookshelfRequestSeq += 1
})
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="flex-1 overflow-auto px-4 pb-6 pt-4 lg:px-6 lg:pt-5" @scroll.passive="onScroll">
      <div v-if="loading" class="flex min-h-[40vh] items-center justify-center">
        <n-spin size="medium" />
      </div>

      <div v-else-if="items.length === 0" class="flex min-h-[48vh] items-center justify-center">
        <n-empty description="还没有未读完的记录">
          <template #extra>
            <n-button size="small" type="primary" secondary @click="navigateToTab('downloaded')">
              去本地库存挑一本
            </n-button>
          </template>
        </n-empty>
      </div>

      <template v-else>
        <div class="mb-3 flex items-center justify-between px-1">
          <div class="flex items-center gap-2 text-[12px] text-[#8a94a6]">
            <PhBookOpenText :size="16" class="text-[#f97316]" />
            <span v-if="hasMore">已加载 {{ items.length }} 本</span>
            <span v-else>共 {{ items.length }} 本未读完</span>
            <span class="hidden text-[11px] text-[#b0b8c4] sm:inline">按最近阅读排序</span>
          </div>
          <n-button text size="tiny" :loading="loading" :disabled="loadingMore" @click="loadBookshelf">
            <template #icon>
              <PhArrowClockwise :size="14" />
            </template>
            刷新
          </n-button>
        </div>

        <div class="grid grid-cols-2 gap-3 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          <button
            v-for="item in items"
            :key="`${item.comicId}-${item.chapterId}`"
            type="button"
            class="group overflow-hidden rounded-2xl border border-[#e9edf2] bg-white text-left shadow-[0_1px_2px_rgba(15,23,42,0.03)] transition duration-200 hover:-translate-y-0.5 hover:border-[#fed7aa] hover:shadow-[0_14px_30px_-18px_rgba(249,115,22,0.35)] disabled:cursor-wait"
            :disabled="openingId === item.comicId"
            :title="`继续阅读 ${item.comicName}：${item.chapterTitle}`"
            @click="openItem(item)">
            <div class="relative aspect-[3/4] overflow-hidden bg-[#f1f5f9]">
              <img
                :src="coverThumbnail(item.coverUrl)"
                :alt="item.comicName"
                class="h-full w-full object-cover transition duration-300 group-hover:scale-[1.03]"
                loading="lazy"
                decoding="async" />
              <div
                class="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-black/60 to-transparent" />
              <span
                class="absolute right-2 top-2 rounded-md bg-black/45 px-1.5 py-0.5 text-[10px] font-500 tabular-nums text-white/95 backdrop-blur-sm">
                {{ item.page }} / {{ item.pageCount }} 页
              </span>
              <div class="absolute inset-x-2 bottom-2">
                <div class="mb-1.5 truncate text-[10px] text-white/90">{{ item.chapterTitle }}</div>
                <div class="h-1 overflow-hidden rounded-full bg-white/30">
                  <div class="h-full rounded-full bg-[#fb923c]" :style="{ width: progressPercent(item) }" />
                </div>
              </div>
              <span
                v-if="openingId === item.comicId"
                class="absolute inset-0 flex items-center justify-center bg-black/25">
                <n-spin size="small" />
              </span>
            </div>

            <div class="p-2.5">
              <div
                class="line-clamp-2 min-h-[2.25rem] text-[12px] font-600 leading-[18px] text-[#1e293b] transition group-hover:text-[#ea580c]">
                {{ item.comicName }}
              </div>
              <div class="mt-1 flex items-center justify-between gap-2 text-[10px] text-[#9aa4b2]">
                <span class="truncate">上次读到第 {{ item.page }} 页</span>
                <span class="shrink-0">{{ formatUpdatedAt(item.updatedAt) }}</span>
              </div>
            </div>
          </button>
        </div>

        <div v-if="hasMore" class="mt-5 flex justify-center">
          <n-button size="small" secondary :loading="loadingMore" @click="loadMore">加载更多</n-button>
        </div>
      </template>
    </div>
  </div>
</template>
