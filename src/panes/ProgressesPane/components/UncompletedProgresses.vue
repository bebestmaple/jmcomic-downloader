<script setup lang="tsx">
import { ProgressData } from '../../../types.ts'
import { ref, watchEffect, computed, nextTick, defineComponent, PropType } from 'vue'
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { commands } from '../../../bindings.ts'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NDropdown } from 'naive-ui/es/dropdown/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NProgress } from 'naive-ui/es/progress/index'
import type { DropdownOption } from 'naive-ui/es/dropdown/index'
import type { ProgressProps } from 'naive-ui/es/progress/index'
import { useStore } from '../../../store.ts'
import {
  PhPause,
  PhChecks,
  PhTrash,
  PhCaretRight,
  PhCloudArrowDown,
  PhClock,
  PhWarningCircle,
  PhArrowClockwise,
} from '@phosphor-icons/vue'

const store = useStore()

const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  // 触摸设备上不启用拖拽选区，避免拦截手势导致页面无法滑动
  features: { deselectOnBlur: true, touch: false },
  boundaries: '.uncompleted-progresses-selection-container',
}
const selectedIds = ref<Set<number>>(new Set())
const multiSelectMode = ref(false)

const uncompletedProgresses = computed<[number, ProgressData][]>(() =>
  Array.from(store.progresses.entries())
    .filter(([, { state }]) => state !== 'Completed')
    .sort((a, b) => b[1].totalImgCount - a[1].totalImgCount),
)

watchEffect(() => {
  // 只保留未完成的章节id
  const uncompletedIds = new Set(uncompletedProgresses.value.map(([chapterId]) => chapterId))
  for (const id of selectedIds.value) {
    if (!uncompletedIds.has(id)) {
      selectedIds.value.delete(id)
    }
  }
})

/** 调用继续接口恢复暂停或失败的任务。 */
async function resumeTask(chapterId: number) {
  const result = await commands.resumeDownloadTask(chapterId)
  if (result.status === 'error') {
    console.error(result.error)
  }
}

/** 显式重试失败任务；后端恢复任务会重新进入下载流程。 */
async function retryTask(chapterId: number) {
  await resumeTask(chapterId)
}

/** 暂停进行中或排队中的任务。 */
async function pauseTask(chapterId: number) {
  const progressData = store.progresses.get(chapterId)
  if (progressData === undefined) {
    return
  }
  const { state } = progressData
  if (state === 'Completed' || state === 'Failed' || state === 'Paused') {
    return
  }
  const result = await commands.pauseDownloadTask(chapterId)
  if (result.status === 'error') {
    console.error(result.error)
  }
}

/** 删除任务并清理持久化记录。 */
async function deleteTask(chapterId: number) {
  const result = await commands.deleteDownloadTask(chapterId)
  if (result.status === 'error') {
    console.error(result.error)
  }
}

/** 批量继续选中的暂停或失败任务。 */
async function batchResume() {
  for (const chapterId of selectedIds.value) {
    const state = store.progresses.get(chapterId)?.state
    if (state === 'Paused' || state === 'Failed') {
      await resumeTask(chapterId)
    }
  }
  dropdownShowing.value = false
}

/** 批量暂停选中的进行中/排队任务。 */
async function batchPause() {
  for (const chapterId of selectedIds.value) {
    await pauseTask(chapterId)
  }
  dropdownShowing.value = false
}

/** 批量重试选中的失败任务。 */
async function batchRetry() {
  for (const chapterId of selectedIds.value) {
    if (store.progresses.get(chapterId)?.state === 'Failed') {
      await retryTask(chapterId)
    }
  }
  dropdownShowing.value = false
}

/** 批量删除选中的任务。 */
async function batchDelete() {
  for (const chapterId of Array.from(selectedIds.value)) {
    await deleteTask(chapterId)
  }
  dropdownShowing.value = false
}

/** 切换多选模式；退出时清空已选项，避免误操作残留。 */
function toggleMultiSelectMode() {
  multiSelectMode.value = !multiSelectMode.value
  if (!multiSelectMode.value) {
    selectedIds.value.clear()
  }
}

/** 多选模式下点击任务卡片切换选中状态。 */
function toggleTaskSelection(chapterId: number) {
  if (selectedIds.value.has(chapterId)) {
    selectedIds.value.delete(chapterId)
  } else {
    selectedIds.value.add(chapterId)
  }
}

