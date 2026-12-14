<script setup lang="ts">
import SettingHint from './SettingHint.vue'

defineProps<{
  label: string
  hint?: string
  suffix?: string
}>()
</script>

<template>
  <div class="setting-field">
    <div class="setting-field__label">
      <span>{{ label }}</span>
      <SettingHint v-if="hint">
        <span class="whitespace-pre-line">{{ hint }}</span>
      </SettingHint>
    </div>
    <div class="setting-field__control">
      <slot />
      <span v-if="suffix" class="setting-field__suffix">{{ suffix }}</span>
    </div>
  </div>
</template>

<style scoped>
.setting-field {
  display: grid;
  grid-template-columns: minmax(0, 180px) minmax(132px, 168px);
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.setting-field__label {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  color: #475569;
  font-size: 12px;
  line-height: 1.45;
}

.setting-field__label > span:first-child {
  overflow-wrap: anywhere;
}

.setting-field__control {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.setting-field__control :deep(.n-input-number),
.setting-field__control :deep(.n-input),
.setting-field__control :deep(.n-select),
.setting-field__control :deep(.n-base-selection) {
  width: 100%;
  min-width: 0;
}

.setting-field__suffix {
  flex: 0 0 auto;
  color: #64748b;
  font-size: 12px;
}

@media (max-width: 640px) {
  .setting-field {
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
  }

  .setting-field__control {
    width: 100%;
  }
}
</style>
