<script setup lang="ts">
import { ref } from 'vue'
import { commands } from '../bindings.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NDialog } from 'naive-ui/es/dialog/index'
import { NForm } from 'naive-ui/es/form/index'
import { NModal } from 'naive-ui/es/modal/index'
import { NTooltip } from 'naive-ui/es/tooltip/index'
import { useMessage } from 'naive-ui/es/message/index'
import FloatLabelInput from '../components/FloatLabelInput.vue'
import { useStore } from '../store.ts'

const store = useStore()

const message = useMessage()

const showing = defineModel<boolean>('showing', { required: true })

const username = ref<string>(store.config?.username ?? '')
const password = ref<string>(store.config?.password ?? '')
const remember = ref<boolean>(username.value !== '')

/** 校验输入并登录 JM 账号；成功后刷新脱敏配置。 */
async function onLogin() {
  if (store.config === undefined) {
    return
  }
  if (username.value === '') {
    message.error('请输入用户名')
    return
  }
  if (password.value === '') {
    message.error('请输入密码')
    return
  }

  const result = await commands.login(username.value, password.value, remember.value)
  if (result.status === 'error') {
    console.error(result.error)
    message.error((result.error as { message?: string })?.message ?? '登录 JM 失败')
    return
  }
  store.userProfile = result.data
  message.success('登录成功')
  if (remember.value) {
    // 凭据已由登录接口加密写入数据库，这里只同步脱敏后的配置用于显示。
    store.config = await commands.getConfig()
  }
  showing.value = false
}

/** 清除已保存的 JM 用户名和密码。 */
async function clearUsernameAndPasswordInConfig() {
  try {
    // 后端把空密码解释为“保持原密码”，所以必须调用专门的清除接口。
    store.config = await commands.jmClearCredentials()
    store.userProfile = undefined
    username.value = ''
    password.value = ''
    remember.value = false
    message.success('已清除保存的 JM 用户名和密码，并退出 JM 登录')
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '清除失败')
  }
}
</script>

<template>
  <n-modal v-model:show="showing">
    <n-dialog
      style="width: min(92vw, 440px)"
      :showIcon="false"
      title="登录 JM 账号"
      positive-text="登录"
      @positive-click="onLogin"
      @close="showing = false">
      <n-form @keydown.enter.prevent="onLogin">
        <div class="flex flex-col gap-3">
          <p class="text-[11px] leading-5 text-[#8a94a6]">
            登录只会用于获取收藏夹、观看记录等账号数据，不影响管理员登录。
          </p>
          <FloatLabelInput label="用户名" v-model:value="username" />
          <FloatLabelInput label="密码" v-model:value="password" type="password" />
          <div class="flex flex-wrap items-center justify-between gap-2">
            <n-tooltip>
              用户名和密码将加密保存在服务端数据库中
              <template #trigger>
                <n-checkbox v-model:checked="remember">记住我</n-checkbox>
              </template>
            </n-tooltip>
            <n-button type="primary" size="small" quaternary @click="clearUsernameAndPasswordInConfig">
              清除已保存的凭据
            </n-button>
          </div>
        </div>
      </n-form>
    </n-dialog>
  </n-modal>
</template>
