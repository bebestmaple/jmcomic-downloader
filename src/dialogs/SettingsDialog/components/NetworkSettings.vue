<script setup lang="ts">
import { ref, watch } from 'vue'
import { useStore } from '../../../store.ts'
import { NInput } from 'naive-ui/es/input/index'
import { NInputNumber } from 'naive-ui/es/input-number/index'
import { NRadioButton, NRadioGroup } from 'naive-ui/es/radio/index'
import { useMessage } from 'naive-ui/es/message/index'
import SettingField from './SettingField.vue'

const store = useStore()

const message = useMessage()

const proxyHost = ref<string>(store.config?.proxyHost ?? '')
const customApiDomain = ref<string>(store.config?.customApiDomain ?? '')

watch([() => store.config?.apiDomainMode, () => store.config?.customApiDomain], () => {
  message.warning('切换线路后可能需要重新登录')
})
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col gap-3">
    <div>
      <span class="font-bold">下载速度</span>
      <div class="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2">
        <SettingField class="w-full" label="章节并发数">
          <n-input-number
            v-model:value="store.config.chapterConcurrency"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)"
            @update:value="message.success('保存后新的章节任务将按此并发数排队')" />
        </SettingField>

        <SettingField class="w-full" label="每个章节下载完成后休息" suffix="秒">
          <n-input-number
            v-model:value="store.config.chapterDownloadIntervalSec"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </SettingField>

        <SettingField class="w-full" label="图片并发数">
          <n-input-number
            v-model:value="store.config.imgConcurrency"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)"
            @update-value="message.success('保存后新的图片下载将按此并发数排队')" />
        </SettingField>

        <SettingField class="w-full" label="每张图片下载完成后休息" suffix="秒">
          <n-input-number
            v-model:value="store.config.imgDownloadIntervalSec"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </SettingField>

        <SettingField class="w-full" label="下载整个收藏夹的间隔" hint="每处理完一个收藏夹中的漫画后休息" suffix="秒">
          <n-input-number
            v-model:value="store.config.downloadAllFavoritesIntervalSec"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </SettingField>

        <SettingField class="w-full" label="更新库存的间隔" hint="每处理完一个已下载的漫画后休息" suffix="秒">
          <n-input-number
            v-model:value="store.config.updateDownloadedComicsIntervalSec"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </SettingField>

        <SettingField
          class="w-full sm:col-span-2"
          label="下载目录扫描缓存有效期"
          hint="同一目录在有效期内复用一次扫描结果；设为 0 表示每次都重新扫描"
          suffix="秒">
          <n-input-number
            v-model:value="store.config.dirScanCacheTtlSec"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </SettingField>
      </div>
    </div>

    <div>
      <span class="font-bold">API 域名</span>
      <div class="settings-radio-scroll mt-2">
        <n-radio-group v-model:value="store.config.apiDomainMode" size="small">
          <n-radio-button value="Domain1">线路1</n-radio-button>
          <n-radio-button value="Domain2">线路2</n-radio-button>
          <n-radio-button value="Domain3">线路3</n-radio-button>
          <n-radio-button value="Domain4">线路4</n-radio-button>
          <n-radio-button value="Domain5">线路5</n-radio-button>
          <n-radio-button value="Custom">自定义</n-radio-button>
        </n-radio-group>
      </div>
      <SettingField
        v-if="store.config.apiDomainMode === 'Custom'"
        class="mt-2 w-full sm:max-w-[440px]"
        label="自定义 API 域名">
        <n-input
          v-model:value="customApiDomain"
          size="small"
          placeholder="https://example.com"
          @blur="store.config.customApiDomain = customApiDomain"
          @keydown.enter="store.config.customApiDomain = customApiDomain" />
      </SettingField>
    </div>

    <div>
      <span class="font-bold">代理类型</span>
      <div class="settings-radio-scroll mt-2">
        <n-radio-group v-model:value="store.config.proxyMode" size="small">
          <n-radio-button value="System">系统代理</n-radio-button>
          <n-radio-button value="NoProxy">直连</n-radio-button>
          <n-radio-button value="Custom">自定义</n-radio-button>
        </n-radio-group>
      </div>
      <div v-if="store.config.proxyMode === 'Custom'" class="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2">
        <SettingField class="w-full" label="代理主机" hint="只填主机名或 IP，不需要 http://；端口在右侧单独填写">
          <n-input
            v-model:value="proxyHost"
            size="small"
            placeholder="127.0.0.1"
            @blur="store.config.proxyHost = proxyHost"
            @keydown.enter="store.config.proxyHost = proxyHost" />
        </SettingField>
        <SettingField class="w-full" label="代理端口">
          <n-input-number
            v-model:value="store.config.proxyPort"
            size="small"
            placeholder="7890"
            :parse="(x: string) => parseInt(x)" />
        </SettingField>
      </div>
    </div>
  </div>
</template>
