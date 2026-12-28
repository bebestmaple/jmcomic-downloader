<script setup lang="tsx">
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { computed, defineComponent, nextTick, PropType, ref, watch, watchEffect, useTemplateRef } from 'vue'
import { ChapterInfo, commands, DownloadTaskState } from '../../../bindings.ts'
import { useStore } from '../../../store.ts'
import { navigateToTab } from '../../../router.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NDropdown } from 'naive-ui/es/dropdown/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NPopover } from 'naive-ui/es/popover/index'
import { NRadioButton, NRadioGroup } from 'naive-ui/es/radio/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { DropdownOption } from 'naive-ui/es/dropdown/index'
import { ChapterPaneMode } from '../ChapterPane.vue'
import { PhPalette } from '@phosphor-icons/vue'

type State = DownloadTaskState | 'Idle'

const store = useStore()
const message = useMessage()

const props = defineProps<{
  reload: () => void
}>()

const chapterPaneMode = defineModel<ChapterPaneMode>('chapterPaneMode', { required: true })

const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  // 触摸设备上不启用拖拽选区，避免拦截手势导致页面无法滑动
  features: { deselectOnBlur: true, touch: false },
  boundaries: '.chapter-export-pane-selection-container',
}

const chapterInfos = computed<ChapterInfo[]>(() => store.pickedComic?.chapterInfos ?? [])
const checkedIds = ref<Set<number>>(new Set())
const checkedCount = computed(() => checkedIds.value.size)
const selectedIds = ref<Set<number>>(new Set())
const exportingChapterIds = ref<Set<number>>(new Set())
const selectionAreaRef = useTemplateRef('selectionAreaRef')

/** 清空复选框和拖拽选区。 */
function clearCheckedAndSelected() {
  checkedIds.value.clear()
  selectedIds.value.clear()
  selectionAreaRef.value?.selection?.clearSelection()
}

watch(
  () => store.pickedComic,
  () => {
    clearCheckedAndSelected()
    exportingChapterIds.value.clear()
  },
)

watchEffect(() => {
  if (store.pickedComic === undefined) {
    return
  }

  const selectableChapterIds = new Set(
    chapterInfos.value.filter((chapter) => isChapterSelectable(chapter)).map((chapter) => chapter.chapterId),
  )

  for (const id of checkedIds.value) {
    if (!selectableChapterIds.has(id)) {
      checkedIds.value.delete(id)
    }
  }

  for (const id of selectedIds.value) {
    if (!selectableChapterIds.has(id)) {
      selectedIds.value.delete(id)
    }
  }
})

/** 从选区元素中提取章节 ID。 */
function extractIds(elements: Element[]): number[] {
  return elements
    .map((element) => element.getAttribute('data-key'))
    .filter(Boolean)
    .map(Number)
    .filter((id) => chapterInfos.value.find((chapter) => chapter.chapterId === id) !== undefined)
}

/** 清空拖拽选区。 */
function unselectAll({ event, selection }: SelectionEvent) {
  if (!event?.ctrlKey && !event?.metaKey) {
    selection.clearSelection()
    selectedIds.value.clear()
  }
}

/** 根据拖拽结果增量更新章节选择。 */
function updateSelectedIds({
  store: {
    changed: { added, removed },
  },
}: SelectionEvent) {
  extractIds(added).forEach((id) => selectedIds.value.add(id))
  extractIds(removed).forEach((id) => selectedIds.value.delete(id))
}

const dropdownX = ref<number>(0)
const dropdownY = ref<number>(0)
const dropdownShowing = ref<boolean>(false)
const dropdownOptions: DropdownOption[] = [
  {
    label: '勾选',
    key: 'check',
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
    props: {
      onClick: () => {
        selectedIds.value.forEach((id) => checkedIds.value.delete(id))
        dropdownShowing.value = false
      },
    },
  },
  {
    label: '全选',
    key: 'check-all',
    props: {
      onClick: () => {
        chapterInfos.value
          .filter((chapter) => isChapterSelectable(chapter))
          .forEach((chapter) => checkedIds.value.add(chapter.chapterId))
        dropdownShowing.value = false
      },
    },
  },
  {
    label: '取消全选',
    key: 'uncheck-all',
    props: {
      onClick: () => {
        checkedIds.value.clear()
        dropdownShowing.value = false
      },
    },
  },
]

