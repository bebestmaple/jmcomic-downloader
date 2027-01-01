<script setup lang="tsx">
import { computed, defineComponent, nextTick, onMounted, onUnmounted, PropType, ref, watchEffect } from 'vue'
import { commands, type ExportTaskRecord } from '../../../bindings.ts'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NDropdown } from 'naive-ui/es/dropdown/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NProgress } from 'naive-ui/es/progress/index'
import type { DropdownOption } from 'naive-ui/es/dropdown/index'
import { PhChecks, PhCircleNotch, PhDownloadSimple, PhTrash } from '@phosphor-icons/vue'
import { PartialSelectionOptions, SelectionArea, SelectionEvent } from '@viselect/vue'
import { useStore } from '../../../store.ts'
import type { ExportProgressData } from '../../../types.ts'
import IconButton from '../../../components/IconButton.vue'

type ExportDisplayItem = {
  /** 列表唯一键，区分历史记录与本次实时事件。 */
  key: string
  /** 展示所需进度数据。 */
  data: ExportProgressData
  /** 持久化导出任务 ID；实时事件没有对应记录时为空。 */
  recordId?: string
}

const store = useStore()
const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  // 触摸设备上不启用拖拽选区，避免拦截手势导致页面无法滑动
  features: { deselectOnBlur: true, touch: false },
  boundaries: '.export-progresses-selection-container',
}
const selectedIds = ref<Set<string>>(new Set())
const historyRecords = ref<ExportTaskRecord[]>([])
const historyLoading = ref(false)
const { dropdownX, dropdownY, dropdownShowing, dropdownOptions, showDropdown } = useDropdown()

/** 把持久化导出记录转换为任务进度展示数据。 */
function recordToProgress(record: ExportTaskRecord): ExportProgressData {
  const format = record.format.toLowerCase() === 'pdf' ? 'pdf' : 'cbz'
  const label = format.toUpperCase()
  if (record.state === 'Completed') {
    return {
      uuid: record.id,
      exportType: format,
      state: 'End',
      comicTitle: record.comicTitle,
      current: 1,
      total: 1,
      percentage: 100,
      indicator: `${label} 导出完成`,
      chapterExportDir: record.outputPath ?? undefined,
      comicId: record.comicId,
    }
  }
  if (record.state === 'Failed' || record.state === 'Interrupted') {
    return {
      uuid: record.id,
      exportType: format,
      state: 'Error',
      comicTitle: record.comicTitle,
      current: 0,
      total: 1,
      percentage: 100,
      indicator: record.state === 'Failed' ? `${label} 导出失败` : '任务已中断',
      comicId: record.comicId,
    }
  }
  return {
    uuid: record.id,
    exportType: format,
    state: 'Processing',
    comicTitle: record.comicTitle,
    current: 0,
    total: 0,
    percentage: 0,
    indicator: '导出进行中…',
    comicId: record.comicId,
  }
}

/** 历史记录与本次实时进度合并展示；同一漫画同一格式只保留一份有效状态。 */
const displayItems = computed<ExportDisplayItem[]>(() => {
  const liveProgresses = Array.from(store.exportProgresses.entries())
  const histories = historyRecords.value
    .map<ExportDisplayItem>((record) => ({
      key: `record:${record.id}`,
      recordId: record.id,
      data: recordToProgress(record),
    }))
    .filter(({ data }) => {
      // 正在进行的真实进度优先于后端 Running/Pending 占位，避免同一条任务出现两张卡片。
      if (data.state !== 'Processing') {
        return true
      }
      return !liveProgresses.some(
        ([, progress]) =>
          progress.state === 'Processing' &&
          progress.comicId === data.comicId &&
          progress.exportType === data.exportType,
      )
    })
  const live: ExportDisplayItem[] = []
  for (const [uuid, progress] of liveProgresses) {
    const duplicated = histories.some(({ data }) => {
      if (data.comicId !== progress.comicId || data.exportType !== progress.exportType) {
        return false
      }
      if (progress.state === 'Processing') {
        // 历史已有终态说明实时进度已过期，等待刷新清理。
        return data.state === 'End' || data.state === 'Error'
      }
      if (progress.state === 'End') {
        // Running 记录也可能刚收到完成事件、后端尚未落库，此时先展示历史占位，稍后刷新即可。
        return data.state === 'End' || data.state === 'Processing'
      }
      if (progress.state === 'Error') {
        return data.state === 'Error' || data.state === 'Processing'
      }
      return false
    })
    if (!duplicated) {
      live.push({ key: `live:${uuid}`, data: progress })
    }
  }
  // 进行中的实时任务排在最前面，其后是尚未写库的完成项与持久化历史。
  const activeLive = live.filter((item) => item.data.state === 'Processing')
  const finishedLive = live.filter((item) => item.data.state !== 'Processing')
  return [...activeLive, ...finishedLive, ...histories]
})

