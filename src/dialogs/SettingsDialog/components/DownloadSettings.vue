<script setup lang="ts">
import { ref, watch } from 'vue'
import { useStore } from '../../../store.ts'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NInput } from 'naive-ui/es/input/index'
import { NInputNumber } from 'naive-ui/es/input-number/index'
import { NRadio, NRadioButton, NRadioGroup } from 'naive-ui/es/radio/index'
import { NTooltip } from 'naive-ui/es/tooltip/index'
import { useMessage } from 'naive-ui/es/message/index'
import SettingField from './SettingField.vue'

const store = useStore()

const message = useMessage()

const dirFmt = ref<string>(store.config?.dirFmt ?? '')
const dirHintShowing = ref(false)
const normHintShowing = ref(false)

watch([() => store.config?.apiDomainMode, () => store.config?.customApiDomain], () => {
  message.warning('切换线路后可能需要重新登录')
})

watch(
  () => store.config?.dirNameNormalization,
  (_, oldVal) => {
    if (oldVal === undefined) return
    message.warning('已下载的目录不会自动改名，切换后可能产生重复目录')
  },
)
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col">
    <span class="font-bold mt-2">下载格式</span>
    <n-radio-group v-model:value="store.config.downloadFormat">
      <n-tooltip placement="top" trigger="click">
        <template #trigger>
          <n-radio value="Jpeg">jpg</n-radio>
        </template>
        1. 有损
        <span class="text-red">(肉眼看不出)</span>
        <br />
        2. 文件体积小
        <br />
        4. 宽高的上限为65534
        <span class="text-red">(某些条漫可能会超过这个上限导致报错)</span>
        <br />
        3. 编码速度最快
        <br />
      </n-tooltip>
      <n-tooltip placement="top" trigger="click">
        <template #trigger>
          <n-radio value="Png">png</n-radio>
        </template>
        1. 无损
        <br />
        2. 文件体积大
        <span class="text-red">(约为jpg的5倍)</span>
        <br />
        3. 编码速度最慢
        <br />
      </n-tooltip>
      <n-tooltip placement="top" trigger="click">
        <template #trigger>
          <n-radio value="Webp">webp</n-radio>
        </template>
        1. 无损
        <br />
        2. 文件体积大
        <span class="text-red">(约为jpg的4倍)</span>
        <br />
        3. 宽高的上限为16383
        <span class="text-red">(某些条漫可能会超过这个上限导致报错)</span>
        <br />
        4. 编码速度较慢
        <br />
      </n-tooltip>
    </n-radio-group>

    <div class="mt-2 flex items-center gap-1">
      <span class="font-bold">下载目录格式</span>
      <button
        type="button"
        class="settings-inline-hint__toggle"
        :aria-expanded="dirHintShowing"
        aria-label="查看下载目录格式说明"
        @click="dirHintShowing = !dirHintShowing">
        ?
      </button>
    </div>
    <div v-if="dirHintShowing" class="settings-inline-hint">
      <div>
        可以用斜杠
        <span class="rounded bg-gray-500 px-1 text-white">/</span>
        来分隔目录层级
      </div>
      <div class="text-orange">至少要有两个层级，最后一层存放章节元数据，倒数第二层存放漫画元数据</div>
      <div class="font-semibold mt-2">可用字段：</div>
      <div class="grid grid-cols-1 gap-x-2 sm:grid-cols-2">
        <div>
          <span class="rounded bg-gray-500 px-1">comic_id</span>
          <span class="ml-2">漫画ID</span>
        </div>
        <div>
          <span class="rounded bg-gray-500 px-1">chapter_id</span>
          <span class="ml-2">章节ID</span>
        </div>
        <div>
          <span class="rounded bg-gray-500 px-1">comic_title</span>
          <span class="ml-2">漫画标题</span>
        </div>
        <div>
          <span class="rounded bg-gray-500 px-1">chapter_title</span>
          <span class="ml-2">章节标题</span>
        </div>
        <div>
          <span class="rounded bg-gray-500 px-1">author</span>
          <span class="ml-2">作者</span>
        </div>
        <div>
          <span class="rounded bg-gray-500 px-1">order</span>
          <span class="ml-2">章节序号</span>
        </div>
      </div>
      <div class="font-semibold mt-2">例如格式</div>
      <div class="format-example w-fit rounded-md bg-gray-200 p-1 text-black">
        {author}/[{author}] {comic_title}({comic_id})/{order} - {chapter_title}
      </div>
      <div class="font-semibold">下载《蓦然回首》第1话会产生三层文件夹，分别是</div>
      <div class="flex flex-wrap gap-1 text-black">
        <span class="w-fit rounded-md bg-gray-200 px-2">藤本树, 藤本タツキ</span>
        <span class="rounded bg-gray-500 px-1 text-white">/</span>
        <span class="w-fit rounded-md bg-gray-200 px-2">[藤本树, 藤本タツキ] 蓦然回首(384524)</span>
        <span class="rounded bg-gray-500 px-1 text-white">/</span>
        <span class="w-fit rounded-md bg-gray-200 px-2">1 - 第1话</span>
      </div>
    </div>
    <n-input
      v-model:value="dirFmt"
      size="small"
      @blur="store.config.dirFmt = dirFmt"
      @keydown.enter="store.config.dirFmt = dirFmt" />

    <div class="mt-2 flex items-center gap-1">
      <span class="font-bold">目录名简繁转换</span>
      <button
        type="button"
        class="settings-inline-hint__toggle"
        :aria-expanded="normHintShowing"
        aria-label="查看目录名简繁转换说明"
        @click="normHintShowing = !normHintShowing">
        ?
      </button>
    </div>
    <div v-if="normHintShowing" class="settings-inline-hint">
      <div>对生成的下载目录名进行简繁中文转换</div>
      <div class="mt-1">
        <span class="rounded bg-gray-500 px-1 text-white">不转换</span>
        <span class="ml-2">保持原样</span>
      </div>
      <div>
        <span class="rounded bg-gray-500 px-1 text-white">简体</span>
        <span class="ml-2">繁体字 → 简体字</span>
      </div>
      <div>
        <span class="rounded bg-gray-500 px-1 text-white">繁体</span>
        <span class="ml-2">简体字 → 繁体字</span>
      </div>
      <div class="mt-1 text-orange">已下载的目录不会自动改名，切换后可能产生重复目录</div>
    </div>
    <n-radio-group v-model:value="store.config.dirNameNormalization" size="small">
      <n-radio-button value="Disabled">不转换</n-radio-button>
      <n-radio-button value="Simplified">简体</n-radio-button>
      <n-radio-button value="Traditional">繁体</n-radio-button>
    </n-radio-group>

    <span class="font-bold mt-2">检查更新</span>
    <div class="flex flex-col gap-2">
      <SettingField label="检查间隔" hint="同一本漫画两次检查的最短间隔，未到期的会直接跳过" suffix="小时">
        <n-input-number
          v-model:value="store.config.comicUpdateCheckMinIntervalHours"
          size="small"
          :min="1"
          :max="720"
          :parse="(x: string) => Number(x)" />
      </SettingField>
      <SettingField
        label="单次检查本数"
        hint="每次最多检查多少本，按最久未检查优先轮转，避免一次性请求过多"
        suffix="本">
        <n-input-number
          v-model:value="store.config.comicUpdateCheckBatchSize"
          size="small"
          :min="1"
          :max="200"
          :parse="(x: string) => Number(x)" />
      </SettingField>
      <SettingField label="每本间隔" hint="检查完一本后等待多久再查下一本，间隔越大对站点越友好" suffix="秒">
        <n-input-number
          v-model:value="store.config.comicUpdateCheckDelaySec"
          size="small"
          :min="1"
          :max="600"
          :parse="(x: string) => Number(x)" />
      </SettingField>
      <SettingField label="手动冷却" hint="两次手动检查之间的最短间隔，避免连续点击" suffix="分钟">
        <n-input-number
          v-model:value="store.config.comicUpdateCheckCooldownMinutes"
          size="small"
          :min="0"
          :max="1440"
          :parse="(x: string) => Number(x)" />
      </SettingField>
      <SettingField label="自动检查间隔" hint="0 表示不自动检查，只在库存页手动触发" suffix="小时">
        <n-input-number
          v-model:value="store.config.comicUpdateCheckAutoHours"
          size="small"
          :min="0"
          :max="168"
          :parse="(x: string) => Number(x)" />
      </SettingField>
    </div>

    <span class="font-bold mt-2">其他</span>
    <n-checkbox class="w-fit" v-model:checked="store.config.shouldDownloadCover">下载封面</n-checkbox>
  </div>
</template>

<style scoped>
.settings-inline-hint__toggle {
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

.settings-inline-hint {
  margin-top: 8px;
  padding: 10px 12px;
  border: 1px solid #e2e8f0;
  border-radius: 10px;
  background: #f8fafc;
  color: #475569;
  font-size: 12px;
  line-height: 1.7;
}

.format-example {
  overflow-wrap: anywhere;
}
</style>
