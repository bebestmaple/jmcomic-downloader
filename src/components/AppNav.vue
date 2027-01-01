<template>
  <aside class="flex h-full w-full flex-col border-r border-[#e9edf2] bg-white pt-[env(safe-area-inset-top)]">
    <div
      class="flex h-16 shrink-0 items-center gap-3 border-b border-[#eef1f5] px-5 md:justify-center md:px-2 lg:justify-start lg:px-5">
      <img :src="appIcon" alt="JMComic" class="h-9 w-9 rounded-xl object-cover shadow-sm" />
      <div class="hidden min-w-0 lg:block">
        <div class="truncate text-[15px] font-700 tracking-tight text-[#162033]">JMComic</div>
        <div class="truncate text-[11px] text-[#8a94a6]">自托管漫画库</div>
      </div>
    </div>

    <div class="px-4 pb-2 pt-5 text-[11px] font-600 uppercase tracking-[0.08em] text-[#9aa4b2] md:hidden lg:block">
      浏览
    </div>
    <nav class="flex flex-col gap-1 px-3 md:px-2 lg:px-3">
      <button
        v-for="item in navItems"
        :key="item.name"
        type="button"
        class="group relative flex h-11 w-full items-center gap-3 rounded-xl border-0 px-3 py-0 text-left text-[14px] font-500 transition-colors md:h-[58px] md:flex-col md:justify-center md:gap-1 md:px-1 lg:h-11 lg:flex-row lg:justify-start lg:gap-3 lg:px-3"
        :title="item.label"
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
        <span class="min-w-0 flex-1 truncate text-[10px] leading-none md:flex-none lg:text-[14px] lg:leading-normal">
          {{ item.label }}
        </span>
        <span
          v-if="item.name === 'progress' && props.activeTaskCount > 0"
          class="inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-[#f97316] px-1.5 text-[11px] font-700 text-white md:absolute md:right-1.5 md:top-1.5 md:h-1.5 md:min-w-1.5 md:px-0 md:text-transparent lg:static lg:h-5 lg:min-w-5 lg:px-1.5 lg:text-white">
          {{ props.activeTaskCount > 99 ? '99+' : props.activeTaskCount }}
        </span>
      </button>
    </nav>

    <div v-if="props.pickedComicName !== undefined" class="mt-4 px-3 md:hidden lg:block">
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

    <div class="mt-auto px-5 py-4 md:px-2 lg:px-5">
      <div class="flex items-center gap-2 text-[11px] text-[#94a3b8] md:justify-center">
        <span class="h-1.5 w-1.5 rounded-full bg-emerald-400" />
        <span class="md:hidden lg:inline">单用户自托管</span>
        <span class="ml-auto font-mono text-[10px] md:hidden lg:inline">v{{ version }}</span>
      </div>
    </div>
  </aside>
</template>

<script setup lang="ts">
import { PhCaretRight } from '@phosphor-icons/vue'
import appIcon from '../assets/icon.png'
import type { CurrentTabName } from '../types.ts'
import { NAV_ITEMS } from './navItems.ts'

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

const navItems = NAV_ITEMS
</script>
