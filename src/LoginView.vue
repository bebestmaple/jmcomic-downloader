<script setup lang="ts">
import { ref } from 'vue'
import { commands } from './bindings.ts'
import type { CurrentUser } from './bindings.ts'
import { NAlert } from 'naive-ui/es/alert/index'
import { NButton } from 'naive-ui/es/button/index'
import { NForm, NFormItem } from 'naive-ui/es/form/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NInput } from 'naive-ui/es/input/index'
import { useMessage } from 'naive-ui/es/message/index'
import { PhLockKey, PhUser } from '@phosphor-icons/vue'
import appIcon from './assets/icon.png'

const emit = defineEmits<{ loggedIn: [user: CurrentUser] }>()
const message = useMessage()
const username = ref('')
const password = ref('')
const loading = ref(false)
const error = ref('')

const version = __APP_VERSION__

/** 提交 Web 管理员登录表单。 */
async function submit() {
  if (loading.value) return
  error.value = ''
  if (username.value.trim() === '' || password.value === '') {
    error.value = '请输入管理员账号和密码'
    return
  }
  loading.value = true
  try {
    const user = await commands.authLogin(username.value.trim(), password.value)
    message.success('登录成功')
    emit('loggedIn', user)
  } catch (e) {
    error.value = e instanceof Error ? e.message : '登录失败，请稍后重试'
  } finally {
    loading.value = false
  }
}
</script>

<template>
  <div
    class="relative flex min-h-screen items-center justify-center overflow-hidden bg-[#f5f6f8] px-4 pt-[calc(2.5rem+env(safe-area-inset-top))] pb-[calc(2.5rem+env(safe-area-inset-bottom))]">
    <div
      class="pointer-events-none absolute -left-24 top-[-120px] h-[360px] w-[360px] rounded-full bg-orange-300/25 blur-3xl" />
    <div
      class="pointer-events-none absolute -right-20 bottom-[-140px] h-[420px] w-[420px] rounded-full bg-sky-300/20 blur-3xl" />
    <div
      class="pointer-events-none absolute inset-0 opacity-[0.35]"
      style="
        background-image:
          linear-gradient(to right, #dbe2ea 1px, transparent 1px),
          linear-gradient(to bottom, #dbe2ea 1px, transparent 1px);
        background-size: 44px 44px;
        mask-image: radial-gradient(ellipse at center, black, transparent 72%);
      " />

    <div class="relative w-full max-w-[420px]">
      <div class="mb-6 flex flex-col items-center text-center">
        <img :src="appIcon" alt="JMComic" class="h-14 w-14 rounded-2xl object-cover shadow-lg shadow-orange-200/60" />
        <div class="mt-3 text-[20px] font-700 tracking-tight text-[#162033]">JMComic</div>
        <div class="mt-1 text-[12px] text-[#8a94a6]">自托管漫画库 · 单用户模式</div>
      </div>

      <div
        class="rounded-3xl border border-white/80 bg-white/95 p-6 shadow-[0_18px_50px_-20px_rgba(15,23,42,0.25)] backdrop-blur sm:p-8">
        <div class="mb-6">
          <h1 class="text-[19px] font-700 tracking-tight text-[#162033]">欢迎回来</h1>
          <p class="mt-1 text-[12px] leading-5 text-[#8a94a6]">使用管理员账号登录后管理下载、库存与导出任务。</p>
        </div>

        <n-form @keydown.enter.prevent="submit">
          <n-form-item label="管理员账号">
            <n-input
              v-model:value="username"
              size="large"
              :input-props="{ autocomplete: 'username' }"
              maxlength="128"
              placeholder="ADMIN_USERNAME">
              <template #prefix>
                <n-icon :size="18" class="text-[#94a3b8]"><PhUser /></n-icon>
              </template>
            </n-input>
          </n-form-item>
          <n-form-item label="密码">
            <n-input
              v-model:value="password"
              size="large"
              type="password"
              show-password-on="click"
              :input-props="{ autocomplete: 'current-password' }"
              maxlength="1024"
              placeholder="ADMIN_PASSWORD">
              <template #prefix>
                <n-icon :size="18" class="text-[#94a3b8]"><PhLockKey /></n-icon>
              </template>
            </n-input>
          </n-form-item>

          <n-alert v-if="error" type="error" class="mb-4" :bordered="false">{{ error }}</n-alert>

          <n-button type="primary" size="large" block :loading="loading" @click="submit">登录</n-button>
        </n-form>

        <p class="mt-5 text-center text-[11px] leading-5 text-[#9aa4b2]">管理员由首次启动的环境变量创建</p>
      </div>

      <div class="mt-5 flex items-center justify-center gap-3 text-[11px] text-[#9aa4b2]">
        <span>数据保存在你的服务器</span>
        <span class="h-1 w-1 rounded-full bg-[#cbd5e1]" />
        <span class="font-mono">v{{ version }}</span>
      </div>
    </div>
  </div>
</template>
