<script setup lang="tsx">
import { Comic, ContinueReadingItem, commands } from '../../bindings.ts'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch, watchEffect } from 'vue'
import DownloadedComicCard from './components/DownloadedComicCard.vue'
import { useStore } from '../../store.ts'
import { DropdownOption, NButton, NDropdown, NEmpty, NIcon, NInput, NPagination, NSpin, useMessage } from 'naive-ui'
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { PhCheck, PhChecks, PhMagnifyingGlass, PhX } from '@phosphor-icons/vue'
import UpdateDownloadedComicsButton from './components/UpdateDownloadedComicsButton.vue'

const store = useStore()
const message = useMessage()

const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  // touch 关掉：库默认会在触摸设备上 preventDefault 拦截手势，导致整页无法滑动。
  // 手机上用卡片复选框和工具栏的“全选本页”完成批量选择。
  features: { deselectOnBlur: true, touch: false },
  boundaries: '.downloaded-pane-selection-container',
}
const selectedIds = ref<Set<number>>(new Set())
const checkedIds = ref<Set<number>>(new Set())
const checkedCount = computed(() => checkedIds.value.size)
const loading = ref(false)
const exporting = ref(false)
const { dropdownX, dropdownY, dropdownShowing, dropdownOptions, showDropdown } = useDropdown()
const selectionAreaRef = useTemplateRef('selectionAreaRef')