/** 从服务端加载导出历史；失败时保留当前实时进度，不阻塞导出中心使用。 */
async function loadExportHistory() {
  historyLoading.value = true
  try {
    const records = await commands.listExports()
    historyRecords.value = records
    // SSE 断线期间可能漏掉完成/失败事件，重连后用历史终态清理卡住的实时进度项。
    for (const [uuid, progress] of Array.from(store.exportProgresses.entries())) {
      if (progress.state !== 'Processing') {
        continue
      }
      const finished = records.some(
        (record) =>
          record.comicId === progress.comicId &&
          record.format.toLowerCase() === progress.exportType &&
          record.state !== 'Running' &&
          record.state !== 'Pending',
      )
      if (finished) {
        store.exportProgresses.delete(uuid)
      }
    }
  } catch (error) {
    console.error('加载导出历史失败', error)
  } finally {
    historyLoading.value = false
  }
}

/** 导出事件先于后端落库到达，稍等片刻再刷新历史，避免读到旧的 Running 状态。 */
function handleExportsChanged() {
  window.setTimeout(() => {
    void loadExportHistory()
  }, 800)
}

watchEffect(() => {
  // 保证 selectedIds 中的 key 在当前展示列表中存在。
  const keys = new Set(displayItems.value.map((item) => item.key))
  for (const key of selectedIds.value) {
    if (!keys.has(key)) {
      selectedIds.value.delete(key)
    }
  }
})

/** 从选区元素中提取展示项 key。 */
function extractIds(elements: Element[]): string[] {
  return elements
    .map((element) => element.getAttribute('data-key'))
    .filter(Boolean)
    .filter((key) => key !== null)
}

/** 根据拖拽结果增量更新导出任务选择。 */
function updateSelectedIds({
  store: {
    changed: { added, removed },
  },
}: SelectionEvent) {
  extractIds(added).forEach((key) => selectedIds.value.add(key))
  extractIds(removed).forEach((key) => selectedIds.value.delete(key))
}

/** 清空导出任务选区。 */
function unselectAll({ event, selection }: SelectionEvent) {
  if (!event?.ctrlKey && !event?.metaKey) {
    selection.clearSelection()
    selectedIds.value.clear()
  }
}

/** 删除选中的导出历史记录与本地实时条目。 */
async function deleteSelected() {
  const keys = Array.from(selectedIds.value)
  selectedIds.value.clear()
  for (const key of keys) {
    const item = displayItems.value.find((candidate) => candidate.key === key)
    if (item === undefined) {
      continue
    }
    if (item.recordId !== undefined) {
      try {
        await commands.deleteExport(item.recordId)
      } catch (error) {
        console.error('删除导出记录失败', error)
      }
    } else {
      store.exportProgresses.delete(item.data.uuid)
    }
  }
  await loadExportHistory()
}

