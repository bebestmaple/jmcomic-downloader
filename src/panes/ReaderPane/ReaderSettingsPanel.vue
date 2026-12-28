<script setup lang="ts">
import { NButton } from 'naive-ui/es/button/index'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NInputNumber } from 'naive-ui/es/input-number/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSlider } from 'naive-ui/es/slider/index'
import { NSwitch } from 'naive-ui/es/switch/index'
import { PhCheckCircle, PhX } from '@phosphor-icons/vue'
import {
  backgroundOptions,
  directionOptions,
  fitOptions,
  modeOptions,
  themeOptions,
  type ReaderSettings,
} from './readerSettings.ts'

defineProps<{ open: boolean }>()
const settings = defineModel<ReaderSettings>('settings', { required: true })
const zoom = defineModel<number>('zoom', { required: true })

const emit = defineEmits<{
  close: []
  markRead: []
  markUnread: []
}>()

function changeZoom(value: number | number[]) {
  if (Array.isArray(value)) {
    return
  }
  zoom.value = Math.min(3, Math.max(1, value))
}
</script>

<template>
  <div v-if="open" class="absolute inset-0 z-50 bg-black/35" @click.self="emit('close')">
    <section
      class="reader-panel absolute inset-x-2 bottom-2 max-h-[72dvh] overflow-y-auto overscroll-contain rounded-2xl border p-4 shadow-2xl sm:inset-x-auto sm:right-3 sm:top-[calc(4.5rem+env(safe-area-inset-top))] sm:bottom-auto sm:w-[min(92vw,340px)] sm:max-h-[calc(100dvh-6.5rem)]">
      <div class="mb-4 flex items-center justify-between">
        <h2 class="reader-text text-[14px] font-700">阅读设置</h2>
        <button type="button" class="reader-bar-button" aria-label="关闭设置" @click="emit('close')">
          <n-icon :size="18"><PhX /></n-icon>
        </button>
      </div>

      <div class="space-y-3">
        <label class="block">
          <span class="reader-muted mb-1 block text-[11px]">界面主题</span>
          <n-select v-model:value="settings.theme" size="small" :options="themeOptions" />
        </label>

        <label class="block">
          <span class="reader-muted mb-1 block text-[11px]">阅读模式</span>
          <n-select v-model:value="settings.mode" size="small" :options="modeOptions" />
        </label>

        <label class="block">
          <span class="reader-muted mb-1 block text-[11px]">阅读方向</span>
          <n-select v-model:value="settings.direction" size="small" :options="directionOptions" />
        </label>

        <label class="block">
          <span class="reader-muted mb-1 block text-[11px]">缩放方式</span>
          <n-select
            v-model:value="settings.fit"
            size="small"
            :options="fitOptions"
            :disabled="settings.mode === 'webtoon'" />
        </label>

        <div class="reader-subtle flex items-center justify-between rounded-xl px-3 py-2">
          <div>
            <div class="reader-text text-[12px]">双页模式</div>
            <div class="reader-muted mt-0.5 text-[10px]">第一页单页，奇数尾页并入双页</div>
          </div>
          <n-switch v-model:value="settings.doublePage" size="small" :disabled="settings.mode === 'webtoon'" />
        </div>

        <div class="reader-subtle flex items-center justify-between gap-3 rounded-xl px-3 py-2">
          <div>
            <div class="reader-text text-[12px]">Webtoon 预加载</div>
            <div class="reader-muted mt-0.5 text-[10px]">
              向后预取页数，0 关闭；调大可减少滚动等待，低配设备建议适当调小
            </div>
          </div>
          <n-input-number
            v-model:value="settings.preloadAhead"
            size="small"
            :min="0"
            :max="20"
            :step="1"
            class="w-24 shrink-0" />
        </div>

        <div>
          <div class="reader-muted mb-1 flex items-center justify-between text-[11px]">
            <span>页面缩放{{ settings.mode === 'webtoon' ? '（翻页模式可用）' : '' }}</span>
            <span class="tabular-nums">{{ Math.round(zoom * 100) }}%</span>
          </div>
          <div class="flex items-center gap-2">
            <n-button
              size="tiny"
              secondary
              :disabled="settings.mode === 'webtoon'"
              @click="changeZoom(zoom - 0.1)">
              −
            </n-button>
            <n-slider
              :value="zoom"
              :min="1"
              :max="3"
              :step="0.1"
              :tooltip="false"
              :disabled="settings.mode === 'webtoon'"
              @update:value="changeZoom" />
            <n-button
              size="tiny"
              secondary
              :disabled="settings.mode === 'webtoon'"
              @click="changeZoom(zoom + 0.1)">
              ＋
            </n-button>
          </div>
        </div>

        <div>
          <span class="reader-muted mb-1 block text-[11px]">背景</span>
          <div class="flex gap-2">
            <button
              v-for="option in backgroundOptions"
              :key="option.value"
              type="button"
              class="rounded-lg border px-2.5 py-1 text-[11px] transition"
              :class="
                settings.background === option.value
                  ? 'border-[#f97316]/60 bg-[#f97316]/15 text-[#fdba74]'
                  : 'reader-border reader-muted hover:opacity-80'
              "
              @click="settings.background = option.value">
              {{ option.label }}
            </button>
          </div>
        </div>

        <div class="reader-border rounded-xl border p-3">
          <div class="flex items-center justify-between gap-3">
            <div>
              <div class="reader-text text-[12px]">点击分区</div>
              <div class="reader-muted mt-0.5 text-[10px]">
                左侧边缘上一话 · 左区上一页 · 中间唤出菜单 · 右区下一页 · 右侧边缘下一话
              </div>
            </div>
            <n-switch v-model:value="settings.tapZones" size="small" />
          </div>
          <div class="mt-2 flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <div class="reader-muted text-[10px]">误触时关闭边缘切章，仍可左右翻页和点中间唤出菜单</div>
            <n-checkbox v-model:checked="settings.chapterTapZones" size="small" :disabled="!settings.tapZones">
              边缘切章
            </n-checkbox>
          </div>
        </div>

        <div class="reader-border grid grid-cols-2 gap-2 border-t pt-3">
          <n-button size="small" secondary @click="emit('markRead')">
            <template #icon>
              <n-icon><PhCheckCircle /></n-icon>
            </template>
            标记已读
          </n-button>
          <n-button size="small" quaternary @click="emit('markUnread')">标记未读</n-button>
        </div>
      </div>
    </section>
  </div>
</template>
