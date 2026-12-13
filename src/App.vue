<script setup lang="ts">
// This starter template is using Vue 3 <script setup> SFCs
// Check out https://vuejs.org/api/sfc-script-setup.html#script-setup
import { onMounted, onUnmounted, ref } from 'vue'
import AppContent from './AppContent.vue'
import LoginView from './LoginView.vue'
import { commands } from './bindings.ts'
import {
  GlobalThemeOverrides,
  NConfigProvider,
  NMessageProvider,
  NModalProvider,
  NNotificationProvider,
  NSpin,
} from 'naive-ui'

const themeOverrides: GlobalThemeOverrides = {
  common: {
    primaryColor: '#FF7A00',
    primaryColorHover: '#FFB152',
    primaryColorPressed: '#D96200',
    primaryColorSuppl: '#FFB152',
    borderRadius: '4px',
    borderRadiusSmall: '3px',
    heightMedium: '32px',
  },
  Button: {
    paddingSmall: '0 8px',
    paddingMedium: '0 12px',
  },
  Radio: {
    buttonColorActive: '#FF7A00',
    buttonTextColorActive: '#FFF',
  },
  Dropdown: {
    borderRadius: '5px',
    padding: '6px 2px',
    optionColorHover: '#FF7A00',
    optionTextColorHover: '#FFF',
    optionHeightMedium: '28px',
  },
}

const checking = ref(true)
const authenticated = ref(false)

async function checkAuth() {
  try {
    const me = await commands.authMe()
    authenticated.value = me !== null
  } catch {
    authenticated.value = false
  } finally {
    checking.value = false
  }
}

function onAuthRequired() {
  authenticated.value = false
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
          <div v-if="checking" class="min-h-screen flex items-center justify-center">
            <n-spin size="large" />
          </div>
          <login-view v-else-if="!authenticated" @logged-in="authenticated = true" />
          <app-content v-else />
        </n-message-provider>
      </n-notification-provider>
    </n-modal-provider>
  </n-config-provider>
</template>
