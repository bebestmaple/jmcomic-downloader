<script setup lang="tsx">
import { Comic, ContinueReadingItem, commands, events, getDownloadedComicsSnapshot } from '../../bindings.ts'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, watchEffect } from 'vue'
import DownloadedComicCard from './components/DownloadedComicCard.vue'
import { useStore } from '../../store.ts'
import { getRouteQuery, navigateToTab, queryEnum, queryNumber, replaceTabQuery } from '../../router.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NDropdown } from 'naive-ui/es/dropdown/index'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NInput } from 'naive-ui/es/input/index'
import { NPagination } from 'naive-ui/es/pagination/index'
import { NPopconfirm } from 'naive-ui/es/popconfirm/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { SelectOption } from 'naive-ui/es/select/index'
import { SelectionArea } from '@viselect/vue'
import { PhArrowsClockwise, PhMagnifyingGlass, PhTrash } from '@phosphor-icons/vue'
import UpdateDownloadedComicsButton from './components/UpdateDownloadedComicsButton.vue'
import { DownloadedSortMode, sortDownloadedComics } from './sortComics.ts'
import { formatBytes } from '../../utils/formatBytes.ts'
import { useDownloadedSelection } from './useDownloadedSelection.ts'
import { isCheckFailed } from './updateStatus.ts'
import { useDownloadedUpdates } from './useDownloadedUpdates.ts'

const store = useStore()
const message = useMessage()

const {
  selectionOptions,
  selectedIds,
  checkedIds,
  checkedCount,
  selectionAreaRef,
  dropdownX,
  dropdownY,
  dropdownShowing,
  dropdownOptions,
  updateSelectedIds,
  unselectAll,
  checkboxChecked,
  handleCheckboxClick,
  handleContextMenu,
  selectAllOnPage,
  clearChecked,
  resetSelection,
  showDropdown,
} = useDownloadedSelection({ currentPageComics: () => currentPageComics.value })
const loading = ref(false)
// 服务端返回旧快照时按递增间隔补拉，直到后台扫描完成或超过重试上限。
const INVENTORY_STALE_RETRY_DELAYS = [400, 800, 1500, 2500, 4000]
let inventoryRequestSeq = 0
let inventoryRetryTimer: number | undefined
let inventoryRetryAttempt = 0
const exporting = ref(false)
const deletingIds = ref<Set<number>>(new Set())
const deletingBatch = ref(false)

const PAGE_SIZE = 20
const routeQuery = getRouteQuery()
const initialQuery = routeQuery.get('q') ?? ''
const initialSort = queryEnum<DownloadedSortMode>(
  routeQuery,
  'sort',
  ['recent', 'oldest', 'name-asc', 'name-desc'],
  'recent',
)
const initialFilter = queryEnum<'all' | 'updated' | 'failed'>(routeQuery, 'filter', ['all', 'updated', 'failed'], 'all')
const initialPage = Math.max(1, Math.trunc(queryNumber(routeQuery, 'page', 1)))
const query = ref(initialQuery)
const sortOptions: SelectOption[] = [
  { label: '最近下载优先', value: 'recent' },
  { label: '最早下载优先', value: 'oldest' },
  { label: '标题自然排序', value: 'name-asc' },
  { label: '标题倒序', value: 'name-desc' },
]
const currentPage = ref(initialPage)
const {
  updateStatuses,
  checking,
  checkProgress,
  updatedCount,
  failedCount,
  lastCheckedText,
  cooldownSeconds,
  cooldownText,
  checkDisabled,
  isFreshUpdate,
  loadUpdateStatuses,
  restoreCheckingState,
  startClock,
  stopClock,
  clearWatchdog,
  runUpdateCheck,
  onCheckEvent,
} = useDownloadedUpdates()
type UpdateFilter = 'all' | 'updated' | 'failed'
const sortMode = ref<DownloadedSortMode>(initialSort)
const updateFilter = ref<UpdateFilter>(initialFilter)
const filteredComics = computed(() => {
  const keyword = query.value.trim().toLowerCase()
  const base =
    updateFilter.value === 'updated'
      ? store.downloadedComics.filter(isFreshUpdate)
      : updateFilter.value === 'failed'
        ? store.downloadedComics.filter((comic) => isCheckFailed(updateStatuses.value.get(comic.id)))
        : store.downloadedComics
  const matched =
    keyword === ''
      ? base
      : base.filter((comic) => {
          const haystack = [comic.name, ...comic.author, ...comic.tags].join(' ').toLowerCase()
          return haystack.includes(keyword)
        })
  return sortDownloadedComics(matched, sortMode.value)
})
const pageCount = computed(() => {
  if (filteredComics.value.length === 0) {
    return 1
  }
  return Math.ceil(filteredComics.value.length / PAGE_SIZE)
})
const currentPageComics = computed<Comic[]>(() => {
  // 当前页第一条漫画在筛选结果中的下标。
  const start = (currentPage.value - 1) * PAGE_SIZE
  return filteredComics.value.slice(start, start + PAGE_SIZE)
})

