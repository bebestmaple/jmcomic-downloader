<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useStore } from '../../../store.ts'
import { commands } from '../../../bindings.ts'
import { logout } from '../../../auth.ts'
import { NButton, NInput, NInputNumber, useMessage } from 'naive-ui'
import SettingField from './SettingField.vue'

const store = useStore()
const message = useMessage()

const currentPassword = ref('')
const newPassword = ref('')
const confirmPassword = ref('')
const changingPassword = ref(false)
type StorageBucket = { bytes: number; files: number }
type StorageOverview = { downloads: StorageBucket; exports: StorageBucket; temp: StorageBucket; logs: StorageBucket; readerCache: StorageBucket; database: StorageBucket; secrets: StorageBucket; totalBytes: number; totalFiles: number }
const storage = ref<StorageOverview | null>(null)
const loadingStorage = ref(false)
const cleaningStorage = ref(false)

/** 把字节数格式化为易读的容量文本。 */
function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let value = bytes / 1024
  let index = 0
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024
    index += 1
  }
  return `${value.toFixed(value >= 10 ? 0 : 1)} ${units[index]}`
}

/** 读取各数据目录的存储占用。 */
async function loadStorage() {
  loadingStorage.value = true
  try {
    storage.value = await commands.getStorageOverview()
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '读取存储占用失败')
  } finally {
    loadingStorage.value = false
  }
}

/** 手动触发一次按保留策略的存储清理，并刷新占用概览。 */
async function cleanupStorage() {
  cleaningStorage.value = true
  try {
    const report = await commands.cleanupStorage()
    const total = report.tempFiles + report.exportFiles + report.logFiles + report.readerCacheFiles
    message.success(`清理完成，共移除 ${total} 个文件，释放 ${formatBytes(report.readerCacheFreedBytes)} 阅读缓存`)
    await loadStorage()
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '清理存储失败')
  } finally {
    cleaningStorage.value = false
  }
}

onMounted(loadStorage)

/** 校验并提交管理员密码修改。 */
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

// 完整备份由后端用 VACUUM INTO 生成数据库快照，再与加密密钥一起打包为 ZIP 下载，10 分钟后自动清理。
function downloadDatabaseBackup() {
  window.open('/api/v1/admin/backup', '_blank')
}

/** 退出当前 Web 管理员会话。 */
async function logoutSession() {
  store.settingsDialogShowing = false
  await logout()
}
</script>

<template>
  <div v-if="store.config !== undefined" class="flex flex-col gap-3">
    <div class="flex flex-col gap-2">
      <SettingField
        class="w-full sm:max-w-[440px]"
        label="导出文件保留天数"
        hint="导出目录中超过保留天数的 PDF/CBZ 会被自动清理；0 表示不自动清理">
        <n-input-number
          v-model:value="store.config.exportRetentionDays"
          size="small"
          :min="0"
          :parse="(x: string) => Number(x)" />
      </SettingField>

      <SettingField
        class="w-full sm:max-w-[440px]"
        label="临时 ZIP 保留分钟"
        hint="下载目录打包后的临时 ZIP 最长保留时间">
        <n-input-number
          v-model:value="store.config.downloadTempZipTtlMinutes"
          size="small"
          :min="1"
          :parse="(x: string) => Number(x)" />
      </SettingField>

      <SettingField
        class="w-full sm:max-w-[440px]"
        label="孤儿临时目录保留小时"
        hint="崩溃或异常退出后遗留的 .下载中-* 目录保留时间">
        <n-input-number
          v-model:value="store.config.orphanTempRetentionHours"
          size="small"
          :min="1"
          :parse="(x: string) => Number(x)" />
      </SettingField>

      <SettingField
        class="w-full sm:max-w-[440px]"
        label="维护任务间隔小时"
        hint="后台清理任务的执行间隔，默认 24 小时">
        <n-input-number
          v-model:value="store.config.maintenanceIntervalHours"
          size="small"
          :min="1"
          :parse="(x: string) => Number(x)" />
      </SettingField>

      <SettingField class="w-full sm:max-w-[440px]" label="日志保留天数" hint="文件日志超过保留天数后自动删除">
        <n-input-number
          v-model:value="store.config.logRetentionDays"
          size="small"
          :min="1"
          :parse="(x: string) => Number(x)" />
      </SettingField>
    </div>

    <div class="mt-2 border-t border-gray-200 pt-3 dark:border-gray-700">
      <div class="mb-2 font-medium">修改管理员密码</div>
      <div class="flex flex-col gap-2">
        <n-input
          class="w-full sm:max-w-[360px]"
          v-model:value="currentPassword"
          size="small"
          type="password"
          show-password-on="click"
          placeholder="当前密码" />
        <n-input
          class="w-full sm:max-w-[360px]"
          v-model:value="newPassword"
          size="small"
          type="password"
          show-password-on="click"
          placeholder="新密码（至少 8 个字符）" />
        <n-input
          class="w-full sm:max-w-[360px]"
          v-model:value="confirmPassword"
          size="small"
          type="password"
          show-password-on="click"
          placeholder="再次输入新密码" />
        <n-button
          class="w-full sm:w-[360px]"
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

    <div class="mt-2 border-t border-gray-200 pt-3 dark:border-gray-700">
      <div class="mb-2 flex flex-wrap items-center justify-between gap-2">
        <span class="font-medium">存储占用</span>
        <div class="flex flex-wrap gap-2">
          <n-button size="small" secondary :loading="loadingStorage" @click="loadStorage">刷新</n-button>
          <n-button size="small" type="primary" secondary :loading="cleaningStorage" @click="cleanupStorage">
            清理过期缓存
          </n-button>
        </div>
      </div>
      <div v-if="storage" class="grid grid-cols-2 gap-2 sm:grid-cols-4">
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">下载漫画</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.downloads.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.downloads.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">导出文件</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.exports.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.exports.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">阅读缓存</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.readerCache.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.readerCache.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">临时文件</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.temp.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.temp.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">日志</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.logs.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.logs.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">数据库</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.database.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.database.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">密钥</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.secrets.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.secrets.files }} 个文件</div>
        </div>
        <div class="rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <div class="text-xs text-gray-500">合计</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.totalBytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.totalFiles }} 个文件</div>
        </div>
      </div>
      <div v-else class="text-xs text-gray-500">正在读取存储占用…</div>
      <div class="mt-1 text-xs text-gray-500">
        “清理过期缓存”会按上方保留策略删除过期导出、临时文件、日志和阅读缓存，不影响已下载漫画。
      </div>
    </div>

    <div class="mt-1">
      <n-button class="w-full sm:w-auto" size="small" type="primary" secondary @click="downloadDatabaseBackup">
        下载完整备份
      </n-button>
    </div>
    <div class="text-xs text-gray-500">
      ZIP 包内含 db/jmcomic.db 与 secrets/jm.key（包含配置、账号、会话、任务记录和 JM 凭据密钥），不包含漫画与导出文件；恢复时解压覆盖到 data 目录并重启即可。
    </div>
    <div class="text-xs text-gray-500">下载目录、导出目录和数据库路径由部署时的环境变量决定，Web 页面不可修改。</div>

    <div class="mt-2 border-t border-gray-200 pt-3 dark:border-gray-700">
      <div class="mb-2 font-medium">登录状态</div>
      <div class="flex flex-wrap items-center gap-2">
        <n-button size="small" @click="logoutSession">退出登录</n-button>
        <span class="text-xs text-gray-500">退出后当前浏览器需要重新输入账号密码，其他设备不受影响。</span>
      </div>
    </div>
  </div>
</template>
