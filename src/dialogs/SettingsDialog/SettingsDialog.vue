<script setup lang="ts">
import { ref } from 'vue'
import { useStore } from '../../store.ts'
import { NDialog, NTabs, NTabPane, NModal } from 'naive-ui'
import DownloadSettings from './components/DownloadSettings.vue'
import NetworkSettings from './components/NetworkSettings.vue'
import ExportSettings from './components/ExportSettings.vue'
import ServerSettings from './components/ServerSettings.vue'

const store = useStore()

const showing = defineModel<boolean>('showing', { required: true })

const currentTabName = ref<string>('download_settings')
</script>

<template>
  <n-modal v-if="store.config !== undefined" v-model:show="showing">
    <n-dialog class="w-140!" :showIcon="false" content-style="" @close="showing = false">
      <div class="flex flex-col gap-row-2">
        <n-tabs class="h-full" v-model:value="currentTabName" type="line" size="small" animated>
          <n-tab-pane name="download_settings" tab="下载相关">
            <DownloadSettings />
          </n-tab-pane>
          <n-tab-pane name="network_settings" tab="网络相关">
            <NetworkSettings />
          </n-tab-pane>
          <n-tab-pane name="export_settings" tab="导出相关">
            <ExportSettings />
          </n-tab-pane>
          <n-tab-pane name="server_settings" tab="服务端">
            <ServerSettings />
          </n-tab-pane>
        </n-tabs>
      </div>
    </n-dialog>
  </n-modal>
</template>
