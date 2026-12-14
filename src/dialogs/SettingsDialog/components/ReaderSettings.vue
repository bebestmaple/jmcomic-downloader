<script setup lang="ts">
import { useStore } from '../../../store.ts'
import { NCheckbox, NInputGroup, NInputGroupLabel, NInputNumber, NSelect, NTooltip } from 'naive-ui'

const store = useStore()

const formatOptions = [
  { label: '自动（按浏览器支持选择）', value: 'Auto' },
  { label: 'JPEG（有损，编码最快）', value: 'Jpeg' },
  { label: 'WebP（无损，适合线条和透明图）', value: 'Webp' },
  { label: 'PNG（无损，体积通常更大）', value: 'Png' },
]
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col gap-2">
    <div class="rounded-xl border border-gray-200 bg-gray-50 p-3 dark:border-gray-700 dark:bg-gray-900/30">
      <div class="flex items-start justify-between gap-4">
        <div>
          <div class="font-medium">阅读时转换图片</div>
          <div class="mt-1 text-xs text-gray-500">
            按浏览器 Accept 和源格式选择更合适的输出。只有转换后确实更小才使用转换结果，失败或超过像素上限会直接返回原图。
          </div>
        </div>
        <n-checkbox v-model:checked="store.config.readerImageTranscodeEnabled">启用</n-checkbox>
      </div>

      <div class="mt-3 flex flex-wrap gap-2">
        <n-tooltip placement="top" trigger="hover">
          <div>自动模式会忽略浏览器不支持的格式；源文件已经是目标格式时不会重复编码</div>
          <template #trigger>
            <n-input-group class="w-80">
              <n-input-group-label size="small">转换格式</n-input-group-label>
              <n-select
                class="flex-1"
                v-model:value="store.config.readerImageTranscodeFormat"
                size="small"
                :options="formatOptions"
                :disabled="!store.config.readerImageTranscodeEnabled" />
            </n-input-group>
          </template>
        </n-tooltip>

        <n-tooltip placement="top" trigger="hover">
          <div>只对 JPEG 有损编码生效；WebP/PNG 使用无损编码</div>
          <template #trigger>
            <n-input-group class="w-64">
              <n-input-group-label size="small">JPEG 质量</n-input-group-label>
              <n-input-number
                class="w-full"
                v-model:value="store.config.readerImageQuality"
                size="small"
                :min="1"
                :max="100"
                :disabled="!store.config.readerImageTranscodeEnabled"
                :parse="(x: string) => Number(x)" />
            </n-input-group>
          </template>
        </n-tooltip>

        <n-tooltip placement="top" trigger="hover">
          <div>超过该像素数的图片不转码，直接流式返回原图，避免低内存设备 OOM</div>
          <template #trigger>
            <n-input-group class="w-72">
              <n-input-group-label size="small">最大像素（百万）</n-input-group-label>
              <n-input-number
                class="w-full"
                v-model:value="store.config.readerImageMaxPixelsMegapixels"
                size="small"
                :min="1"
                :max="200"
                :disabled="!store.config.readerImageTranscodeEnabled"
                :parse="(x: string) => Number(x)" />
            </n-input-group>
          </template>
        </n-tooltip>
      </div>
    </div>

    <div class="rounded-xl border border-gray-200 p-3 dark:border-gray-700">
      <div class="font-medium">转换缓存</div>
      <div class="mt-1 text-xs text-gray-500">
        转换结果保存在 <span class="font-mono">data/cache/reader-images</span>。维护任务按最后访问时间清理过期文件，超过容量上限时从最旧的文件开始淘汰。
      </div>
      <div class="mt-3 flex flex-wrap gap-2">
        <n-tooltip placement="top" trigger="hover">
          <div>缓存从最后一次访问开始计时，默认 24 小时</div>
          <template #trigger>
            <n-input-group class="w-64">
              <n-input-group-label size="small">缓存保留小时</n-input-group-label>
              <n-input-number
                class="w-full"
                v-model:value="store.config.readerImageCacheTtlHours"
                size="small"
                :min="1"
                :max="8760"
                :parse="(x: string) => Number(x)" />
            </n-input-group>
          </template>
        </n-tooltip>

        <n-tooltip placement="top" trigger="hover">
          <div>0 表示不限制；低配 NAS 建议保留 256-512MB</div>
          <template #trigger>
            <n-input-group class="w-64">
              <n-input-group-label size="small">缓存上限 MB</n-input-group-label>
              <n-input-number
                class="w-full"
                v-model:value="store.config.readerImageCacheMaxMb"
                size="small"
                :min="0"
                :max="10240"
                :parse="(x: string) => Number(x)" />
            </n-input-group>
          </template>
        </n-tooltip>
      </div>
    </div>

    <div class="text-xs text-gray-500">
      AVIF 原图会直接传输，不做转码：AVIF 编码在低配 ARM 设备上太慢且内存占用高。浏览器能显示 WebP/AVIF/JPEG/PNG 原图时都可以正常阅读。
    </div>
    <div class="text-xs text-gray-500">阅读图片的 HTTP 缓存按页面版本和转码配置生成，文件更新或切换格式后浏览器会自动换新地址。</div>
  </div>
</template>
