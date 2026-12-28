<script setup lang="ts">
import { useStore } from '../../../store.ts'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NInputNumber } from 'naive-ui/es/input-number/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NTooltip } from 'naive-ui/es/tooltip/index'
import SettingField from './SettingField.vue'

const store = useStore()

const exportSkipModeOptions = [
  { label: '不跳过，每次都重新导出', value: 'None' },
  { label: '跳过已存在的文件', value: 'SkipExisting' },
  { label: '跳过曾导出过的章节', value: 'SkipExported' },
]
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col gap-3">
    <div class="flex flex-col gap-2 sm:flex-row sm:items-center">
      <SettingField class="w-full sm:max-w-[320px]" label="创建 PDF 并发数">
        <n-input-number
          v-model:value="store.config.createPdfConcurrency"
          size="small"
          :min="1"
          :parse="(x: string) => Number(x)" />
      </SettingField>
      <n-tooltip placement="top" trigger="click" :width="300">
        <div>在“章节详情”里手动勾选导出的 PDF 一律不会自动合并。</div>
        <div>只有在“本地库存”里直接导出整部作品为 PDF，且导出策略不为“跳过曾导出过的章节”时才会触发自动合并。</div>
        <template #trigger>
          <n-checkbox v-model:checked="store.config.enableMergePdf">创建完成后自动合并</n-checkbox>
        </template>
      </n-tooltip>
    </div>

    <SettingField
      class="w-full sm:max-w-[440px]"
      label="导出策略"
      hint="只影响本地库存里直接导出整部作品时的行为。在章节详情里手动勾选导出时，一律按“不跳过，每次都重新导出”处理。">
      <n-select v-model:value="store.config.exportSkipMode" :options="exportSkipModeOptions" size="small" />
    </SettingField>
  </div>
</template>
