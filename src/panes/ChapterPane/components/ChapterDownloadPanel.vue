<script setup lang="tsx">
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { computed, defineComponent, nextTick, PropType, ref, watch, watchEffect, useTemplateRef } from 'vue'
import { ChapterInfo, ComicIntegrityReport, commands, DownloadTaskState, ReadingProgress } from '../../../bindings.ts'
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
import { PhArrowsClockwise, PhBookOpen, PhCheckCircle, PhTrash, PhWarningCircle } from '@phosphor-icons/vue'
import { enterReaderFromChapter } from '../../../router.ts'
import { formatBytes } from '../../../utils/formatBytes.ts'
import { isChapterLocallyReadable } from '../../../utils/chapter.ts'

type State = DownloadTaskState | 'Idle'

const store = useStore()
const message = useMessage()

const props = defineProps<{
  reload: () => void | Promise<void>
  chapterProgresses?: Map<number, ReadingProgress>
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
const onlyUnread = ref(false)
const integrityReport = ref<ComicIntegrityReport>()
const checkingIntegrity = ref(false)
const redownloadingIds = ref<Set<number>>(new Set())
const chapterProgressMap = computed(() => props.chapterProgresses ?? new Map<number, ReadingProgress>())
const issueByChapterId = computed(
  () => new Map((integrityReport.value?.issues ?? []).map((issue) => [issue.chapterId, issue])),
)
const filteredChapters = computed(() => {
  if (!onlyUnread.value) {
    return chapterInfos.value
  }
  return chapterInfos.value.filter((chapter) => {
    const progress = chapterProgressMap.value.get(chapter.chapterId)
    return progress === undefined || !progress.completed
  })
})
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
    onlyUnread.value = false
    integrityReport.value = undefined
    redownloadingIds.value.clear()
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
  if (!enterReaderFromChapter(store.pickedComic, chapter.chapterId, 0)) {
    message.warning('章节不存在')
  }
}

/** 返回章节卡片上的阅读进度文案。 */
function progressLabel(chapter: ChapterInfo): string {
  const progress = chapterProgressMap.value.get(chapter.chapterId)
  if (progress === undefined) {
    return ''
  }
  if (progress.completed) {
    return '已读'
  }
  if (progress.page <= 0) {
    return ''
  }
  return progress.pageCount > 0 ? `${progress.page}/${progress.pageCount} 页` : `第 ${progress.page} 页`
}

/** 返回章节进度悬浮提示。 */
function progressTitle(chapter: ChapterInfo): string {
  const progress = chapterProgressMap.value.get(chapter.chapterId)
  if (progress === undefined) {
    return ''
  }
  if (progress.completed) {
    return '已读完本章'
  }
  return progress.pageCount > 0 ? `读到第 ${progress.page} / ${progress.pageCount} 页` : `读到第 ${progress.page} 页`
}

/** 检查当前漫画本地章节文件完整性。 */
async function checkIntegrity() {
  if (store.pickedComic === undefined || checkingIntegrity.value) {
    return
  }
  checkingIntegrity.value = true
  try {
    const report = await commands.checkComicIntegrity(store.pickedComic.id)
    integrityReport.value = report
    if (report.issues.length === 0) {
      message.success(`已检查 ${report.checkedChapters} 章，未发现异常`)
    } else {
      message.warning(`已检查 ${report.checkedChapters} 章，发现 ${report.issues.length} 个异常章节`)
    }
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '检查完整性失败')
  } finally {
    checkingIntegrity.value = false
  }
}

/** 判断章节是否正在重新下载。 */
function isRedownloading(chapter: ChapterInfo): boolean {
  return redownloadingIds.value.has(chapter.chapterId)
}