/** 全选当前未完成任务。 */
function selectAllTasks() {
  for (const [chapterId] of uncompletedProgresses.value) {
    selectedIds.value.add(chapterId)
  }
  dropdownShowing.value = false
}

/** 从选区元素中提取章节 ID。 */
function extractIds(elements: Element[]): number[] {
  return elements
    .map((element) => element.getAttribute('data-key'))
    .filter(Boolean)
    .map(Number)
}

/** 根据拖拽结果增量更新任务选择。 */
function updateSelectedIds({
  store: {
    changed: { added, removed },
  },
}: SelectionEvent) {
  extractIds(added).forEach((id) => selectedIds.value.add(id))
  extractIds(removed).forEach((id) => selectedIds.value.delete(id))
}

/** 清空任务选区。 */
function unselectAll({ event, selection }: SelectionEvent) {
  if (!event?.ctrlKey && !event?.metaKey) {
    selection.clearSelection()
    selectedIds.value.clear()
  }
}

const dropdownX = ref<number>(0)
const dropdownY = ref<number>(0)
const dropdownShowing = ref<boolean>(false)
const dropdownOptions: DropdownOption[] = [
  {
    label: '全选',
    key: 'select-all',
    icon: () => (
      <NIcon size="20">
        <PhChecks />
      </NIcon>
    ),
    props: {
      onClick: selectAllTasks,
    },
  },
  {
    label: '继续',
    key: 'resume',
    icon: () => (
      <NIcon size="20">
        <PhCaretRight />
      </NIcon>
    ),
    props: {
      onClick: () => {
        void batchResume()
      },
    },
  },
  {
    label: '重试失败任务',
    key: 'retry',
    icon: () => (
      <NIcon size="20">
        <PhArrowClockwise />
      </NIcon>
    ),
    props: {
      onClick: () => {
        void batchRetry()
      },
    },
  },
  {
    label: '暂停',
    key: 'pause',
    icon: () => (
      <NIcon size="20">
        <PhPause />
      </NIcon>
    ),
    props: {
      onClick: () => {
        void batchPause()
      },
    },
  },
  {
    label: '删除',
    key: 'cancel',
    icon: () => (
      <NIcon size="20">
        <PhTrash />
      </NIcon>
    ),
    props: {
      onClick: () => {
        void batchDelete()
      },
    },
  },
]

/** 打开未完成任务的批量操作菜单。 */
async function showDropdown(e: MouseEvent) {
  e.preventDefault()
  dropdownShowing.value = false
  await nextTick()
  dropdownShowing.value = true
  dropdownX.value = e.clientX
  dropdownY.value = e.clientY
}

