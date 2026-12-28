<script setup lang="ts">
import { NTooltip } from 'naive-ui/es/tooltip/index'

withDefaults(defineProps<{ width?: number }>(), { width: 280 })
</script>

<template>
  <n-tooltip trigger="click" placement="top" :width="width">
    <template #trigger>
      <button type="button" class="setting-hint" aria-label="查看说明">?</button>
    </template>
    <slot />
  </n-tooltip>
</template>

<style scoped>
.setting-hint {
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  justify-content: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: 1px solid #cbd5e1;
  border-radius: 50%;
  background: #fff;
  color: #94a3b8;
  font-size: 10px;
  line-height: 1;
  cursor: pointer;
}
</style>