/** 将库存筛选、排序与分页写入 URL，刷新后可恢复。 */
function syncDownloadedRoute() {
  replaceTabQuery('downloaded', {
    q: query.value.trim() === '' ? undefined : query.value.trim(),
    sort: sortMode.value === 'recent' ? undefined : sortMode.value,
    filter: updateFilter.value === 'all' ? undefined : updateFilter.value,
    page: currentPage.value > 1 ? currentPage.value : undefined,
  })
}

watch([query, sortMode, updateFilter], () => {
  currentPage.value = 1
  resetSelection()
  syncDownloadedRoute()
})

watchEffect(() => {
  if (currentPage.value > pageCount.value) {
    currentPage.value = pageCount.value
  }
})

watch(currentPage, () => {
  resetSelection()
  syncDownloadedRoute()
})

/** 取消待执行的库存旧快照补拉。 */
function clearInventoryRetryTimer() {
  if (inventoryRetryTimer !== undefined) {
    window.clearTimeout(inventoryRetryTimer)
    inventoryRetryTimer = undefined
  }
}

/** 服务端正在后台刷新时，稍后静默重拉直到拿到最新库存；慢速 NAS 上持续以 4 秒间隔补拉。 */
function scheduleInventoryRetry() {
  const delay =
    INVENTORY_STALE_RETRY_DELAYS[inventoryRetryAttempt] ??
    INVENTORY_STALE_RETRY_DELAYS[INVENTORY_STALE_RETRY_DELAYS.length - 1] ??
    4000
  inventoryRetryAttempt += 1
  clearInventoryRetryTimer()
  inventoryRetryTimer = window.setTimeout(() => {
    inventoryRetryTimer = undefined
    void loadDownloadedComics({ silent: true })
  }, delay)
}

/** 加载本地库存；已展示过列表时静默刷新，不再用全屏转圈阻塞浏览。 */
async function loadDownloadedComics(options: { silent?: boolean } = {}) {
  const isFirstLoad = !store.downloadedComicsLoaded
  if (isFirstLoad && !options.silent) {
    loading.value = true
  }
  const requestId = ++inventoryRequestSeq
  try {
    const snapshot = await getDownloadedComicsSnapshot()
    if (requestId !== inventoryRequestSeq) {
      return
    }
    // 已展示过库存时跳过旧快照，避免把刚删除的漫画或用乐观更新移除的卡片重新覆盖回来；
    // 随后补拉拿到的新快照会正常刷新列表。首次进入没有本地数据时先展示旧快照。
    if (!snapshot.stale || !store.downloadedComicsLoaded) {
      store.downloadedComics = snapshot.comics
      store.downloadedComicsLoaded = true
    }
    if (snapshot.stale) {
      scheduleInventoryRetry()
    } else {
      inventoryRetryAttempt = 0
      clearInventoryRetryTimer()
    }
  } catch (error) {
    if (!options.silent) {
      message.error(error instanceof Error ? error.message : '读取本地库存失败')
    }
  } finally {
    if (requestId === inventoryRequestSeq) {
      loading.value = false
    }
  }
}

/** 加载继续阅读列表。 */
async function loadContinueReading() {
  try {
    store.continueReading = (await commands.getContinueReading(8)).items
  } catch {
    // 继续阅读是辅助入口，失败时不影响库存列表。
  }
}

/** 查找指定漫画的继续阅读记录。 */
function continueItemFor(comicId: number): ContinueReadingItem | undefined {
  return store.continueReading.find((item) => item.comicId === comicId)
}

/** 阅读进度变化后刷新继续阅读列表。 */
function onReadingProgressChanged() {
  void loadContinueReading()
}

