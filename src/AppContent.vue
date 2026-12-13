<script setup lang="tsx">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { commands } from './bindings.ts'
import { NAvatar, NButton, NIcon, NTabPane, NTabs, useMessage } from 'naive-ui'
import LoginDialog from './dialogs/LoginDialog.vue'
import SearchPane from './panes/SearchPane.vue'
import ChapterPane from './panes/ChapterPane/ChapterPane.vue'
import ProgressesPane from './panes/ProgressesPane/ProgressesPane.vue'
import FavoritePane from './panes/FavoritePane.vue'
import AboutDialog from './dialogs/AboutDialog.vue'
import { PhInfo, PhUser, PhClockCounterClockwise, PhSignOut } from '@phosphor-icons/vue'
import DownloadedPane from './panes/DownloadedPane/DownloadedPane.vue'
import { useStore } from './store.ts'
import LogDialog from './dialogs/LogDialog.vue'
import WeeklyPane from './panes/WeeklyPane.vue'

const store = useStore()

const message = useMessage()

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

// 服务端启动时异步用保存的凭据登录 JM，页面可能比它先加载完成；最多重试几次拿用户信息。
async function restoreJmProfile() {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const profile = await commands.getUserProfile()
      if (profile.status === 'ok') {
        store.userProfile = profile.data
        return
      }
    } catch {
      // 忽略：尚未登录或网络错误
    }
    if (store.config?.username === '') {
      return
    }
    await wait(attempt === 0 ? 2000 : 3000)
  }
}

const loginDialogShowing = ref<boolean>(false)
const aboutDialogShowing = ref<boolean>(false)
const logViewerShowing = ref<boolean>(false)

// 配置项较多，输入过程中合并短时间内的连续修改，避免每次按键都写 SQLite。
let saveConfigTimer: number | undefined
watch(
  () => store.config,
  () => {
    if (store.config === undefined) {
      return
    }
    if (saveConfigTimer !== undefined) {
      window.clearTimeout(saveConfigTimer)
    }
    saveConfigTimer = window.setTimeout(async () => {
      if (store.config === undefined) {
        return
      }
      const result = await commands.saveConfig(store.config)
      if (result.status === 'error') {
        console.error(result.error)
        return
      }
      message.success('保存配置成功')
    }, 400)
  },
  { deep: true },
)

onUnmounted(() => {
  if (saveConfigTimer !== undefined) {
    window.clearTimeout(saveConfigTimer)
  }
})

onMounted(async () => {
  // 屏蔽浏览器右键菜单
  document.oncontextmenu = (event) => {
    event.preventDefault()
  }
  // 获取配置
  store.config = await commands.getConfig()
  // 服务端可能已用保存的凭据自动登录 JM，有保存用户名时再尝试恢复前端登录态。
  if (store.config.username !== '') {
    void restoreJmProfile()
  }
})

async function logout() {
  await commands.authLogout()
  window.dispatchEvent(new CustomEvent('jm:auth-required'))
}
</script>

<template>
  <div v-if="store.config !== undefined" class="h-screen flex overflow-hidden">
    <n-tabs class="h-full w-1/2" v-model:value="store.currentTabName" type="line" size="small" animated>
      <n-tab-pane class="h-full overflow-auto p-0!" name="search" tab="搜索" display-directive="show">
        <SearchPane />
      </n-tab-pane>
      <n-tab-pane class="h-full overflow-auto p-0!" name="favorite" tab="收藏夹" display-directive="show">
        <FavoritePane />
      </n-tab-pane>
      <n-tab-pane class="h-full overflow-auto p-0!" name="weekly" tab="每周必看" display-directive="show">
        <WeeklyPane />
      </n-tab-pane>
      <n-tab-pane class="h-full overflow-auto p-0!" name="downloaded" tab="本地库存" display-directive="show">
        <DownloadedPane />
      </n-tab-pane>
      <n-tab-pane class="h-full overflow-auto p-0!" name="chapter" tab="章节详情" display-directive="show">
        <ChapterPane />
      </n-tab-pane>
    </n-tabs>
    <div class="w-1/2 overflow-auto flex flex-col">
      <div class="flex px-2 gap-1">
        <n-button type="primary" @click="loginDialogShowing = true">
          <template #icon>
            <n-icon>
              <PhUser />
            </n-icon>
          </template>
          登录
        </n-button>
        <n-button @click="logViewerShowing = true">
          <template #icon>
            <n-icon size="20">
              <PhClockCounterClockwise />
            </n-icon>
          </template>
          日志
        </n-button>
        <n-button @click="aboutDialogShowing = true">
          <template #icon>
            <n-icon size="20">
              <PhInfo />
            </n-icon>
          </template>
          关于
        </n-button>
        <n-button quaternary @click="logout">
          <template #icon>
            <n-icon size="20">
              <PhSignOut />
            </n-icon>
          </template>
          退出
        </n-button>
        <div v-if="store.userProfile !== undefined" class="flex items-center ml-auto overflow-hidden">
          <n-avatar
            class="flex-shrink-0"
            round
            :size="32"
            :src="store.userProfile.photo"
            fallback-src="https://cdn-msp.18comic.vip/templates/frontend/airav/img/title-png/more-ms-jm.webp?v=2" />
          <span class="whitespace-nowrap text-ellipsis overflow-hidden" :title="store.userProfile.username">
            {{ store.userProfile.username }}
          </span>
        </div>
      </div>
      <ProgressesPane />
    </div>
    <LoginDialog v-model:showing="loginDialogShowing" />
    <AboutDialog v-model:showing="aboutDialogShowing" />
    <LogDialog v-model:showing="logViewerShowing" />
  </div>
</template>

<style scoped>
:global(.n-notification-main__header) {
  @apply break-words;
}

:global(.n-tabs-pane-wrapper) {
  @apply h-full;
}

:deep(.n-tabs-nav) {
  @apply px-2;
}
</style>
