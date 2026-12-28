<script setup lang="ts">
import { NIcon } from 'naive-ui/es/icon/index'
import { PhArrowLeft, PhArrowsOut, PhGearSix, PhMoon, PhSun, PhX } from '@phosphor-icons/vue'

defineProps<{
  comicName?: string
  chapterTitle?: string
  page: number
  pageCount: number
  isDark: boolean
  settingsShowing: boolean
  isFullscreen: boolean
  chromeVisible: boolean
}>()

const emit = defineEmits<{
  close: []
  toggleDayNight: []
  toggleSettings: []
  toggleFullscreen: []
}>()
</script>

<template>
  <header
    class="reader-chrome absolute inset-x-0 top-0 z-40 flex min-h-14 items-center gap-2 border-b px-3 pt-[env(safe-area-inset-top)] backdrop-blur transition duration-200 md:px-5"
    :class="chromeVisible ? 'translate-y-0 opacity-100' : '-translate-y-full opacity-0 pointer-events-none'">
    <button type="button" class="reader-bar-button shrink-0" aria-label="退出阅读" @click="emit('close')">
      <n-icon :size="20"><PhArrowLeft /></n-icon>
    </button>

    <div class="min-w-0 flex-1">
      <div class="reader-text truncate text-[13px] font-600 leading-5">
        {{ chapterTitle ?? '阅读' }}
      </div>
      <div class="reader-muted truncate text-[10px] leading-4">{{ comicName }}</div>
    </div>

    <div class="flex shrink-0 items-center gap-1">
      <span class="reader-chip hidden rounded-full px-2 py-1 text-[10px] tabular-nums sm:block">
        {{ page }} / {{ pageCount || '-' }}
      </span>
      <button
        type="button"
        class="reader-bar-button"
        :title="isDark ? '切换到白天模式' : '切换到夜晚模式'"
        :aria-label="isDark ? '切换到白天模式' : '切换到夜晚模式'"
        @click="emit('toggleDayNight')">
        <n-icon :size="18">
          <PhSun v-if="isDark" />
          <PhMoon v-else />
        </n-icon>
      </button>
      <button
        type="button"
        class="reader-bar-button"
        :class="{ 'reader-active': settingsShowing }"
        title="阅读设置"
        aria-label="阅读设置"
        @click="emit('toggleSettings')">
        <n-icon :size="19"><PhGearSix /></n-icon>
      </button>
      <button
        type="button"
        class="reader-bar-button reader-wide-only"
        :class="{ 'reader-active': isFullscreen }"
        title="全屏"
        aria-label="全屏"
        @click="emit('toggleFullscreen')">
        <n-icon :size="19"><PhArrowsOut /></n-icon>
      </button>
      <button type="button" class="reader-bar-button" title="关闭" aria-label="关闭" @click="emit('close')">
        <n-icon :size="19"><PhX /></n-icon>
      </button>
    </div>
  </header>
</template>
