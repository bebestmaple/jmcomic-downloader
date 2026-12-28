<script setup lang="ts">
import { ref } from 'vue'
import { useStore } from '../../store.ts'
import { NDialog } from 'naive-ui/es/dialog/index'
import { NTabs, NTabPane } from 'naive-ui/es/tabs/index'
import { NModal } from 'naive-ui/es/modal/index'
import { NSelect } from 'naive-ui/es/select/index'
import DownloadSettings from './components/DownloadSettings.vue'
import NetworkSettings from './components/NetworkSettings.vue'
import ExportSettings from './components/ExportSettings.vue'
import ServerSettings from './components/ServerSettings.vue'
import ReaderSettings from './components/ReaderSettings.vue'

const store = useStore()

const showing = defineModel<boolean>('showing', { required: true })

const currentTabName = ref<string>('download_settings')

const tabOptions = [
  { label: '下载相关', value: 'download_settings' },
  { label: '网络相关', value: 'network_settings' },
  { label: '导出相关', value: 'export_settings' },
  { label: '阅读相关', value: 'reader_settings' },
  { label: '服务端', value: 'server_settings' },
]
</script>

<template>
  <n-modal v-if="store.config !== undefined" v-model:show="showing">
    <n-dialog class="settings-dialog" :showIcon="false" @close="showing = false">
      <div class="flex flex-col gap-3">
        <div class="pr-8">
          <h2 class="text-[17px] font-700 tracking-tight text-[#162033]">设置</h2>
          <p class="mt-0.5 text-[11px] text-[#8a94a6]">配置修改后会自动保存到 SQLite，重新打开页面也会保留。</p>
        </div>
        <div class="sm:hidden">
          <div class="mb-1 text-[11px] text-[#8a94a6]">设置分类</div>
          <n-select v-model:value="currentTabName" :options="tabOptions" />
        </div>
        <n-tabs class="settings-tabs" v-model:value="currentTabName" type="line" size="medium" animated>
          <n-tab-pane name="download_settings" tab="下载相关">
            <DownloadSettings />
          </n-tab-pane>
          <n-tab-pane name="network_settings" tab="网络相关">
            <NetworkSettings />
          </n-tab-pane>
          <n-tab-pane name="export_settings" tab="导出相关">
            <ExportSettings />
          </n-tab-pane>
          <n-tab-pane name="reader_settings" tab="阅读相关">
            <ReaderSettings />
          </n-tab-pane>
          <n-tab-pane name="server_settings" tab="服务端">
            <ServerSettings />
          </n-tab-pane>
        </n-tabs>
      </div>
    </n-dialog>
  </n-modal>
</template>
