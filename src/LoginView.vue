<script setup lang="ts">
import { ref } from 'vue'
import { commands } from './bindings.ts'
import { NAlert, NButton, NCard, NForm, NFormItem, NInput, useMessage } from 'naive-ui'

const emit = defineEmits<{ loggedIn: [] }>()
const message = useMessage()
const username = ref('')
const password = ref('')
const loading = ref(false)
const error = ref('')

async function submit() {
  if (loading.value) return
  error.value = ''
  if (username.value.trim() === '' || password.value === '') {
    error.value = '请输入管理员账号和密码'
    return
  }
  loading.value = true
  try {
    await commands.authLogin(username.value.trim(), password.value)
    message.success('登录成功')
    emit('loggedIn')
  } catch (e: any) {
    error.value = e?.message ?? '登录失败'
  } finally {
    loading.value = false
  }
}
</script>

<template>
  <div class="min-h-screen flex items-center justify-center bg-gray-100 p-4">
    <n-card class="w-96 max-w-full" title="JMComic 自托管">
      <n-form @keydown.enter.prevent="submit">
        <n-form-item label="管理员账号">
          <n-input v-model:value="username" autocomplete="username" placeholder="ADMIN_USERNAME" />
        </n-form-item>
        <n-form-item label="密码">
          <n-input
            v-model:value="password"
            type="password"
            show-password-on="click"
            autocomplete="current-password"
            placeholder="ADMIN_PASSWORD" />
        </n-form-item>
        <n-alert v-if="error" type="error" class="mb-3">{{ error }}</n-alert>
        <n-button type="primary" block :loading="loading" @click="submit">登录</n-button>
      </n-form>
      <div class="mt-3 text-xs text-gray-500">
        单用户自托管模式，首次启动由 ADMIN_USERNAME / ADMIN_PASSWORD 初始化管理员。
      </div>
    </n-card>
  </div>
</template>