/** 在线阅读整章转为正式下载后，静默刷新库存与继续阅读，无需手动重进页面。 */
function onLibraryChanged() {
  void loadDownloadedComics({ silent: true })
  void loadContinueReading()
}

let unListenCheckUpdates: (() => void) | undefined

onMounted(async () => {
  window.addEventListener('jm:reading-progress', onReadingProgressChanged)
  window.addEventListener('jm:library-changed', onLibraryChanged)
  startClock()
  // 刷新页面会丢失内存状态；开始时间在 10 分钟内就认为任务仍在跑，等 End 事件收尾。
  restoreCheckingState()
  unListenCheckUpdates = await events.checkDownloadedUpdatesEvent.listen(({ payload }) => onCheckEvent(payload))
})

onBeforeUnmount(() => {
  window.removeEventListener('jm:reading-progress', onReadingProgressChanged)
  window.removeEventListener('jm:library-changed', onLibraryChanged)
  clearInventoryRetryTimer()
  inventoryRequestSeq += 1
  stopClock()
  clearWatchdog()
  unListenCheckUpdates?.()
  unListenCheckUpdates = undefined
})

// 页面按需挂载；进入本地库存时刷新一次文件扫描结果
watch(
  () => store.currentTabName,
  async () => {
    if (store.currentTabName !== 'downloaded') {
      return
    }
    await Promise.all([loadDownloadedComics(), loadContinueReading(), loadUpdateStatuses()])
  },
  { immediate: true },
)

/** 批量导出选中漫画为 CBZ 或 PDF。 */
async function exportComics(kind: 'cbz' | 'pdf') {
  if (checkedIds.value.size === 0 || exporting.value) {
    return
  }

  const comics = currentPageComics.value.filter((comic) => checkedIds.value.has(comic.id))
  if (comics.length === 0) {
    return
  }

  exporting.value = true
  store.progressesPaneTabName = 'export'
  navigateToTab('progress', { pane: 'uncompleted' })
  await nextTick()

  try {
    for (const comic of comics) {
      const result = kind === 'cbz' ? await commands.exportCbz(comic) : await commands.exportPdf(comic)
      if (result.status === 'error') {
        message.error(result.error.message || `创建 ${kind.toUpperCase()} 导出任务失败`)
        return
      }
    }
    message.success(`已创建 ${comics.length} 本漫画的 ${kind.toUpperCase()} 导出任务`)
  } finally {
    exporting.value = false
  }
}

/** 标记指定漫画正在删除，防止重复提交。 */
function setDeleting(comicId: number, deleting: boolean) {
  const next = new Set(deletingIds.value)
  if (deleting) {
    next.add(comicId)
  } else {
    next.delete(comicId)
  }
  deletingIds.value = next
}

/** 删除单本已下载漫画的本地文件，并刷新库存与书架。 */
async function deleteComic(comic: Comic) {
  if (deletingIds.value.has(comic.id)) {
    return
  }
  setDeleting(comic.id, true)
  try {
    const result = await commands.deleteDownloadedComic(comic.id)
    checkedIds.value.delete(comic.id)
    selectedIds.value.delete(comic.id)
    store.downloadedComics = store.downloadedComics.filter((item) => item.id !== comic.id)
    message.success(`已删除《${comic.name}》，释放 ${formatBytes(result.freedBytes)}`)
    await Promise.all([loadDownloadedComics(), loadContinueReading(), loadUpdateStatuses()])
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '删除漫画失败')
  } finally {
    setDeleting(comic.id, false)
  }
}