const UncompletedProgress = defineComponent({
  name: 'UncompletedProgress',
  props: {
    p: {
      type: Object as PropType<ProgressData>,
      required: true,
    },
    multiSelectMode: {
      type: Boolean,
      required: true,
    },
    selected: {
      type: Boolean,
      required: true,
    },
  },
  emits: ['toggle-select'],
  setup(props, { emit }) {
    const chapterId = computed(() => props.p.chapterInfo.chapterId)

    /** 双击任务时执行继续/暂停等默认操作；失败任务直接显式重试。 */
    async function onDoubleClick() {
      if (props.multiSelectMode) {
        emit('toggle-select', chapterId.value)
        return
      }
      if (props.p.state === 'Downloading' || props.p.state === 'Pending') {
        await pauseTask(chapterId.value)
      } else if (props.p.state === 'Paused') {
        await resumeTask(chapterId.value)
      } else if (props.p.state === 'Failed') {
        await retryTask(chapterId.value)
      }
    }

    /** 处理任务的右键菜单。 */
    function onContextMenu() {
      if (selectedIds.value.has(chapterId.value)) {
        return
      }
      selectedIds.value.clear()
      selectedIds.value.add(chapterId.value)
    }

    /** 点击卡片时在多选模式下切换选中，普通模式下不拦截进度操作。 */
    function onCardClick() {
      if (props.multiSelectMode) {
        emit('toggle-select', chapterId.value)
      }
    }

    const progressStatus = computed<ProgressProps['status']>(() => {
      if (props.p.state === 'Completed') {
        return 'success'
      } else if (props.p.state === 'Paused') {
        return 'warning'
      } else if (props.p.state === 'Failed') {
        return 'error'
      } else {
        return 'default'
      }
    })

    const colorClass = computed<string>(() => {
      if (props.p.state === 'Downloading') {
        return 'text-blue-500'
      } else if (props.p.state === 'Pending') {
        return 'text-gray-500'
      } else if (props.p.state === 'Paused') {
        return 'text-yellow-500'
      } else if (props.p.state === 'Failed') {
        return 'text-red-500'
      } else if (props.p.state === 'Completed') {
        return 'text-green-500'
      }

      return ''
    })

    /** 根据百分比决定显示进度条还是纯文本指示器。 */
    const ProgressContent = () => {
      if (Number.isNaN(props.p.percentage)) {
        return <div class="ml-auto">{props.p.indicator}</div>
      }

      return (
        <NProgress
          class={colorClass.value}
          status={progressStatus.value}
          percentage={props.p.percentage}
          processing={props.p.state === 'Downloading'}>
          {props.p.indicator}
        </NProgress>
      )
    }

    /** 阻止卡片点击事件冒泡到多选切换。 */
    const stopCardClick = (event: MouseEvent) => {
      event.stopPropagation()
    }

    return () => (
      <div
        class={[
          'selectable mb-2 rounded-xl border border-[#eef1f5] bg-[#fbfcfd] p-3 transition-colors',
          props.selected
            ? 'selected border-[#7dd3fc] bg-[#e0f2fe] shadow-sm'
            : 'hover:border-[#fed7aa] hover:bg-[#fffaf6]',
        ]}
        data-key={chapterId.value}
        onClick={onCardClick}
        onDblclick={onDoubleClick}
        onContextmenu={onContextMenu}>
        <div class="flex items-start gap-2">
          {props.multiSelectMode && (
            <span
              class={[
                'mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded border text-[11px] font-700',
                props.selected
                  ? 'border-[#3b82f6] bg-[#3b82f6] text-white'
                  : 'border-[#cbd5e1] bg-white text-transparent',
              ]}>
              ✓
            </span>
          )}
          <div class="min-w-0 flex-1">
            <div class="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)] gap-2">
              <div
                class="overflow-hidden text-ellipsis whitespace-nowrap text-[12px] font-600 text-[#334155]"
                title={props.p.comicName}>
                {props.p.comicName}
              </div>
              <div
                class="overflow-hidden text-ellipsis whitespace-nowrap text-[12px] text-[#64748b]"
                title={props.p.chapterInfo.chapterTitle}>
                {props.p.chapterInfo.chapterTitle}
              </div>
            </div>
            <div class={`mt-2 flex items-center ${colorClass.value}`}>
              <NIcon class={[colorClass.value, 'mr-2']} size={18}>
                {props.p.state === 'Downloading' && <PhCloudArrowDown />}
                {props.p.state === 'Pending' && <PhClock />}
                {props.p.state === 'Paused' && <PhPause />}
                {props.p.state === 'Failed' && <PhWarningCircle />}
              </NIcon>
              <ProgressContent />
            </div>
            {props.p.state === 'Failed' && props.p.errorReason !== null && props.p.errorReason !== '' && (
              <div
                class="mt-1 overflow-hidden text-ellipsis whitespace-nowrap text-[11px] text-[#b91c1c]"
                title={props.p.errorReason}>
                {props.p.errorReason}
              </div>
            )}
          </div>
        </div>
        <div class="mt-2 flex items-center justify-end gap-1.5">
          {props.p.state === 'Failed' && (
            <button
              type="button"
              class="flex items-center gap-1 rounded-lg border border-[#fecaca] bg-[#fef2f2] px-2 py-1 text-[11px] text-[#b91c1c] hover:bg-[#fee2e2]"
              title="重试失败任务"
              onClick={(event) => {
                stopCardClick(event)
                void retryTask(chapterId.value)
              }}>
              <NIcon size={14}>
                <PhArrowClockwise />
              </NIcon>
              重试
            </button>
          )}
          {props.p.state === 'Paused' && (
            <button
              type="button"
              class="flex items-center gap-1 rounded-lg border border-[#e2e8f0] bg-white px-2 py-1 text-[11px] text-[#475569] hover:bg-[#f8fafc]"
              title="继续下载任务"
              onClick={(event) => {
                stopCardClick(event)
                void resumeTask(chapterId.value)
              }}>
              <NIcon size={14}>
                <PhCaretRight />
              </NIcon>
              继续
            </button>
          )}
          {(props.p.state === 'Downloading' || props.p.state === 'Pending') && (
            <button
              type="button"
              class="flex items-center gap-1 rounded-lg border border-[#e2e8f0] bg-white px-2 py-1 text-[11px] text-[#475569] hover:bg-[#f8fafc]"
              title="暂停下载任务"
              onClick={(event) => {
                stopCardClick(event)
                void pauseTask(chapterId.value)
              }}>
              <NIcon size={14}>
                <PhPause />
              </NIcon>
              暂停
            </button>
          )}
          <button
            type="button"
            class="flex items-center gap-1 rounded-lg border border-transparent px-2 py-1 text-[11px] text-[#94a3b8] hover:border-[#fecaca] hover:bg-[#fef2f2] hover:text-[#b91c1c]"
            title="删除下载任务"
            onClick={(event) => {
              stopCardClick(event)
              void deleteTask(chapterId.value)
            }}>
            <NIcon size={14}>
              <PhTrash />
            </NIcon>
            删除
          </button>
        </div>
      </div>
    )
  },
})
</script>

