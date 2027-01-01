<template>
  <nav
    class="shrink-0 border-t border-[#e9edf2] bg-white/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden"
    aria-label="主导航">
    <div class="flex h-14 items-stretch">
      <button
        v-for="item in primaryItems"
        :key="item.name"
        type="button"
        class="relative flex flex-1 flex-col items-center justify-center gap-1 border-0 bg-transparent px-0 py-0 transition-colors"
        :class="isActive(item.name) ? 'text-[#f97316]' : 'text-[#8a94a6] active:text-[#5b6577]'"
        :aria-current="isActive(item.name) ? 'page' : undefined"
        :aria-label="item.label"
        @click="emit('select', item.name)">
        <span
          class="absolute top-0 h-0.5 w-6 rounded-full transition-opacity"
          :class="isActive(item.name) ? 'bg-[#f97316] opacity-100' : 'opacity-0'" />
        <component :is="item.icon" :size="21" class="shrink-0" />
        <span class="text-[10px] leading-none" :class="isActive(item.name) ? 'font-600' : 'font-500'">
          {{ item.shortLabel }}
        </span>
      </button>

      <button
        type="button"
        class="relative flex flex-1 flex-col items-center justify-center gap-1 border-0 bg-transparent px-0 py-0 text-[#8a94a6] transition-colors active:text-[#5b6577]"
        aria-label="更多入口"
        @click="emit('more')">
        <span class="relative">
          <PhDotsThreeCircle :size="21" />
          <span
            v-if="props.activeTaskCount > 0"
            class="absolute -right-1.5 -top-1 h-2 w-2 rounded-full bg-[#f97316] ring-2 ring-white" />
        </span>
        <span class="text-[10px] font-500 leading-none">更多</span>
      </button>
    </div>
  </nav>
</template>

<script setup lang="ts">
import { PhDotsThreeCircle } from '@phosphor-icons/vue'
import type { CurrentTabName } from '../types.ts'
import { MOBILE_PRIMARY_ITEMS } from './navItems.ts'

const props = withDefaults(
  defineProps<{
    currentTab: CurrentTabName
    activeTaskCount?: number
  }>(),
  { activeTaskCount: 0 },
)

const emit = defineEmits<{
  select: [tab: CurrentTabName]
  more: []
}>()

const primaryItems = MOBILE_PRIMARY_ITEMS

/** 判断某个标签是否为当前页面。 */
function isActive(tab: CurrentTabName) {
  return props.currentTab === tab
}
</script>