/** 批量删除勾选的漫画；逐本请求便于保留成功/失败明细，避免一个失败全部中断。 */
async function deleteCheckedComics() {
  if (checkedIds.value.size === 0 || deletingBatch.value) {
    return
  }
  const comics = store.downloadedComics.filter((comic) => checkedIds.value.has(comic.id))
  if (comics.length === 0) {
    return
  }
  deletingBatch.value = true
  let deleted = 0
  let freedBytes = 0
  let firstError = ''
  const deletedIds: number[] = []
  for (const comic of comics) {
    setDeleting(comic.id, true)
    try {
      const result = await commands.deleteDownloadedComic(comic.id)
      deleted += 1
      freedBytes += result.freedBytes
      deletedIds.push(comic.id)
      checkedIds.value.delete(comic.id)
      selectedIds.value.delete(comic.id)
    } catch (error) {
      if (firstError === '') {
        firstError = `《${comic.name}》：${(error as { message?: string })?.message ?? '删除失败'}`
      }
    } finally {
      setDeleting(comic.id, false)
    }
  }
  deletingBatch.value = false
  if (deletedIds.length > 0) {
    store.downloadedComics = store.downloadedComics.filter((item) => !deletedIds.includes(item.id))
  }
  if (deleted > 0) {
    message.success(`已删除 ${deleted} 本漫画，释放 ${formatBytes(freedBytes)}`)
  }
  if (firstError !== '') {
    message.error(`部分漫画删除失败：${firstError}`)
  }
  await Promise.all([loadDownloadedComics(), loadContinueReading(), loadUpdateStatuses()])
}
</script>

