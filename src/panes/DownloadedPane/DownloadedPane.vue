<script setup lang="tsx">
import { Comic, commands } from '../../bindings.ts'
import { computed, nextTick, ref, useTemplateRef, watch, watchEffect } from 'vue'
import DownloadedComicCard from './components/DownloadedComicCard.vue'
import { useStore } from '../../store.ts'
import { DropdownOption, NButton, NDropdown, NEmpty, NIcon, NPagination, NSpin, useMessage } from 'naive-ui'
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { PhCheck, PhChecks, PhX } from '@phosphor-icons/vue'
import UpdateDownloadedComicsButton from './components/UpdateDownloadedComicsButton.vue'

const store = useStore()
const message = useMessage()

const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  features: { deselectOnBlur: true },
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
const currentPage = ref(1)
const pageCount = computed(() => {
  if (store.downloadedComics.length === 0) {
    return 1
  }
  return Math.ceil(store.downloadedComics.length / PAGE_SIZE)
})
const currentPageComics = computed<Comic[]>(() => {
  const start = (currentPage.value - 1) * PAGE_SIZE
  return store.downloadedComics.slice(start, start + PAGE_SIZE)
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

// 页面按需挂载；进入本地库存时刷新一次文件扫描结果
watch(
  () => store.currentTabName,
  async () => {
    if (store.currentTabName !== 'downloaded') {
      return
    }
    await loadDownloadedComics()
  },
  { immediate: true },
)

function extractIds(elements: Element[]): number[] {
  return elements
    .map((element) => element.getAttribute('data-key'))
    .filter(Boolean)
    .map(Number)
}

function updateSelectedIds({
  store: {
    changed: { added, removed },
  },
}: SelectionEvent) {
  extractIds(added).forEach((id) => selectedIds.value.add(id))
  extractIds(removed).forEach((id) => selectedIds.value.delete(id))
}

function unselectAll({ event, selection }: SelectionEvent) {
  if (!event?.ctrlKey && !event?.metaKey) {
    selection.clearSelection()
    selectedIds.value.clear()
  }
}

function checkboxChecked(comic: Comic): boolean {
  return checkedIds.value.has(comic.id)
}

function handleCheckboxClick(comic: Comic) {
  if (checkedIds.value.has(comic.id)) {
    checkedIds.value.delete(comic.id)
  } else {
    checkedIds.value.add(comic.id)
  }
}

function handleContextMenu(comic: Comic) {
  if (selectedIds.value.has(comic.id)) {
    return
  }
  selectedIds.value.clear()
  selectedIds.value.add(comic.id)
}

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

        <update-downloaded-comics-button />

        <span class="text-[12px] text-[#8a94a6]">
          已选
          <span class="font-600 text-[#334155]">{{ checkedCount }}</span>
          本
        </span>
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
      <div class="mt-2 px-1 text-[11px] text-[#9aa4b2]">拖拽框选或右键批量选择，导出按钮只作用于当前页的勾选项。</div>
    </div>

    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />

    <div class="min-h-0 flex-1 overflow-auto px-4 pb-4 lg:px-6">
      <div v-if="loading" class="flex min-h-[40vh] items-center justify-center">
        <n-spin size="medium" />
      </div>

      <div v-else-if="store.downloadedComics.length === 0" class="flex min-h-[42vh] items-center justify-center">
        <n-empty description="本地还没有已下载的漫画">
          <template #extra>
            <n-button size="small" type="primary" secondary @click="store.currentTabName = 'search'">
              去搜索漫画
            </n-button>
          </template>
        </n-empty>
      </div>

      <div
        v-else
        class="downloaded-pane-selection-container grid select-none grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4"
        @contextmenu="showDropdown">
        <DownloadedComicCard
          v-for="comic in currentPageComics"
          :key="comic.id"
          :data-key="comic.id"
          :class="['selectable', selectedIds.has(comic.id) ? 'selected ring-2 ring-[#7dd3fc]' : '']"
          :comic="comic"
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
