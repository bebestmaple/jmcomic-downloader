<script setup lang="tsx">
import { ProgressData } from '../../../types.ts'
import { ref, watchEffect, computed, nextTick, useTemplateRef, defineComponent, PropType } from 'vue'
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
} from '@phosphor-icons/vue'

const store = useStore()

const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  // 触摸设备上不启用拖拽选区，避免拦截手势导致页面无法滑动
  features: { deselectOnBlur: true, touch: false },
  boundaries: '.uncompleted-progresses-selection-container',
}
const selectionAreaRef = useTemplateRef('selectionAreaRef')
const selectedIds = ref<Set<number>>(new Set())
const selectableRefs = useTemplateRef('selectableRefs')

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
      onClick: () => {
        if (selectionAreaRef.value === undefined || selectableRefs.value === null) {
          dropdownShowing.value = false
          return
        }
        const selection = selectionAreaRef.value?.selection
        if (selection === undefined) {
          dropdownShowing.value = false
          return
        }
        selection.select(selectableRefs.value.map((ref) => ref?.$el))
        dropdownShowing.value = false
      },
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
        selectedIds.value.forEach(async (chapterId) => {
          const result = await commands.resumeDownloadTask(chapterId)
          if (result.status === 'error') {
            console.error(result.error)
          }
        })
        dropdownShowing.value = false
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
        selectedIds.value.forEach(async (chapterId) => {
          const progressData = store.progresses.get(chapterId)
          if (progressData === undefined) {
            return
          }
          const { state } = progressData
          if (state === 'Completed' || state === 'Failed') {
            return
          }

          const result = await commands.pauseDownloadTask(chapterId)
          if (result.status === 'error') {
            console.error(result.error)
          }
        })
        dropdownShowing.value = false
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
        selectedIds.value.forEach(async (chapterId) => {
          const result = await commands.deleteDownloadTask(chapterId)
          if (result.status === 'error') {
            console.error(result.error)
          }
        })
        dropdownShowing.value = false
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
  },
  setup(props) {
    /** 双击任务时执行继续/暂停等默认操作。 */
    async function onDoubleClick() {
      const chapterId = props.p.chapterInfo.chapterId
      if (props.p.state === 'Downloading' || props.p.state === 'Pending') {
        const result = await commands.pauseDownloadTask(chapterId)
        if (result.status === 'error') {
          console.error(result.error)
        }
      } else if (props.p.state === 'Paused') {
        const result = await commands.resumeDownloadTask(chapterId)
        if (result.status === 'error') {
          console.error(result.error)
        }
      } else {
        const progressData = store.progresses.get(chapterId)
        if (progressData === undefined) {
          return
        }
        let comic =
          store.comicCache.get(progressData.comicId) ??
          (store.pickedComic?.id === progressData.comicId
            ? store.pickedComic
            : store.downloadedComics.find((comic) => comic.id === progressData.comicId))
        if (comic === undefined) {
          // 一键下载、收藏夹批量等由后端发起的任务不会经过前端缓存，
          // 这里按漫画ID补取一次，避免用户必须重新打开漫画才能重试。
          const result = await commands.getComic(progressData.comicId)
          if (result.status === 'error') {
            console.error(result.error)
            return
          }
          comic = result.data
          store.cacheComic(comic)
        }
        const result = await commands.createDownloadTask(comic, chapterId)
        if (result.status === 'error') {
          console.error(result.error)
        }
      }
    }

    /** 处理任务的右键菜单。 */
    function onContextMenu() {
      const chapterId = props.p.chapterInfo.chapterId
      if (selectedIds.value.has(chapterId)) {
        return
      }
      selectedIds.value.clear()
      selectedIds.value.add(chapterId)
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

    return () => (
      <div
        class={[
          'selectable mb-2 rounded-xl border border-[#eef1f5] bg-[#fbfcfd] p-3 transition-colors',
          selectedIds.value.has(props.p.chapterInfo.chapterId)
            ? 'selected border-[#7dd3fc] bg-[#e0f2fe] shadow-sm'
            : 'hover:border-[#fed7aa] hover:bg-[#fffaf6]',
        ]}
        onDblclick={onDoubleClick}
        onContextmenu={onContextMenu}>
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
      </div>
    )
  },
})
</script>

<template>
  <div class="uncompleted-progresses-selection-container flex h-full flex-col p-2" @contextmenu="showDropdown">
    <SelectionArea ref="selectionAreaRef" :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />
    <div v-if="uncompletedProgresses.length === 0" class="flex min-h-[34vh] flex-1 items-center justify-center">
      <n-empty description="当前没有未完成的下载任务" />
    </div>

    <template v-else>
      <div class="flex flex-wrap items-center gap-x-3 gap-y-1 px-1 pb-2 pt-1 text-[11px] text-[#9aa4b2]">
        <span>双击可暂停 / 继续</span>
        <span>右键批量操作</span>
        <span class="ml-auto">按图片总数排序</span>
      </div>
      <div class="grid min-h-0 flex-1 grid-cols-1 content-start gap-2 overflow-auto xl:grid-cols-2">
        <UncompletedProgress
          ref="selectableRefs"
          v-for="[chapterId, p] in uncompletedProgresses"
          :key="chapterId"
          :data-key="chapterId"
          :p="p" />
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