const PAGE_SIZE = 20
const query = ref('')
const currentPage = ref(1)
const filteredComics = computed(() => {
  const keyword = query.value.trim().toLowerCase()
  if (keyword === '') {
    return store.downloadedComics
  }
  return store.downloadedComics.filter((comic) => {
    const haystack = [comic.name, ...comic.author, ...comic.tags].join(' ').toLowerCase()
    return haystack.includes(keyword)
  })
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

watch(query, () => {
  currentPage.value = 1
  selectedIds.value.clear()
  checkedIds.value.clear()
  selectionAreaRef.value?.selection?.clearSelection()
})

watchEffect(() => {
  if (currentPage.value > pageCount.value) {
    currentPage.value = pageCount.value
  }
})

watch(currentPage, () => {
  selectedIds.value.clear()
  checkedIds.value.clear()
  selectionAreaRef.value?.selection?.clearSelection()
})

/** 加载本地库存并清理失效选择。 */
async function loadDownloadedComics() {
  loading.value = true
  try {
    store.downloadedComics = await commands.getDownloadedComics()
  } catch (error) {
    message.error(error instanceof Error ? error.message : '读取本地库存失败')
  } finally {
    loading.value = false
  }
}

/** 加载继续阅读列表。 */
async function loadContinueReading() {
  try {
    store.continueReading = await commands.getContinueReading(8)
  } catch {
    // 继续阅读是辅助入口，失败时不影响库存列表。
  }
}

/** 查找指定漫画的继续阅读记录。 */
function continueItemFor(comicId: number): ContinueReadingItem | undefined {
  return store.continueReading.find((item) => item.comicId === comicId)
}

/** 从进度记录打开阅读器。 */
function openContinueReading(item: ContinueReadingItem) {
  const comic = store.downloadedComics.find((candidate) => candidate.id === item.comicId)
  if (comic === undefined) {
    message.warning('这本漫画已不在本地库存中')
    return
  }
  if (!store.openReader(comic, item.chapterId, item.page)) {
    message.warning('这一话尚未下载或导出')
  }
}

/** 阅读进度变化后刷新继续阅读列表。 */
function onReadingProgressChanged() {
  void loadContinueReading()
}

onMounted(() => {
  window.addEventListener('jm:reading-progress', onReadingProgressChanged)
})

onBeforeUnmount(() => {
  window.removeEventListener('jm:reading-progress', onReadingProgressChanged)
})

// 页面按需挂载；进入本地库存时刷新一次文件扫描结果
watch(
  () => store.currentTabName,
  async () => {
    if (store.currentTabName !== 'downloaded') {
      return
    }
    await Promise.all([loadDownloadedComics(), loadContinueReading()])
  },
  { immediate: true },
)

/** 从拖拽选区元素中提取漫画 ID。 */
function extractIds(elements: Element[]): number[] {
  return elements
    .map((element) => element.getAttribute('data-key'))
    .filter(Boolean)
    .map(Number)
}

/** 根据拖拽选择结果增量更新选中集合。 */
function updateSelectedIds({
  store: {
    changed: { added, removed },
  },
}: SelectionEvent) {
  extractIds(added).forEach((id) => selectedIds.value.add(id))
  extractIds(removed).forEach((id) => selectedIds.value.delete(id))
}

/** 清空拖拽选区。 */
function unselectAll({ event, selection }: SelectionEvent) {
  if (!event?.ctrlKey && !event?.metaKey) {
    selection.clearSelection()
    selectedIds.value.clear()
  }
}

/** 判断漫画是否被选中。 */
function checkboxChecked(comic: Comic): boolean {
  return checkedIds.value.has(comic.id)
}

/** 切换单本漫画的选择状态。 */
function handleCheckboxClick(comic: Comic) {
  if (checkedIds.value.has(comic.id)) {
    checkedIds.value.delete(comic.id)
  } else {
    checkedIds.value.add(comic.id)
  }
}

/** 打开库存漫画的右键菜单。 */
function handleContextMenu(comic: Comic) {
  if (selectedIds.value.has(comic.id)) {
    return
  }
  selectedIds.value.clear()
  selectedIds.value.add(comic.id)
}

// 触摸设备没有右键菜单，用工具栏按钮补齐批量选择入口。
function selectAllOnPage() {
  currentPageComics.value.forEach((comic) => {
    selectedIds.value.add(comic.id)
    checkedIds.value.add(comic.id)
  })
}

/** 清空全部选择。 */
function clearChecked() {
  checkedIds.value.clear()
  selectedIds.value.clear()
  selectionAreaRef.value?.selection?.clearSelection()
}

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
  store.currentTabName = 'progress'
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

/** 创建库存列表的右键菜单状态与渲染函数。 */
function useDropdown() {
  const dropdownX = ref(0)
  const dropdownY = ref(0)
  const dropdownShowing = ref(false)
  const dropdownOptions: DropdownOption[] = [
    {
      label: '勾选',
      key: 'check',
      icon: () => (
        <NIcon size="20">
          <PhCheck />
        </NIcon>
      ),
      props: {
        onClick: () => {
          selectedIds.value.forEach((id) => checkedIds.value.add(id))
          dropdownShowing.value = false
        },
      },
    },
    {
      label: '取消勾选',
      key: 'uncheck',
      icon: () => (
        <NIcon size="20">
          <PhX />
        </NIcon>
      ),
      props: {
        onClick: () => {
          selectedIds.value.forEach((id) => checkedIds.value.delete(id))
          dropdownShowing.value = false
        },
      },
    },
    {
      label: '全选本页',
      key: 'select-all',
      icon: () => (
        <NIcon size="20">
          <PhChecks />
        </NIcon>
      ),
      props: {
        onClick: () => {
          currentPageComics.value.forEach((comic) => {
            selectedIds.value.add(comic.id)
            checkedIds.value.add(comic.id)
          })
          dropdownShowing.value = false
        },
      },
    },
  ]

  /** 在鼠标位置打开右键菜单。 */
  async function showDropdown(e: MouseEvent) {
    e.preventDefault()
    dropdownShowing.value = false
    await nextTick()
    dropdownShowing.value = true
    dropdownX.value = e.clientX
    dropdownY.value = e.clientY
  }

  return {
    dropdownX,
    dropdownY,
    dropdownShowing,
    dropdownOptions,
    showDropdown,
  }
}
</script>

<template>
  <div v-if="store.config !== undefined" class="flex h-full flex-col">
    <div class="shrink-0 px-4 pb-2 pt-4 lg:px-6 lg:pt-5">
      <div class="flex flex-wrap items-center gap-2.5 rounded-2xl border border-[#e9edf2] bg-white p-3 shadow-sm">
        <div class="flex h-9 min-w-[220px] flex-1 items-center gap-2 rounded-xl bg-[#f8fafc] px-3">
          <span class="shrink-0 text-[11px] text-[#9aa4b2]">导出目录</span>
          <span class="truncate font-mono text-[11px] text-[#64748b]" :title="store.config.exportDir">
            {{ store.config.exportDir }}
          </span>
        </div>

        <n-input
          v-model:value="query"
          size="small"
          clearable
          placeholder="搜索标题、作者或标签"
          class="w-full sm:w-[220px]">
          <template #prefix>
            <n-icon :size="16" class="text-[#94a3b8]"><PhMagnifyingGlass /></n-icon>
          </template>
        </n-input>

        <update-downloaded-comics-button />

        <span class="text-[12px] text-[#8a94a6]">
          已选
          <span class="font-600 text-[#334155]">{{ checkedCount }}</span>
          本
        </span>
        <n-button size="small" quaternary :disabled="currentPageComics.length === 0" @click="selectAllOnPage">
          全选本页
        </n-button>
        <n-button size="small" quaternary :disabled="checkedCount === 0" @click="clearChecked">清空</n-button>
        <n-button
          type="primary"
          secondary
          size="small"
          :disabled="checkedCount === 0"
          :loading="exporting"
          @click="exportComics('cbz')">
          导出 CBZ
        </n-button>
        <n-button
          type="primary"
          secondary
          size="small"
          :disabled="checkedCount === 0"
          :loading="exporting"
          @click="exportComics('pdf')">
          导出 PDF
        </n-button>
      </div>
      <div class="mt-2 px-1 text-[11px] text-[#9aa4b2]">
        桌面可拖拽框选或右键批量选择；导出按钮只作用于当前页的勾选项。
      </div>
    </div>

    <div v-if="store.continueReading.length > 0 && query === ''" class="shrink-0 px-4 pb-3 lg:px-6">
      <div class="rounded-2xl border border-[#e9edf2] bg-white p-3 shadow-sm">
        <div class="mb-2 flex items-center justify-between">
          <div>
            <span class="text-[12px] font-700 text-[#334155]">继续阅读</span>
            <span class="ml-2 text-[10px] text-[#9aa4b2]">接着上次停下的页码</span>
          </div>
          <button
            type="button"
            class="border-0 bg-transparent text-[10px] text-[#f97316] hover:text-[#ea580c]"
            @click="store.continueReading = []">
            收起
          </button>
        </div>
        <div class="flex gap-2 overflow-x-auto pb-1">
          <button
            v-for="item in store.continueReading"
            :key="`${item.comicId}-${item.chapterId}`"
            type="button"
            class="group flex w-[230px] shrink-0 items-center gap-2.5 rounded-xl border border-[#eef2f7] bg-[#fbfcfd] p-2 text-left transition hover:border-[#fed7aa] hover:bg-[#fffaf6]"
            @click="openContinueReading(item)">
            <img
              :src="item.coverUrl"
              :alt="item.comicName"
              class="aspect-[3/4] w-12 shrink-0 rounded-lg object-cover"
              loading="lazy"
              decoding="async" />
            <div class="min-w-0 flex-1">
              <div class="truncate text-[12px] font-600 text-[#334155] group-hover:text-[#c2410c]">
                {{ item.comicName }}
              </div>
              <div class="mt-0.5 truncate text-[10px] text-[#8a94a6]">{{ item.chapterTitle }}</div>
              <div class="mt-1 text-[10px] tabular-nums text-[#b0b8c4]">
                第 {{ item.page }} / {{ item.pageCount }} 页
              </div>
            </div>
          </button>
        </div>
      </div>
    </div>

    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />

    <div class="min-h-0 flex-1 overflow-auto px-4 pb-4 lg:px-6">
      <div v-if="loading" class="flex min-h-[40vh] items-center justify-center">
        <n-spin size="medium" />
      </div>

      <div v-else-if="filteredComics.length === 0" class="flex min-h-[42vh] items-center justify-center">
        <n-empty :description="query === '' ? '本地还没有已下载的漫画' : '没有匹配的漫画'">
          <template #extra>
            <n-button v-if="query !== ''" size="small" type="primary" secondary @click="query = ''">清除搜索</n-button>
            <n-button v-else size="small" type="primary" secondary @click="store.currentTabName = 'search'">
              去搜索漫画
            </n-button>
          </template>
        </n-empty>
      </div>

      <div
        v-else
        class="downloaded-pane-selection-container grid select-none grid-cols-2 gap-3 sm:grid-cols-3 sm:gap-4 xl:grid-cols-4 2xl:grid-cols-5"
        @contextmenu="showDropdown">
        <DownloadedComicCard
          v-for="comic in currentPageComics"
          :key="comic.id"
          :data-key="comic.id"
          :class="['selectable', selectedIds.has(comic.id) ? 'selected ring-2 ring-[#7dd3fc]' : '']"
          :comic="comic"
          :continue-item="continueItemFor(comic.id)"
          :checkbox-checked="checkboxChecked"
          :handle-checkbox-click="handleCheckboxClick"
          :handle-context-menu="handleContextMenu" />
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
