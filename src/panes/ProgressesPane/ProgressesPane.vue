<script setup lang="ts">
import { computed, watch } from 'vue'
import { PhGearSix, PhHardDrives } from '@phosphor-icons/vue'
import { NButton } from 'naive-ui/es/button/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NTabPane, NTabs } from 'naive-ui/es/tabs/index'
import { useStore } from '../../store.ts'
import UncompletedProgresses from './components/UncompletedProgresses.vue'
import CompletedProgresses from './components/CompletedProgresses.vue'
import ExportProgresses from './components/ExportProgresses.vue'
import { replaceTabQuery } from '../../router.ts'

const store = useStore()

watch(
  () => store.progressesPaneTabName,
  (pane) => {
    replaceTabQuery('progress', { pane })
  },
)

const activeCount = computed(() => {
  let count = 0
  for (const progress of store.progresses.values()) {
    if (progress.state !== 'Completed') {
      count++
    }
  }
  return count
})
</script>

<template>
  <div v-if="store.config !== undefined" class="flex h-full flex-col">
    <div class="shrink-0 px-4 pb-2 pt-4 lg:px-6 lg:pt-5">
      <div class="flex flex-wrap items-center gap-2.5 rounded-2xl border border-[#e9edf2] bg-white p-3 shadow-sm">
        <div class="flex h-9 min-w-[220px] flex-1 items-center gap-2 rounded-xl bg-[#f8fafc] px-3">
          <n-icon :size="17" class="text-[#94a3b8]"><PhHardDrives /></n-icon>
          <span class="shrink-0 text-[11px] text-[#9aa4b2]">下载目录</span>
          <span class="truncate font-mono text-[11px] text-[#64748b]" :title="store.config.downloadDir">
            {{ store.config.downloadDir }}
          </span>
        </div>
        <span class="text-[12px] text-[#8a94a6]">
          未完成
          <span class="font-600 text-[#334155]">{{ activeCount }}</span>
          个
        </span>
        <n-button size="small" @click="store.settingsDialogShowing = true">
          <template #icon>
            <n-icon :size="17"><PhGearSix /></n-icon>
          </template>
          配置
        </n-button>
      </div>
    </div>

    <div class="min-h-0 flex-1 px-4 pb-4 lg:px-6">
      <div class="flex h-full flex-col overflow-hidden rounded-2xl border border-[#e9edf2] bg-white shadow-sm">
        <n-tabs v-model:value="store.progressesPaneTabName" class="h-full px-3" type="line" animated>
          <n-tab-pane class="h-full overflow-auto p-0! pb-3" name="uncompleted" tab="未完成">
            <UncompletedProgresses />
          </n-tab-pane>
          <n-tab-pane class="h-full overflow-auto p-0! pb-3" name="completed" tab="已完成">
            <CompletedProgresses />
          </n-tab-pane>
          <n-tab-pane class="h-full overflow-auto p-0! pb-3" name="export" tab="导出进度" display-directive="show">
            <ExportProgresses />
          </n-tab-pane>

          <template #suffix>
            <span
              v-if="activeCount > 0 && store.downloadSpeed !== ''"
              class="max-w-[220px] truncate whitespace-nowrap text-[11px] text-[#8a94a6]">
              {{ store.downloadSpeed }}
            </span>
          </template>
        </n-tabs>
      </div>
    </div>
  </div>
</template>
