<script setup lang="ts">
import { ref } from 'vue'
import { useStore } from '../../../store.ts'
import { commands } from '../../../bindings.ts'
import { logout } from '../../../auth.ts'
import { NButton, NInput, NInputGroup, NInputGroupLabel, NInputNumber, NTooltip, useMessage } from 'naive-ui'

const store = useStore()
const message = useMessage()

const currentPassword = ref('')
const newPassword = ref('')
const confirmPassword = ref('')
const changingPassword = ref(false)

async function changePassword() {
  if (currentPassword.value === '') {
    message.error('请输入当前密码')
    return
  }
  if (newPassword.value.length < 8) {
    message.error('新密码至少需要 8 个字符')
    return
  }
  if (newPassword.value !== confirmPassword.value) {
    message.error('两次输入的新密码不一致')
    return
  }
  changingPassword.value = true
  try {
    await commands.authChangePassword(currentPassword.value, newPassword.value)
    currentPassword.value = ''
    newPassword.value = ''
    confirmPassword.value = ''
    message.success('密码已修改，其他设备上的登录已失效')
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '修改密码失败')
  } finally {
    changingPassword.value = false
  }
}

// 数据库备份由后端用 VACUUM INTO 生成一致性快照，浏览器直接下载，10 分钟后自动清理。
function downloadDatabaseBackup() {
  window.open('/api/v1/admin/backup', '_blank')
}

async function logoutSession() {
  store.settingsDialogShowing = false
  await logout()
}
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col gap-2">
    <n-tooltip placement="top" trigger="hover">
      <div>导出目录中超过保留天数的 PDF/CBZ 会被自动清理</div>
      <div>0 表示不自动清理</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">导出文件保留天数</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.exportRetentionDays"
            size="small"
            :min="0"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>下载目录打包后的临时 ZIP 最长保留时间</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">临时 ZIP 保留分钟</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.downloadTempZipTtlMinutes"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>崩溃或异常退出后遗留的`.下载中-*`目录保留时间</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">孤儿临时目录保留小时</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.orphanTempRetentionHours"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>后台清理任务的执行间隔，默认 24 小时</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">维护任务间隔小时</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.maintenanceIntervalHours"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <n-tooltip placement="top" trigger="hover">
      <div>文件日志超过保留天数后自动删除</div>
      <template #trigger>
        <n-input-group class="w-80">
          <n-input-group-label size="small">日志保留天数</n-input-group-label>
          <n-input-number
            class="w-full"
            v-model:value="store.config.logRetentionDays"
            size="small"
            :min="1"
            :parse="(x: string) => Number(x)" />
        </n-input-group>
      </template>
    </n-tooltip>

    <div class="mt-4 border-t border-gray-200 pt-3 dark:border-gray-700">
      <div class="mb-2 font-medium">修改管理员密码</div>
      <div class="flex flex-col gap-2">
        <n-input
          class="w-80"
          v-model:value="currentPassword"
          size="small"
          type="password"
          show-password-on="click"
          placeholder="当前密码" />
        <n-input
          class="w-80"
          v-model:value="newPassword"
          size="small"
          type="password"
          show-password-on="click"
          placeholder="新密码（至少 8 个字符）" />
        <n-input
          class="w-80"
          v-model:value="confirmPassword"
          size="small"
          type="password"
          show-password-on="click"
          placeholder="再次输入新密码" />
        <n-button
          class="w-80"
          size="small"
          type="primary"
          secondary
          :loading="changingPassword"
          @click="changePassword">
          修改密码
        </n-button>
      </div>
      <div class="mt-1 text-xs text-gray-500">修改后其他设备上的登录会立即失效，当前设备保持登录。</div>
    </div>

    <div class="mt-2">
      <n-button size="small" type="primary" secondary @click="downloadDatabaseBackup">下载数据库备份</n-button>
    </div>
    <div class="text-xs text-gray-500">
      备份包含配置、账号、会话和任务记录，不包含漫画与导出文件；恢复时请连同 secrets/jm.key 一起保存。
    </div>
    <div class="text-xs text-gray-500">下载目录、导出目录和数据库路径由部署时的环境变量决定，Web 页面不可修改。</div>

    <div class="mt-4 border-t border-gray-200 pt-3 dark:border-gray-700">
      <div class="mb-2 font-medium">登录状态</div>
      <div class="flex flex-wrap items-center gap-2">
        <n-button size="small" @click="logoutSession">退出登录</n-button>
        <span class="text-xs text-gray-500">退出后当前浏览器需要重新输入账号密码，其他设备不受影响。</span>
      </div>
    </div>
  </div>
</template>
