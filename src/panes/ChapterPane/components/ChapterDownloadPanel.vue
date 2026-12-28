<script setup lang="tsx">
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { computed, defineComponent, nextTick, PropType, ref, watch, watchEffect, useTemplateRef } from 'vue'
import { ChapterInfo, commands, DownloadTaskState } from '../../../bindings.ts'
import { useStore } from '../../../store.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NDropdown } from 'naive-ui/es/dropdown/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NPopconfirm } from 'naive-ui/es/popconfirm/index'
import { NRadioButton, NRadioGroup } from 'naive-ui/es/radio/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { DropdownOption } from 'naive-ui/es/dropdown/index'
import { ChapterPaneMode } from '../ChapterPane.vue'
import { PhBookOpen, PhTrash } from '@phosphor-icons/vue'
import { formatBytes } from '../../../utils/formatBytes.ts'
import { isChapterLocallyReadable } from '../../../utils/chapter.ts'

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
  boundaries: '.chapter-download-pane-selection-container',
}

const chapterInfos = computed<ChapterInfo[]>(() => store.pickedComic?.chapterInfos ?? [])
const checkedIds = ref<Set<number>>(new Set())
const checkedCount = computed(() => checkedIds.value.size)
const deletingChapterIds = ref<Set<number>>(new Set())
const selectedIds = ref<Set<number>>(new Set())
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

/** 打开章节批量操作菜单。 */
async function showDropdown(e: MouseEvent) {
  e.preventDefault()
  dropdownShowing.value = false
  await nextTick()
  dropdownShowing.value = true
  dropdownX.value = e.clientX
  dropdownY.value = e.clientY
}

/** 批量下载当前选中的章节。 */
async function downloadCheckedChapters() {
  if (store.pickedComic === undefined) {
    return
  }

  const chapterIdsToDownload = chapterInfos.value
    .filter((chapter) => isChapterSelectable(chapter) && checkedIds.value.has(chapter.chapterId))
    .map((chapter) => chapter.chapterId)
  if (chapterIdsToDownload.length === 0) {
    return
  }

  store.cacheComic(store.pickedComic)
  const result = await commands.createDownloadTasks(store.pickedComic, chapterIdsToDownload)
  if (result.status === 'error') {
    message.error(result.error.message || '创建下载任务失败')
    return
  }
  message.success(`已创建 ${chapterIdsToDownload.length} 个下载任务`)
}

/** 返回章节当前的下载状态。 */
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

/** 判断章节是否允许选择下载。 */
function isChapterSelectable(chapter: ChapterInfo) {
  return !isDownloadingChapter(chapter) && !isDownloadedChapter(chapter)
}

/** 判断章节是否正在删除。 */
function isDeletingChapter(chapter: ChapterInfo) {
  return deletingChapterIds.value.has(chapter.chapterId)
}

/** 删除指定章节的本地文件，并刷新漫画详情与阅读进度。 */
async function deleteChapter(chapter: ChapterInfo) {
  if (store.pickedComic === undefined || isDeletingChapter(chapter)) {
    return
  }
  const comicId = store.pickedComic.id
  deletingChapterIds.value = new Set([...deletingChapterIds.value, chapter.chapterId])
  try {
    const result = await commands.deleteDownloadedChapter(comicId, chapter.chapterId)
    checkedIds.value.delete(chapter.chapterId)
    selectedIds.value.delete(chapter.chapterId)
    message.success(`已删除「${chapter.chapterTitle}」，释放 ${formatBytes(result.freedBytes)}`)
    window.dispatchEvent(new CustomEvent('jm:reading-progress'))
    props.reload()
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '删除章节失败')
  } finally {
    const next = new Set(deletingChapterIds.value)
    next.delete(chapter.chapterId)
    deletingChapterIds.value = next
  }
}