/** 删除异常章节残留文件后重新创建下载任务。 */
async function redownloadChapter(chapter: ChapterInfo) {
  if (store.pickedComic === undefined || isRedownloading(chapter) || isDownloadingChapter(chapter)) {
    return
  }
  const chapterId = chapter.chapterId
  redownloadingIds.value = new Set([...redownloadingIds.value, chapterId])
  try {
    if (chapter.isDownloaded) {
      await commands.deleteDownloadedChapter(store.pickedComic.id, chapterId)
      await props.reload()
    }
    if (store.pickedComic === undefined) {
      return
    }
    store.cacheComic(store.pickedComic)
    const result = await commands.createDownloadTask(store.pickedComic, chapterId)
    if (result.status === 'error') {
      message.error(result.error.message || '创建重新下载任务失败')
      return
    }
    message.success(`已创建「${chapter.chapterTitle}」的重新下载任务`)
    if (integrityReport.value !== undefined) {
      integrityReport.value = {
        ...integrityReport.value,
        issues: integrityReport.value.issues.filter((issue) => issue.chapterId !== chapterId),
      }
    }
    await props.reload()
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '重新下载章节失败')
  } finally {
    const next = new Set(redownloadingIds.value)
    next.delete(chapterId)
    redownloadingIds.value = next
  }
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
    return () => {
      const issue = issueByChapterId.value.get(props.chapter.chapterId)
      const label = progressLabel(props.chapter)
      return (
        <div
          data-key={props.chapter.chapterId}
          class={[
            'chapter-checkbox flex flex-wrap items-center gap-1 rounded-lg border border-[#edf1f6] bg-[#fbfcfd] px-2 py-2 transition-colors',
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
          {label !== '' && (
            <span
              class="shrink-0 rounded bg-[#eff6ff] px-1 py-0.5 text-[10px] font-500 text-[#2563eb]"
              title={progressTitle(props.chapter)}>
              {label}
            </span>
          )}
          {issue !== undefined && (
            <span
              class="shrink-0 rounded bg-[#fee2e2] px-1 py-0.5 text-[10px] font-600 text-[#b91c1c]"
              title={issue.detail}>
              异常
            </span>
          )}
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
          {issue !== undefined && (
            <div class="mt-1 flex w-full flex-wrap items-center gap-1.5 rounded-md bg-[#fef2f2] px-2 py-1 text-[10px] leading-4 text-[#b91c1c]">
              <span class="min-w-0 flex-1 line-clamp-2" title={issue.detail}>
                {issue.detail}
              </span>
              <NButton
                size="tiny"
                secondary
                type="error"
                loading={isRedownloading(props.chapter)}
                disabled={isDownloadingChapter(props.chapter)}
                onClick={(event: MouseEvent) => {
                  event.stopPropagation()
                  void redownloadChapter(props.chapter)
                }}>
                重新下载
              </NButton>
            </div>
          )}
        </div>
      )
    }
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
      <n-checkbox v-model:checked="onlyUnread" size="small">只看未读完</n-checkbox>

      <div class="ml-auto flex items-center gap-2">
        <n-button size="small" quaternary :loading="checkingIntegrity" @click="checkIntegrity">
          <template #icon>
            <n-icon><PhArrowsClockwise /></n-icon>
          </template>
          检查完整性
        </n-button>
        <n-button size="small" quaternary @click="props.reload">刷新</n-button>
        <n-button size="small" type="primary" :disabled="checkedCount === 0" @click="downloadCheckedChapters">
          下载勾选章节
        </n-button>
      </div>
    </div>

    <div
      v-if="integrityReport !== undefined"
      class="mx-3 mt-3 flex shrink-0 flex-wrap items-center gap-2 rounded-xl border px-3 py-2 text-[12px]"
      :class="
        integrityReport.issues.length > 0
          ? 'border-[#fecaca] bg-[#fef2f2] text-[#b91c1c]'
          : 'border-[#bbf7d0] bg-[#f0fdf4] text-[#15803d]'
      ">
      <n-icon :size="16">
        <PhWarningCircle v-if="integrityReport.issues.length > 0" />
        <PhCheckCircle v-else />
      </n-icon>
      <span v-if="integrityReport.issues.length > 0">
        已检查 {{ integrityReport.checkedChapters }} 章，发现
        {{ integrityReport.issues.length }} 个异常章节，可在章节上直接重新下载
      </span>
      <span v-else>已检查 {{ integrityReport.checkedChapters }} 章，未发现异常</span>
      <n-button class="ml-auto" text size="tiny" @click="integrityReport = undefined">收起</n-button>
    </div>

    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />

    <div
      class="chapter-download-pane-selection-container min-h-0 flex-1 select-none overflow-auto p-3"
      @contextmenu="showDropdown">
      <div class="grid w-full grid-cols-2 gap-2 md:grid-cols-3 xl:grid-cols-4">
        <ChapterCheckbox v-for="chapter in filteredChapters" :key="chapter.chapterId" :chapter="chapter" />
        <div v-if="filteredChapters.length === 0" class="col-span-full py-8 text-center text-[12px] text-[#94a3b8]">
          当前筛选下没有章节
        </div>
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