<template>
  <div v-if="store.config !== undefined" class="flex h-full flex-col">
    <div class="shrink-0 px-4 pb-2 pt-3 lg:px-6 lg:pt-4">
      <div class="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center">
        <div class="w-full shrink-0 sm:w-[260px]">
          <n-input v-model:value="query" size="small" clearable placeholder="搜索标题、作者或标签" class="w-full">
            <template #prefix>
              <n-icon :size="16" class="text-[#94a3b8]"><PhMagnifyingGlass /></n-icon>
            </template>
          </n-input>
        </div>

        <!-- 手机端排序、全选、更新库存共处一行，排序框按剩余宽度收缩，避免工具栏拆成三行。 -->
        <div class="flex min-w-0 items-center gap-2">
          <n-select
            v-model:value="sortMode"
            size="small"
            :options="sortOptions"
            class="min-w-[104px] flex-1 sm:w-[150px] sm:flex-none"
            title="最近/最早下载按漫画目录元数据文件的修改时间排序" />

          <span class="hidden shrink-0 text-[11px] text-[#8a94a6] sm:inline">共 {{ filteredComics.length }} 本</span>

          <div class="ml-auto flex shrink-0 items-center gap-1.5">
            <n-button size="small" quaternary :disabled="currentPageComics.length === 0" @click="selectAllOnPage">
              全选本页
            </n-button>
            <update-downloaded-comics-button />
          </div>
        </div>
      </div>

      <!-- 更新检查状态条：平时只占一行，检查中替换为本轮进度。 -->
      <div class="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[#8a94a6]">
        <template v-if="checking">
          <span class="flex items-center gap-1 text-[#c2410c]">
            <n-spin :size="10" />
            正在检查 {{ checkProgress?.current ?? 0 }}/{{ checkProgress?.total ?? 0 }}
          </span>
          <span v-if="checkProgress !== undefined && checkProgress.comicTitle !== ''" class="min-w-0 truncate">
            {{ checkProgress.comicTitle }}
          </span>
        </template>
        <template v-else>
          <span>已检查 {{ updateStatuses.size }} 本 · {{ lastCheckedText }}</span>
          <button
            v-if="updatedCount > 0"
            type="button"
            class="rounded-full px-2 py-0.5 transition"
            :class="
              updateFilter === 'updated' ? 'bg-[#c2410c] text-white' : 'bg-[#fff1e6] text-[#c2410c] hover:bg-[#ffe4d1]'
            "
            :title="updateFilter === 'updated' ? '点击取消筛选' : '只看有更新的漫画'"
            @click="updateFilter = updateFilter === 'updated' ? 'all' : 'updated'">
            有更新 {{ updatedCount }}
          </button>
          <button
            v-if="failedCount > 0"
            type="button"
            class="rounded-full px-2 py-0.5 transition"
            :class="
              updateFilter === 'failed' ? 'bg-[#b91c1c] text-white' : 'bg-[#fef2f2] text-[#b91c1c] hover:bg-[#fee2e2]'
            "
            :title="updateFilter === 'failed' ? '点击取消筛选' : '只看上次检查失败的漫画'"
            @click="updateFilter = updateFilter === 'failed' ? 'all' : 'failed'">
            检查失败 {{ failedCount }}
          </button>
        </template>
        <n-button
          class="ml-auto"
          size="tiny"
          quaternary
          :loading="checking"
          :disabled="checkDisabled"
          :title="cooldownSeconds > 0 ? cooldownText : '检查站点有没有新章节，只标注不自动下载'"
          @click="runUpdateCheck">
          <template #icon>
            <n-icon><PhArrowsClockwise /></n-icon>
          </template>
          检查更新
        </n-button>
      </div>

      <div
        v-if="checkedCount > 0"
        class="mt-2 flex flex-wrap items-center gap-2 rounded-xl bg-[#fff7f1] px-2.5 py-1.5 text-[11px] text-[#8a5a3b]">
        <span>
          已选
          <span class="font-700 text-[#c2410c]">{{ checkedCount }}</span>
          本
        </span>
        <n-button text size="tiny" @click="clearChecked">清空</n-button>
        <span class="h-3 w-px bg-[#fed7aa]" />
        <n-button
          type="primary"
          secondary
          size="tiny"
          :disabled="checkedCount === 0"
          :loading="exporting"
          @click="exportComics('cbz')">
          导出 CBZ
        </n-button>
        <n-button
          type="primary"
          secondary
          size="tiny"
          :disabled="checkedCount === 0"
          :loading="exporting"
          @click="exportComics('pdf')">
          导出 PDF
        </n-button>
        <n-popconfirm positive-text="删除" negative-text="取消" @positive-click="deleteCheckedComics">
          <template #trigger>
            <n-button type="error" secondary size="tiny" :disabled="checkedCount === 0" :loading="deletingBatch">
              <template #icon>
                <n-icon><PhTrash /></n-icon>
              </template>
              删除所选
            </n-button>
          </template>
          <div class="max-w-[240px] text-xs leading-5">
            删除选中的 {{ checkedCount }} 本漫画本地文件？阅读进度会同步清除，已导出的 PDF/CBZ 不受影响。
          </div>
        </n-popconfirm>
      </div>
    </div>

    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />

    <div class="min-h-0 flex-1 overflow-auto px-4 pb-4 lg:px-6">
      <div v-if="loading" class="flex min-h-[40vh] items-center justify-center">
        <n-spin size="medium" />
      </div>

      <div v-else-if="filteredComics.length === 0" class="flex min-h-[42vh] items-center justify-center">
        <n-empty
          :description="
            updateFilter === 'updated'
              ? '没有检测到更新的漫画'
              : updateFilter === 'failed'
                ? '没有检查失败的漫画'
                : query === ''
                  ? '本地还没有已下载的漫画'
                  : '没有匹配的漫画'
          ">
          <template #extra>
            <n-button v-if="query !== ''" size="small" type="primary" secondary @click="query = ''">清除搜索</n-button>
            <n-button v-else size="small" type="primary" secondary @click="navigateToTab('search')">
              去搜索漫画
            </n-button>
          </template>
        </n-empty>
      </div>

      <div
        v-else
        class="downloaded-pane-selection-container grid select-none grid-cols-2 gap-3 sm:grid-cols-3 sm:gap-4 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6"
        @contextmenu="showDropdown">
        <DownloadedComicCard
          v-for="comic in currentPageComics"
          :key="comic.id"
          :data-key="comic.id"
          :class="['selectable', selectedIds.has(comic.id) ? 'selected ring-2 ring-[#7dd3fc]' : '']"
          :comic="comic"
          :update-status="updateStatuses.get(comic.id)"
          :continue-item="continueItemFor(comic.id)"
          :checkbox-checked="checkboxChecked"
          :handle-checkbox-click="handleCheckboxClick"
          :handle-context-menu="handleContextMenu"
          :handle-delete-comic="deleteComic"
          :deleting="deletingIds.has(comic.id)" />
      </div>
    </div>

    <div v-if="pageCount > 1" class="shrink-0 border-t border-[#eef1f5] bg-white/80 px-4 py-3 backdrop-blur">
      <n-pagination
        class="justify-center"
        :page-count="pageCount"
        :page="currentPage"
        :page-slot="7"
        show-quick-jumper
        @update:page="currentPage = $event" />
    </div>

    <n-dropdown
      placement="bottom-start"
      trigger="manual"
      :x="dropdownX"
      :y="dropdownY"
      :options="dropdownOptions"
      :show="dropdownShowing"
      :on-clickoutside="() => (dropdownShowing = false)" />
  </div>
</template>

<style scoped>
.downloaded-pane-selection-container {
  @apply select-none;
}

.downloaded-pane-selection-container .selected {
  @apply border-[#7dd3fc];
}
</style>
