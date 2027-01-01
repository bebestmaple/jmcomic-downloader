// 本地库存页的批量选择与右键菜单状态，独立为 composable 以减少页面组件体积。

import { computed, h, nextTick, ref, useTemplateRef } from 'vue'
import { NIcon } from 'naive-ui/es/icon/index'
import type { DropdownOption } from 'naive-ui/es/dropdown/index'
import { PartialSelectionOptions, type SelectionEvent } from '@viselect/vue'
import { PhCheck, PhChecks, PhX } from '@phosphor-icons/vue'
import type { Comic } from '../../bindings.ts'

/** 管理库存卡片的拖拽选择、复选框勾选和右键快捷菜单。 */
export function useDownloadedSelection(params: { currentPageComics: () => Comic[] }) {
  const { currentPageComics } = params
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
  const selectionAreaRef = useTemplateRef<{ selection?: { clearSelection: () => void } }>('selectionAreaRef')
  const dropdownX = ref(0)
  const dropdownY = ref(0)
  const dropdownShowing = ref(false)

  /** 把当前页漫画加入勾选集合。 */
  function checkCurrentPage() {
    currentPageComics().forEach((comic) => {
      selectedIds.value.add(comic.id)
      checkedIds.value.add(comic.id)
    })
  }

  const dropdownOptions: DropdownOption[] = [
    {
      label: '勾选',
      key: 'check',
      icon: () => h(NIcon, { size: 20 }, { default: () => h(PhCheck) }),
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
      icon: () => h(NIcon, { size: 20 }, { default: () => h(PhX) }),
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
      icon: () => h(NIcon, { size: 20 }, { default: () => h(PhChecks) }),
      props: {
        onClick: () => {
          checkCurrentPage()
          dropdownShowing.value = false
        },
      },
    },
  ]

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

  /** 判断漫画是否被勾选。 */
  function checkboxChecked(comic: Comic): boolean {
    return checkedIds.value.has(comic.id)
  }

  /** 切换单本漫画的勾选状态。 */
  function handleCheckboxClick(comic: Comic) {
    if (checkedIds.value.has(comic.id)) {
      checkedIds.value.delete(comic.id)
    } else {
      checkedIds.value.add(comic.id)
    }
  }

  /** 打开库存漫画的右键菜单前同步单选状态。 */
  function handleContextMenu(comic: Comic) {
    if (selectedIds.value.has(comic.id)) {
      return
    }
    selectedIds.value.clear()
    selectedIds.value.add(comic.id)
  }

  /** 在鼠标位置打开右键菜单。 */
  async function showDropdown(e: MouseEvent) {
    e.preventDefault()
    dropdownShowing.value = false
    await nextTick()
    dropdownShowing.value = true
    dropdownX.value = e.clientX
    dropdownY.value = e.clientY
  }

  /** 清空全部勾选和拖拽选区。 */
  function clearChecked() {
    checkedIds.value.clear()
    selectedIds.value.clear()
    selectionAreaRef.value?.selection?.clearSelection()
  }

  /** 筛选、排序或分页变化时重置选择状态，不触发额外渲染。 */
  function resetSelection() {
    selectedIds.value.clear()
    checkedIds.value.clear()
    selectionAreaRef.value?.selection?.clearSelection()
  }

  return {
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
    selectAllOnPage: checkCurrentPage,
    clearChecked,
    resetSelection,
    showDropdown,
  }
}