<template>
  <div class="uncompleted-progresses-selection-container flex h-full flex-col p-2" @contextmenu="showDropdown">
    <SelectionArea :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />
    <div v-if="uncompletedProgresses.length === 0" class="flex min-h-[34vh] flex-1 items-center justify-center">
      <n-empty description="当前没有未完成的下载任务" />
    </div>

    <template v-else>
      <div class="flex flex-wrap items-center gap-x-3 gap-y-2 px-1 pb-2 pt-1 text-[11px] text-[#9aa4b2]">
        <span class="hidden sm:inline">双击可暂停 / 继续</span>
        <span class="hidden sm:inline">右键批量操作</span>
        <button
          type="button"
          class="flex items-center gap-1 rounded-lg border border-[#e2e8f0] bg-white px-2 py-1 text-[11px] text-[#475569] hover:bg-[#f8fafc]"
          @click="toggleMultiSelectMode">
          <n-icon :size="14"><PhChecks /></n-icon>
          {{ multiSelectMode ? '完成' : '多选' }}
        </button>
        <span class="ml-auto">按图片总数排序</span>
      </div>

      <div
        v-if="multiSelectMode"
        class="mb-2 flex flex-wrap items-center gap-1.5 rounded-xl border border-[#dbeafe] bg-[#eff6ff] px-2 py-2 text-[11px] text-[#475569]">
        <span class="mr-auto font-500 text-[#1d4ed8]">已选 {{ selectedIds.size }} 项</span>
        <button
          type="button"
          class="rounded-lg border border-[#bfdbfe] bg-white px-2 py-1 hover:bg-[#f8fafc]"
          @click="selectAllTasks">
          全选
        </button>
        <button
          type="button"
          class="rounded-lg border border-[#bfdbfe] bg-white px-2 py-1 hover:bg-[#f8fafc]"
          @click="batchResume">
          继续
        </button>
        <button
          type="button"
          class="rounded-lg border border-[#fecaca] bg-white px-2 py-1 text-[#b91c1c] hover:bg-[#fef2f2]"
          @click="batchRetry">
          重试失败
        </button>
        <button
          type="button"
          class="rounded-lg border border-[#bfdbfe] bg-white px-2 py-1 hover:bg-[#f8fafc]"
          @click="batchPause">
          暂停
        </button>
        <button
          type="button"
          class="rounded-lg border border-[#fecaca] bg-white px-2 py-1 text-[#b91c1c] hover:bg-[#fef2f2]"
          @click="batchDelete">
          删除
        </button>
      </div>

      <div class="grid min-h-0 flex-1 grid-cols-1 content-start gap-2 overflow-auto xl:grid-cols-2">
        <UncompletedProgress
          v-for="[chapterId, p] in uncompletedProgresses"
          :key="chapterId"
          :data-key="chapterId"
          :p="p"
          :multi-select-mode="multiSelectMode"
          :selected="selectedIds.has(chapterId)"
          @toggle-select="toggleTaskSelection" />
      </div>
    </template>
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
.uncompleted-progresses-selection-container {
  @apply select-none;
}

.uncompleted-progresses-selection-container .selected {
  @apply bg-[#e0f2fe];
}
</style>
