<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import AppContent from './AppContent.vue'
import LoginView from './LoginView.vue'
import { commands } from './bindings.ts'
import { useStore } from './store.ts'
import appIcon from './assets/icon.png'
import { NConfigProvider } from 'naive-ui/es/config-provider/index'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { NModalProvider } from 'naive-ui/es/modal/index'
import { NNotificationProvider } from 'naive-ui/es/notification/index'
import { NSpin } from 'naive-ui/es/spin/index'
import type { GlobalThemeOverrides } from 'naive-ui/es/config-provider/index'

const themeOverrides: GlobalThemeOverrides = {
  common: {
    primaryColor: '#f97316',
    primaryColorHover: '#fb923c',
    primaryColorPressed: '#ea580c',
    primaryColorSuppl: '#fb923c',
    borderRadius: '8px',
    borderRadiusSmall: '6px',
    heightMedium: '36px',
    fontFamily:
      '-apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", sans-serif',
  },
  Button: {
    paddingSmall: '0 9px',
    paddingMedium: '0 14px',
  },
  Radio: {
    buttonColorActive: '#f97316',
    buttonTextColorActive: '#fff',
  },
  Dropdown: {
    borderRadius: '10px',
    padding: '6px 4px',
    optionColorHover: '#fff7ed',
    optionTextColorHover: '#ea580c',
    optionHeightMedium: '34px',
  },
}

const store = useStore()
const checking = ref(true)
const authenticated = ref(false)

/** 启动时检查 Web 会话；失败则回到登录页。 */
async function checkAuth() {
  try {
    const me = await commands.authMe()
    authenticated.value = me !== null
    store.sessionUser = me ?? undefined
  } catch {
    authenticated.value = false
    store.sessionUser = undefined
  } finally {
    checking.value = false
  }
}

/** 登录成功回调：记录当前用户并切换到主界面。 */
function onLoggedIn(user: { id: number; username: string }) {
  store.sessionUser = user
  authenticated.value = true
}

// 服务端会话失效（退出登录、密码被重置、Token 过期）时统一回到登录页。
function onAuthRequired() {
  authenticated.value = false
  store.sessionUser = undefined
}

onMounted(() => {
  window.addEventListener('jm:auth-required', onAuthRequired)
  void checkAuth()
})
onUnmounted(() => {
  window.removeEventListener('jm:auth-required', onAuthRequired)
})
</script>

<template>
  <n-config-provider :theme-overrides="themeOverrides">
    <n-modal-provider>
      <n-notification-provider placement="bottom-right" :max="3">
        <n-message-provider>
          <div v-if="checking" class="flex min-h-screen items-center justify-center bg-[#f5f6f8]">
            <div class="flex flex-col items-center gap-4">
              <img :src="appIcon" alt="JMComic" class="h-14 w-14 rounded-2xl shadow-lg shadow-orange-100" />
              <n-spin size="small" />
              <span class="text-xs text-[#94a3b8]">正在确认登录状态…</span>
            </div>
          </div>
          <login-view v-else-if="!authenticated" @logged-in="onLoggedIn" />
          <app-content v-else />
        </n-message-provider>
      </n-notification-provider>
    </n-modal-provider>
  </n-config-provider>
</template>