/** 打开章节导出操作菜单。 */
async function showDropdown(e: MouseEvent) {
  e.preventDefault()
  dropdownShowing.value = false
  await nextTick()
  dropdownShowing.value = true
  dropdownX.value = e.clientX
  dropdownY.value = e.clientY
}

/** 把选中章节导出为 PDF。 */
async function exportPdf() {
  if (store.pickedComic === undefined) {
    return
  }

  const chapterIds = chapterInfos.value
    .filter((chapter) => isChapterSelectable(chapter) && checkedIds.value.has(chapter.chapterId))
    .map((chapter) => chapter.chapterId)
  if (chapterIds.length === 0) {
    return
  }

  store.progressesPaneTabName = 'export'
  navigateToTab('progress', { pane: 'export' })
  await nextTick()
  chapterIds.forEach((id) => exportingChapterIds.value.add(id))

  const result = await commands.exportPdfChapters(store.pickedComic, chapterIds)
  if (result.status === 'error') {
    message.error(result.error.message || '创建 PDF 导出任务失败')
    chapterIds.forEach((id) => exportingChapterIds.value.delete(id))
    return
  }

  clearCheckedAndSelected()
  exportingChapterIds.value.clear()
}

/** 把选中章节导出为 CBZ。 */
async function exportCbz() {
  if (store.pickedComic === undefined) {
    return
  }

  const chapterIds = chapterInfos.value
    .filter((chapter) => isChapterSelectable(chapter) && checkedIds.value.has(chapter.chapterId))
    .map((chapter) => chapter.chapterId)
  if (chapterIds.length === 0) {
    return
  }

  store.progressesPaneTabName = 'export'
  navigateToTab('progress', { pane: 'export' })
  await nextTick()
  chapterIds.forEach((id) => exportingChapterIds.value.add(id))

  const result = await commands.exportCbzChapters(store.pickedComic, chapterIds)
  if (result.status === 'error') {
    message.error(result.error.message || '创建 CBZ 导出任务失败')
    chapterIds.forEach((id) => exportingChapterIds.value.delete(id))
    return
  }

  clearCheckedAndSelected()
  exportingChapterIds.value.clear()
}

/** 返回章节当前的导出/下载状态。 */
function getChapterState(chapter: ChapterInfo): State {
  return store.progresses.get(chapter.chapterId)?.state ?? 'Idle'
}

/** 判断章节是否正在下载。 */
function isDownloadingChapter(chapter: ChapterInfo) {
  const state = getChapterState(chapter)
  return state === 'Pending' || state === 'Downloading' || state === 'Paused'
}

/** 判断章节是否已下载。 */
function isDownloadedChapter(chapter: ChapterInfo) {
  return chapter.isDownloaded === true
}

/** 判断章节是否正在导出。 */
function isExportingChapter(chapter: ChapterInfo) {
  return exportingChapterIds.value.has(chapter.chapterId)
}

/** 判断章节是否允许选择导出。 */
function isChapterSelectable(chapter: ChapterInfo) {
  return !isDownloadingChapter(chapter) && isDownloadedChapter(chapter) && !isExportingChapter(chapter)
}

const ChapterCheckbox = defineComponent({
  name: 'ChapterCheckbox',
  props: {
    chapter: {
      type: Object as PropType<ChapterInfo>,
      required: true,
    },
  },
  setup(props) {
    return () => (
      <NCheckbox
        data-key={props.chapter.chapterId}
        class={[
          'chapter-checkbox flex items-center rounded-lg border border-[#edf1f6] bg-[#fbfcfd] px-2 py-2 transition-colors',
          {
            selectable: isChapterSelectable(props.chapter),
            selected: selectedIds.value.has(props.chapter.chapterId),
            downloading: isDownloadingChapter(props.chapter),
            pdfExported: props.chapter.isPdfExported && !props.chapter.isCbzExported,
            cbzExported: props.chapter.isCbzExported && !props.chapter.isPdfExported,
            exportedBoth: props.chapter.isPdfExported && props.chapter.isCbzExported,
          },
        ]}
        checked={checkedIds.value.has(props.chapter.chapterId)}
        onUpdate:checked={(checked: boolean) => {
          if (checked) {
            checkedIds.value.add(props.chapter.chapterId)
          } else {
            checkedIds.value.delete(props.chapter.chapterId)
          }
        }}
        label={props.chapter.chapterTitle}
        disabled={!isChapterSelectable(props.chapter)}
      />
    )
  },
})
</script>