/** 打开章节阅读器；未下载章节会自动走在线阅读。 */
function openReader(chapter: ChapterInfo) {
  if (store.pickedComic === undefined) {
    return
  }
  store.openReader(store.pickedComic, chapter.chapterId, 0)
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
      <div
        data-key={props.chapter.chapterId}
        class={[
          'chapter-checkbox flex items-center gap-1 rounded-lg border border-[#edf1f6] bg-[#fbfcfd] px-2 py-2 transition-colors',
          {
            selectable: isChapterSelectable(props.chapter),
            selected: selectedIds.value.has(props.chapter.chapterId),
            downloaded: isDownloadedChapter(props.chapter),
            downloading: !isDownloadedChapter(props.chapter) && isDownloadingChapter(props.chapter),
            disabled: !isChapterSelectable(props.chapter),
          },
        ]}>
        <NCheckbox
          class="min-w-0 flex-1"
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
        {isChapterLocallyReadable(props.chapter) && (
          <NButton
            size="tiny"
            quaternary
            circle
            aria-label={`阅读 ${props.chapter.chapterTitle}`}
            onClick={(event: MouseEvent) => {
              event.stopPropagation()
              openReader(props.chapter)
            }}>
            {{
              icon: () => (
                <NIcon size="16">
                  <PhBookOpen />
                </NIcon>
              ),
            }}
          </NButton>
        )}
        {!isChapterLocallyReadable(props.chapter) && (
          <NButton
            class="shrink-0"
            size="tiny"
            quaternary
            type="primary"
            aria-label={`在线阅读 ${props.chapter.chapterTitle}`}
            onClick={(event: MouseEvent) => {
              event.stopPropagation()
              openReader(props.chapter)
            }}>
            在线读
          </NButton>
        )}
        {isDownloadedChapter(props.chapter) && (
          <NPopconfirm
            positiveText="删除"
            negativeText="取消"
            onPositiveClick={() => {
              void deleteChapter(props.chapter)
            }}>
            {{
              trigger: () => (
                <NButton
                  size="tiny"
                  quaternary
                  circle
                  disabled={isDeletingChapter(props.chapter)}
                  aria-label={`删除 ${props.chapter.chapterTitle} 的本地文件`}
                  onClick={(event: MouseEvent) => event.stopPropagation()}>
                  {{
                    icon: () => (
                      <NIcon size={16}>
                        <PhTrash />
                      </NIcon>
                    ),
                  }}
                </NButton>
              ),
              default: () =>
                `删除「${props.chapter.chapterTitle}」的本地文件？阅读进度同步清除，已导出文件不受影响。`,
            }}
          </NPopconfirm>
        )}
      </div>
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

      <span class="text-[12px] text-[#8a94a6]">
        已选
        <span class="font-600 text-[#334155]">{{ checkedCount }}</span>
        章
      </span>
      <span class="hidden text-[11px] text-[#b0b8c4] md:inline">拖拽或右键可批量勾选</span>

      <div class="ml-auto flex items-center gap-2">
        <n-button size="small" quaternary @click="props.reload">刷新</n-button>
        <n-button size="small" type="primary" :disabled="checkedCount === 0" @click="downloadCheckedChapters">
          下载勾选章节
        </n-button>
      </div>
    </div>

    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />

    <div
      class="chapter-download-pane-selection-container min-h-0 flex-1 select-none overflow-auto p-3"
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
.chapter-download-pane-selection-container {
  @apply select-none overflow-auto;
}

.chapter-download-pane-selection-container .selected {
  @apply border-[#7dd3fc] bg-[#e0f2fe] !important;
}

.chapter-download-pane-selection-container .downloaded {
  @apply border-[#bbf7d0] bg-[#f0fdf4];
}

.chapter-download-pane-selection-container .downloading {
  @apply border-[#ddd6fe] bg-[#f5f3ff];
}

.chapter-download-pane-selection-container :deep(.chapter-checkbox:hover) {
  @apply border-[#fed7aa] bg-[#fffaf6];
}

.chapter-download-pane-selection-container :deep(.chapter-checkbox .n-checkbox__label) {
  @apply min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-[12px] text-[#475569];
}

.chapter-download-pane-selection-container :deep(.chapter-checkbox .n-checkbox-disabled .n-checkbox__label) {
  @apply text-[#94a3b8];
}
</style>
