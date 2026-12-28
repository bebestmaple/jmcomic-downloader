<script setup lang="tsx">
import { computed, defineComponent, nextTick, PropType, ref, watchEffect } from 'vue'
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

const store = useStore()
const selectionOptions: PartialSelectionOptions = {
  selectables: '.selectable',
  // 触摸设备上不启用拖拽选区，避免拦截手势导致页面无法滑动
  features: { deselectOnBlur: true, touch: false },
  boundaries: '.export-progresses-selection-container',
}
const selectedIds = ref<Set<string>>(new Set())
const { dropdownX, dropdownY, dropdownShowing, dropdownOptions, showDropdown } = useDropdown()

// 进度状态由 DownloadEventsBridge 写入 Pinia，本组件只负责展示与选择操作
const progresses = computed(() => store.exportProgresses)

watchEffect(() => {
  // 保证selectedIds中的uuid在progresses中存在
  const uuids = new Set(progresses.value.keys())
  for (const uuid of selectedIds.value) {
    if (!uuids.has(uuid)) {
      selectedIds.value.delete(uuid)
    }
  }
})

/** 从选区元素中提取导出任务 UUID。 */
function extractIds(elements: Element[]): string[] {
  return elements
    .map((element) => element.getAttribute('data-key'))
    .filter(Boolean)
    .filter((uuid) => uuid !== null)
}

/** 根据拖拽结果增量更新导出任务选择。 */
function updateSelectedIds({
  store: {
    changed: { added, removed },
  },
}: SelectionEvent) {
  extractIds(added).forEach((uuid) => selectedIds.value.add(uuid))
  extractIds(removed).forEach((uuid) => selectedIds.value.delete(uuid))
}

/** 清空导出任务选区。 */
function unselectAll({ event, selection }: SelectionEvent) {
  if (!event?.ctrlKey && !event?.metaKey) {
    selection.clearSelection()
    selectedIds.value.clear()
  }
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
          progresses.value.forEach((p, uuid) => {
            if (p.state !== 'Processing') {
              selectedIds.value.add(uuid)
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
          selectedIds.value.forEach((uuid) => progresses.value.delete(uuid))
          dropdownShowing.value = false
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
    uuid: {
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
        selectedIds.value.has(props.uuid)
          ? 'selected border-[#7dd3fc] bg-[#e0f2fe] shadow-sm'
          : 'hover:border-[#fed7aa] hover:bg-[#fffaf6]',
      ]
    })

    /** 处理导出任务的右键菜单。 */
    function onContextMenu() {
      if (selectedIds.value.has(props.p.uuid)) {
        return
      }
      selectedIds.value.clear()
      selectedIds.value.add(props.p.uuid)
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
        data-key={props.uuid}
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
</script>

<template>
  <div class="export-progresses-selection-container h-full p-2" @contextmenu="showDropdown">
    <SelectionArea :options="selectionOptions" @move="updateSelectedIds" @start="unselectAll" />
    <div v-if="progresses.size === 0" class="flex min-h-[34vh] items-center justify-center">
      <n-empty description="本次运行还没有导出任务" />
    </div>

    <div v-else class="flex flex-col">
      <div class="px-1 pb-2 pt-1 text-[11px] text-[#9aa4b2]">拖拽或右键批量选择，导出完成后可下载文件</div>
      <ExportProgress v-for="[uuid, p] in progresses" :key="uuid" :p="p" :uuid="uuid" />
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