<template>
  <div v-if="store.pickedComic !== undefined" class="flex min-h-0 flex-1 flex-col">
    <div class="flex shrink-0 flex-wrap items-center gap-2 border-b border-[#eef1f5] px-3 py-3">
      <n-radio-group v-model:value="chapterPaneMode" size="small">
        <n-radio-button value="download">下载</n-radio-button>
        <n-radio-button value="export">导出</n-radio-button>
      </n-radio-group>
      <n-popover placement="bottom" trigger="hover" raw>
        <template #trigger>
          <n-icon class="cursor-help text-[#94a3b8]" size="20"><PhPalette /></n-icon>
        </template>
        <div class="flex flex-col gap-1 rounded-lg bg-white p-2 text-xs leading-5 shadow-sm">
          <div class="flex items-center gap-2">
            <span class="h-3.5 w-3.5 shrink-0 rounded border border-solid border-orange bg-orange-1" />
            <span>仅 曾导出过 PDF</span>
          </div>
          <div class="flex items-center gap-2">
            <span class="h-3.5 w-3.5 shrink-0 rounded border border-solid border-fuchsia bg-fuchsia-1" />
            <span>仅 曾导出过 CBZ</span>
          </div>
          <div class="flex items-center gap-2">
            <span class="h-3.5 w-3.5 shrink-0 rounded border border-solid border-indigo bg-indigo-2" />
            <span>曾导出过 PDF + CBZ</span>
          </div>
        </div>
      </n-popover>

      <span class="text-[12px] text-[#8a94a6]">
        已选
        <span class="font-600 text-[#334155]">{{ checkedCount }}</span>
        章
      </span>
      <span class="hidden text-[11px] text-[#b0b8c4] md:inline">仅可选择已下载完成的章节</span>

      <div class="ml-auto flex items-center gap-2">
        <n-button size="small" quaternary @click="props.reload">刷新</n-button>
        <n-button size="small" type="primary" :disabled="checkedCount === 0" @click="exportCbz">导出 CBZ</n-button>
        <n-button size="small" type="primary" :disabled="checkedCount === 0" @click="exportPdf">导出 PDF</n-button>
      </div>
    </div>

    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />

    <div
      class="chapter-export-pane-selection-container min-h-0 flex-1 select-none overflow-auto p-3"
      @contextmenu="showDropdown">
      <div class="grid w-full grid-cols-2 gap-2 md:grid-cols-3 xl:grid-cols-4">
        <ChapterCheckbox v-for="chapter in chapterInfos" :key="chapter.chapterId" :chapter="chapter" />
      </div>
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
.chapter-export-pane-selection-container {
  @apply select-none overflow-auto;
}

.chapter-export-pane-selection-container .pdfExported {
  @apply border-orange-2 bg-orange-1;
}

.chapter-export-pane-selection-container .cbzExported {
  @apply border-fuchsia-2 bg-fuchsia-1;
}

.chapter-export-pane-selection-container .exportedBoth {
  @apply border-indigo-2 bg-indigo-2;
}

.chapter-export-pane-selection-container .selected {
  @apply border-[#7dd3fc] bg-[#e0f2fe] !important;
}

.chapter-export-pane-selection-container .downloading {
  @apply border-[#ddd6fe] bg-[#f5f3ff];
}

.chapter-export-pane-selection-container :deep(.chapter-checkbox:hover) {
  @apply border-[#fed7aa] bg-[#fffaf6];
}

.chapter-export-pane-selection-container :deep(.chapter-checkbox .n-checkbox__label) {
  @apply min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[12px] text-[#475569];
}

.chapter-export-pane-selection-container :deep(.chapter-checkbox.n-checkbox-disabled .n-checkbox__label) {
  @apply text-[#94a3b8];
}
</style>