/** 创建导出任务的右键菜单状态。 */
function useDropdown() {
  const dropdownX = ref<number>(0)
  const dropdownY = ref<number>(0)
  const dropdownShowing = ref<boolean>(false)
  const dropdownOptions: DropdownOption[] = [
    {
      label: '全选',
      key: 'check-all',
      icon: () => (
        <NIcon size="20">
          <PhChecks />
        </NIcon>
      ),
      props: {
        onClick: () => {
          displayItems.value.forEach((item) => {
            if (item.data.state !== 'Processing') {
              selectedIds.value.add(item.key)
            }
          })
          dropdownShowing.value = false
        },
      },
    },
    {
      label: '删除',
      key: 'delete',
      icon: () => (
        <NIcon size="20">
          <PhTrash />
        </NIcon>
      ),
      props: {
        onClick: () => {
          void deleteSelected().finally(() => {
            dropdownShowing.value = false
          })
        },
      },
    },
  ]

  /** 在鼠标位置打开导出任务菜单。 */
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

const ExportProgress = defineComponent({
  name: 'ExportProgress',
  props: {
    itemKey: {
      type: String,
      required: true,
    },
    p: {
      type: Object as PropType<ExportProgressData>,
      required: true,
    },
  },
  setup(props) {
    const progressSelectable = computed(() => props.p.state !== 'Processing')
    const selectableClass = computed(() => {
      return [
        'selectable rounded-xl border border-[#eef1f5] bg-[#fbfcfd] p-3 transition-colors',
        selectedIds.value.has(props.itemKey)
          ? 'selected border-[#7dd3fc] bg-[#e0f2fe] shadow-sm'
          : 'hover:border-[#fed7aa] hover:bg-[#fffaf6]',
      ]
    })

    /** 处理导出任务的右键菜单。 */
    function onContextMenu() {
      if (selectedIds.value.has(props.itemKey)) {
        return
      }
      selectedIds.value.clear()
      selectedIds.value.add(props.itemKey)
    }

    /** 下载导出产物。 */
    function downloadExport() {
      if (props.p.chapterExportDir === undefined) {
        return
      }
      const url = `/api/v1/exports/download?path=${encodeURIComponent(props.p.chapterExportDir)}`
      window.open(url, '_blank')
    }

    return () => (
      <div
        data-key={props.itemKey}
        class={['mb-2 flex flex-col', progressSelectable.value && selectableClass.value]}
        onContextmenu={progressSelectable.value ? onContextMenu : undefined}>
        <div class="text-ellipsis whitespace-nowrap overflow-hidden" title={props.p.comicTitle}>
          {props.p.comicTitle}
        </div>

        {props.p.state === 'Processing' && (
          <div class="flex">
            <NIcon class="text-blue-5 mr-2" size={20}>
              <PhCircleNotch class="animate-spin" />
            </NIcon>
            <NProgress class="text-blue-5" percentage={props.p.percentage} processing>
              {props.p.indicator}
            </NProgress>
          </div>
        )}
        {props.p.state === 'Error' && (
          <NProgress class="text-red-5" status="error" percentage={props.p.percentage}>
            {props.p.indicator}
          </NProgress>
        )}
        {props.p.state === 'End' && (
          <div class="text-green-5 flex items-center ml-auto">
            <span>{props.p.indicator}</span>
          </div>
        )}
        {props.p.state === 'End' && props.p.chapterExportDir !== undefined && (
          <IconButton class="ml-auto" title="下载导出文件" onClick={downloadExport}>
            <PhDownloadSimple size={24} />
          </IconButton>
        )}
      </div>
    )
  },
})

onMounted(() => {
  window.addEventListener('jm:resync', loadExportHistory)
  window.addEventListener('jm:exports-changed', handleExportsChanged)
  void loadExportHistory()
})

onUnmounted(() => {
  window.removeEventListener('jm:resync', loadExportHistory)
  window.removeEventListener('jm:exports-changed', handleExportsChanged)
})
</script>

<template>
  <div class="export-progresses-selection-container h-full p-2" @contextmenu="showDropdown">
    <SelectionArea :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />
    <div v-if="displayItems.length === 0 && !historyLoading" class="flex min-h-[34vh] items-center justify-center">
      <n-empty description="还没有导出记录，导出完成的文件会保留在这里" />
    </div>

    <div v-else class="flex flex-col">
      <div class="px-1 pb-2 pt-1 text-[11px] text-[#9aa4b2]">
        拖拽或右键批量选择；导出历史保存在服务端，刷新页面后仍可下载或删除
      </div>
      <ExportProgress v-for="item in displayItems" :key="item.key" :item-key="item.key" :p="item.data" />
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
.export-progresses-selection-container {
  @apply select-none;
}

.export-progresses-selection-container .selected {
  @apply bg-[#e0f2fe];
}
</style>
