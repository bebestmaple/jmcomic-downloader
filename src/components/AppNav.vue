<template>
  <aside class="flex h-full w-full flex-col border-r border-[#e9edf2] bg-white pt-[env(safe-area-inset-top)]">
    <div class="flex h-16 shrink-0 items-center gap-3 border-b border-[#eef1f5] px-5">
      <img :src="appIcon" alt="JMComic" class="h-9 w-9 rounded-xl object-cover shadow-sm" />
      <div class="min-w-0">
        <div class="truncate text-[15px] font-700 tracking-tight text-[#162033]">JMComic</div>
        <div class="truncate text-[11px] text-[#8a94a6]">自托管漫画库</div>
      </div>
    </div>

    <div class="px-4 pb-2 pt-5 text-[11px] font-600 uppercase tracking-[0.08em] text-[#9aa4b2]">浏览</div>
    <nav class="flex flex-col gap-1 px-3">
      <button
        v-for="item in navItems"
        :key="item.name"
        type="button"
        class="group flex h-11 w-full items-center gap-3 rounded-xl border-0 px-3 py-0 text-left text-[14px] font-500 transition-colors"
        :class="
          props.currentTab === item.name
            ? 'bg-[#fff4ec] text-[#e85d04]'
            : 'bg-transparent text-[#5b6577] hover:bg-[#f7f9fb] hover:text-[#162033]'
        "
        :aria-current="props.currentTab === item.name ? 'page' : undefined"
        @click="emit('select', item.name)">
        <component
          :is="item.icon"
          :size="20"
          class="shrink-0"
          :class="props.currentTab === item.name ? 'text-[#f97316]' : 'text-[#94a3b8] group-hover:text-[#64748b]'" />
        <span class="min-w-0 flex-1 truncate">{{ item.label }}</span>
        <span
          v-if="item.name === 'progress' && props.activeTaskCount > 0"
          class="inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-[#f97316] px-1.5 text-[11px] font-700 text-white">
          {{ props.activeTaskCount > 99 ? '99+' : props.activeTaskCount }}
        </span>
      </button>
    </nav>

    <div v-if="props.pickedComicName !== undefined" class="mt-4 px-3">
      <div class="mb-2 px-1 text-[11px] font-600 uppercase tracking-[0.08em] text-[#9aa4b2]">当前漫画</div>
      <button
        type="button"
        class="flex w-full items-center gap-3 rounded-xl border border-[#eef1f5] bg-[#fbfcfd] p-2 text-left transition hover:border-[#fed7aa] hover:bg-[#fffaf6]"
        @click="emit('select', 'chapter')">
        <img
          v-if="props.pickedComicId !== undefined"
          :src="`https://cdn-msp2.jmapiproxy2.cc/media/albums/${props.pickedComicId}_3x4.jpg`"
          alt=""
          class="h-12 w-9 shrink-0 rounded-md bg-[#f1f5f9] object-cover"
          loading="lazy"
          decoding="async" />
        <span class="line-clamp-2 min-w-0 flex-1 text-[12px] font-600 leading-5 text-[#334155]">
          {{ props.pickedComicName }}
        </span>
        <PhCaretRight :size="14" class="shrink-0 text-[#94a3b8]" />
      </button>
    </div>

    <div class="mt-auto px-5 py-4">
      <div class="flex items-center gap-2 text-[11px] text-[#94a3b8]">
        <span class="h-1.5 w-1.5 rounded-full bg-emerald-400" />
        <span>单用户自托管</span>
        <span class="ml-auto font-mono text-[10px]">v{{ version }}</span>
      </div>
    </div>
  </aside>
</template>

<script setup lang="ts">
import {
  PhBookmarks,
  PhBooks,
  PhCalendarDots,
  PhCaretRight,
  PhCompass,
  PhDownloadSimple,
  PhHardDrives,
  PhMagnifyingGlass,
} from '@phosphor-icons/vue'
import type { Component } from 'vue'
import appIcon from '../assets/icon.png'
import type { CurrentTabName } from '../types.ts'

type NavItem = {
  name: CurrentTabName
  label: string
  icon: Component
}

const props = withDefaults(
  defineProps<{
    currentTab: CurrentTabName
    pickedComicName?: string
    pickedComicId?: number
    activeTaskCount?: number
  }>(),
  {
    pickedComicName: undefined,
    pickedComicId: undefined,
    activeTaskCount: 0,
  },
)

const emit = defineEmits<{
  select: [tab: CurrentTabName]
}>()

const version = __APP_VERSION__

const navItems: NavItem[] = [
  { name: 'recommend', label: '推荐', icon: PhCompass },
  { name: 'search', label: '搜索', icon: PhMagnifyingGlass },
  { name: 'bookshelf', label: '书架', icon: PhBooks },
  { name: 'favorite', label: '收藏夹', icon: PhBookmarks },
  { name: 'weekly', label: '每周必看', icon: PhCalendarDots },
  { name: 'downloaded', label: '本地库存', icon: PhHardDrives },
  { name: 'progress', label: '下载任务', icon: PhDownloadSimple },
]
</script>
