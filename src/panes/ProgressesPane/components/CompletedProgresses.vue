<script setup lang="ts">
import { computed } from 'vue'
import { NEmpty } from 'naive-ui/es/empty/index'
import { useStore } from '../../../store.ts'
import type { ProgressData } from '../../../types.ts'

const store = useStore()

const completedProgresses = computed<[number, ProgressData][]>(() =>
  Array.from(store.progresses.entries())
    .filter(([, { state }]) => state === 'Completed')
    .sort((a, b) => b[1].totalImgCount - a[1].totalImgCount),
)
</script>

<template>
  <div class="flex h-full flex-col p-2">
    <div v-if="completedProgresses.length === 0" class="flex min-h-[32vh] items-center justify-center">
      <n-empty description="本次运行还没有已完成的任务" />
    </div>

    <template v-else>
      <div class="px-1 pb-2 pt-1 text-[11px] text-[#9aa4b2]">
        本次运行已完成 {{ completedProgresses.length }} 个章节
      </div>
      <div class="grid min-h-0 flex-1 grid-cols-1 content-start gap-2 overflow-auto xl:grid-cols-2">
        <div
          v-for="[chapterId, { comicName, chapterInfo }] in completedProgresses"
          :key="chapterId"
          class="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)] gap-2 rounded-xl border border-[#eef1f5] bg-[#fbfcfd] px-3 py-2.5">
          <span
            class="overflow-hidden text-ellipsis whitespace-nowrap text-[12px] font-600 text-[#475569]"
            :title="comicName">
            {{ comicName }}
          </span>
          <span
            class="overflow-hidden text-ellipsis whitespace-nowrap text-[12px] text-[#94a3b8]"
            :title="chapterInfo.chapterTitle">
            {{ chapterInfo.chapterTitle }}
          </span>
        </div>
      </div>
    </template>
  </div>
</template>
