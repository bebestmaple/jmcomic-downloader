<script setup lang="ts">
import { NIcon } from 'naive-ui/es/icon/index'
import { NSlider } from 'naive-ui/es/slider/index'
import { PhCaretLeft, PhCaretRight, PhSkipBack, PhSkipForward } from '@phosphor-icons/vue'
import type { PageList } from '../../bindings.ts'

defineProps<{
  chromeVisible: boolean
  page: number
  pageCount: number
  hasPreviousChapter: boolean
  hasNextChapter: boolean
  chapterTitle?: string
  pageSource: PageList['source']
  tapZones: boolean
}>()

const emit = defineEmits<{
  previousChapter: []
  previousPage: []
  nextPage: []
  nextChapter: []
  changePage: [value: number | number[]]
}>()

function onSliderChange(value: number | number[]) {
  emit('changePage', value)
}
</script>

<template>
  <footer
    class="reader-chrome absolute inset-x-0 bottom-0 z-40 border-t px-2 pt-2 pb-[calc(0.5rem+env(safe-area-inset-bottom))] backdrop-blur transition duration-200 md:px-5"
    :class="chromeVisible ? 'translate-y-0 opacity-100' : 'translate-y-full opacity-0 pointer-events-none'">
    <div class="flex items-center gap-1.5 md:gap-3">
      <button
        type="button"
        class="reader-bar-button reader-wide-only"
        :disabled="!hasPreviousChapter"
        title="上一话"
        aria-label="上一话"
        @click="emit('previousChapter')">
        <n-icon :size="18"><PhSkipBack /></n-icon>
      </button>

      <button
        type="button"
        class="reader-bar-button"
        :disabled="page <= 1"
        title="上一页"
        aria-label="上一页"
        @click="emit('previousPage')">
        <n-icon :size="18"><PhCaretLeft /></n-icon>
      </button>

      <div class="min-w-0 flex-1 px-1">
        <n-slider
          :value="page"
          :min="1"
          :max="Math.max(1, pageCount)"
          :step="1"
          :tooltip="false"
          :disabled="pageCount <= 1"
          @update:value="onSliderChange" />
      </div>

      <span class="reader-text w-[68px] shrink-0 text-center text-[11px] tabular-nums">
        {{ page }} / {{ pageCount || '-' }}
      </span>

      <button
        type="button"
        class="reader-bar-button"
        :disabled="page >= pageCount"
        title="下一页"
        aria-label="下一页"
        @click="emit('nextPage')">
        <n-icon :size="18"><PhCaretRight /></n-icon>
      </button>

      <button
        type="button"
        class="reader-bar-button reader-wide-only"
        :disabled="!hasNextChapter"
        title="下一话"
        aria-label="下一话"
        @click="emit('nextChapter')">
        <n-icon :size="18"><PhSkipForward /></n-icon>
      </button>
    </div>

    <div class="reader-muted mt-1 flex items-center justify-between px-1 text-[10px]">
      <span class="flex min-w-0 items-center gap-1.5">
        <span class="truncate">{{ chapterTitle }}</span>
        <span
          v-if="pageSource === 'archive'"
          class="reader-chip shrink-0 rounded-full px-1.5 py-0.5 text-[9px]"
          title="正在直接读取 CBZ/ZIP 归档">
          归档
        </span>
        <span
          v-else-if="pageSource === 'online'"
          class="reader-chip shrink-0 rounded-full px-1.5 py-0.5 text-[9px]"
          title="正在在线阅读，已读页面会自动保存到下载目录">
          在线
        </span>
      </span>
      <span class="hidden md:block">方向键翻页 · F 全屏 · Esc 退出</span>
      <span v-if="tapZones" class="sm:hidden">轻点中间唤出菜单</span>
    </div>
  </footer>
</template>
