<script setup lang="ts">
import { useStore } from '../../../store.ts'
import { NInputGroup, NInputGroupLabel, NInputNumber, NTooltip } from 'naive-ui'

const store = useStore()
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col gap-2">
    <n-tooltip placement="top" trigger="hover">
      <div>导出目录中超过保留天数的 PDF/CBZ 会被自动清理</div>
      <div>0 表示不自动清理</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">导出文件保留天数</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.exportRetentionDays"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>下载目录打包后的临时 ZIP 最长保留时间</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">临时 ZIP 保留分钟</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.downloadTempZipTtlMinutes"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>崩溃或异常退出后遗留的`.下载中-*`目录保留时间</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">孤儿临时目录保留小时</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.orphanTempRetentionHours"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>后台清理任务的执行间隔，默认 24 小时</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">维护任务间隔小时</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.maintenanceIntervalHours"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>文件日志超过保留天数后自动删除</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">日志保留天数</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.logRetentionDays"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <div class="text-xs text-gray-500">下载目录、导出目录和数据库路径由部署时的环境变量决定，Web 页面不可修改。</div>
  </div>
</template>
