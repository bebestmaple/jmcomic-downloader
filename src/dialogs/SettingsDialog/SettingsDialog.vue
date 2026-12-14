<script setup lang="ts">
import { ref } from 'vue'
import { useStore } from '../../store.ts'
import { NDialog, NTabs, NTabPane, NModal } from 'naive-ui'
import DownloadSettings from './components/DownloadSettings.vue'
import NetworkSettings from './components/NetworkSettings.vue'
import ExportSettings from './components/ExportSettings.vue'
import ServerSettings from './components/ServerSettings.vue'
import ReaderSettings from './components/ReaderSettings.vue'

const store = useStore()

const showing = defineModel<boolean>('showing', { required: true })

const currentTabName = ref<string>('download_settings')
</script>

<template>
  <n-modal v-if="store.config !== undefined" v-model:show="showing">
    <n-dialog
      style="width: min(92vw, 760px)"
      content-style="max-height: 78vh; overflow: auto;"
      :showIcon="false"
      @close="showing = false">
      <div class="flex flex-col gap-3">
        <div class="pr-8">
          <h2 class="text-[17px] font-700 tracking-tight text-[#162033]">设置</h2>
          <p class="mt-0.5 text-[11px] text-[#8a94a6]">配置修改后会自动保存到 SQLite，重新打开页面也会保留。</p>
        </div>
        <n-tabs class="h-full" v-model:value="currentTabName" type="line" size="medium" animated>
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
