import {
  PhBookmarks,
  PhBooks,
  PhCalendarDots,
  PhCompass,
  PhDownloadSimple,
  PhHardDrives,
  PhMagnifyingGlass,
} from '@phosphor-icons/vue'
import type { Component } from 'vue'
import type { CurrentTabName } from '../types.ts'

/** 侧边栏与底部标签栏共用的导航项定义。 */
export type NavItem = {
  /** 目标页面标签。 */
  name: CurrentTabName
  /** 完整标题，用于侧边栏。 */
  label: string
  /** 短标题，用于手机底部标签栏这种横向空间紧张的位置。 */
  shortLabel: string
  /** 图标组件。 */
  icon: Component
}

/** 全部可导航页面，顺序即桌面侧边栏的展示顺序。 */
export const NAV_ITEMS: NavItem[] = [
  { name: 'recommend', label: '推荐', shortLabel: '推荐', icon: PhCompass },
  { name: 'search', label: '搜索', shortLabel: '搜索', icon: PhMagnifyingGlass },
  { name: 'bookshelf', label: '书架', shortLabel: '书架', icon: PhBooks },
  { name: 'favorite', label: '收藏夹', shortLabel: '收藏', icon: PhBookmarks },
  { name: 'weekly', label: '每周必看', shortLabel: '每周', icon: PhCalendarDots },
  { name: 'downloaded', label: '本地库存', shortLabel: '库存', icon: PhHardDrives },
  { name: 'progress', label: '下载任务', shortLabel: '任务', icon: PhDownloadSimple },
]

/** 手机底部标签栏直接展示的页面；其余页面收进“更多”面板。 */
export const MOBILE_PRIMARY_TABS: CurrentTabName[] = ['recommend', 'bookshelf', 'search', 'downloaded']

/** 按标签取导航项；章节页不在导航里，因此找不到时返回 `undefined`。 */
export function findNavItem(tab: CurrentTabName): NavItem | undefined {
  return NAV_ITEMS.find((item) => item.name === tab)
}

/** 手机底部标签栏直接展示的导航项，顺序与 `MOBILE_PRIMARY_TABS` 一致。 */
export const MOBILE_PRIMARY_ITEMS: NavItem[] = MOBILE_PRIMARY_TABS.map(findNavItem).filter(
  (item): item is NavItem => item !== undefined,
)

/** 收进“更多”面板的导航项。 */
export const MOBILE_SECONDARY_ITEMS: NavItem[] = NAV_ITEMS.filter(
  (item) => !MOBILE_PRIMARY_TABS.includes(item.name),
)