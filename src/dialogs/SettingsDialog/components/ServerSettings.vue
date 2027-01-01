<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useStore } from '../../../store.ts'
import { commands } from '../../../bindings.ts'
import type { BackupArchiveInfo, StorageOverview } from '../../../bindings.ts'
import { formatBytes } from '../../../utils/formatBytes.ts'
import { logout } from '../../../auth.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NInput } from 'naive-ui/es/input/index'
import { NInputNumber } from 'naive-ui/es/input-number/index'
import { NSwitch } from 'naive-ui/es/switch/index'
import { useMessage } from 'naive-ui/es/message/index'
import SettingField from './SettingField.vue'

const store = useStore()
const message = useMessage()

const currentPassword = ref('')
const newPassword = ref('')
const confirmPassword = ref('')
const changingPassword = ref(false)
const storage = ref<StorageOverview | null>(null)
const loadingStorage = ref(false)
const cleaningStorage = ref(false)
const storedBackups = ref<BackupArchiveInfo[]>([])
const loadingBackups = ref(false)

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

/** 读取自动备份与恢复前快照列表。 */
async function loadStoredBackups() {
  loadingBackups.value = true
  try {
    storedBackups.value = await commands.listStoredBackups()
  } catch (error) {
    message.error((error as { message?: string })?.message ?? '读取备份列表失败')
  } finally {
    loadingBackups.value = false
  }
}

/** 格式化备份修改时间。 */
function formatBackupTime(modifiedAt: number): string {
  if (!Number.isFinite(modifiedAt) || modifiedAt <= 0) {
    return '-'
  }
  return new Date(modifiedAt * 1000).toLocaleString('zh-CN', { hour12: false })
}

onMounted(() => {
  void loadStorage()
  void loadStoredBackups()
})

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
        hint="未读完的 .在线阅读中-* 暂存及异常遗留的 .下载中-* 目录保留时间">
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
          <div class="text-xs text-gray-500">在线阅读暂存</div>
          <div class="text-sm font-medium">{{ formatBytes(storage.onlineStaging.bytes) }}</div>
          <div class="text-xs text-gray-500">{{ storage.onlineStaging.files }} 个文件</div>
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
      <div
        v-if="storage && storage.disk"
        class="mt-3 rounded border px-3 py-2"
        :class="
          storage.disk.lowSpace
            ? 'border-red-200 bg-red-50 dark:border-red-800 dark:bg-red-950/30'
            : 'border-gray-200 dark:border-gray-700'
        ">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="text-xs text-gray-500">下载目录所在磁盘</span>
          <span class="text-xs font-medium" :class="storage.disk.lowSpace ? 'text-red-600' : 'text-emerald-600'">
            {{ storage.disk.lowSpace ? '空间不足' : '空间充足' }}
          </span>
        </div>
        <div class="mt-1 text-sm font-medium">
          可用 {{ formatBytes(storage.disk.availableBytes) }} / 共 {{ formatBytes(storage.disk.totalBytes) }}
          <span class="text-xs font-normal text-gray-500">（可用 {{ storage.disk.availablePercent }}%）</span>
        </div>
        <div class="mt-1.5 h-1.5 overflow-hidden rounded-full bg-gray-200 dark:bg-gray-700">
          <div
            class="h-full rounded-full transition-all"
            :class="storage.disk.lowSpace ? 'bg-red-500' : 'bg-emerald-500'"
            :style="{ width: `${100 - storage.disk.availablePercent}%` }" />
        </div>
        <div v-if="storage.disk.lowSpace" class="mt-1 text-xs text-red-600">
          磁盘可用空间低于 10% 或 5 GB，建议清理过期缓存或删除不需要的已下载漫画。
        </div>
      </div>
      <div class="mt-1 text-xs text-gray-500">
        “清理过期缓存”会按上方保留策略删除过期导出、临时文件、日志和阅读缓存，不影响已下载漫画；未读完的在线阅读暂存超过保留时间后会按孤儿临时目录清理。统计结果缓存
        60 秒，清理缓存、删除漫画或在线阅读整章落盘后会立即刷新。
      </div>
    </div>

    <div class="mt-2 border-t border-gray-200 pt-3 dark:border-gray-700">
      <div class="mb-2 font-medium">自动备份</div>
      <div class="flex flex-col gap-2">
        <SettingField
          class="w-full sm:max-w-[440px]"
          label="启用自动备份"
          hint="按间隔在后台把数据库和密钥打包保存到数据目录的 backups 文件夹，服务重启后会检查是否到期">
          <n-switch v-model:value="store.config.autoBackupEnabled" size="small" />
        </SettingField>
        <SettingField
          class="w-full sm:max-w-[440px]"
          label="自动备份间隔小时"
          :hint="`默认 24 小时，范围 1-720${store.config.autoBackupEnabled ? '' : '；启用自动备份后生效'}`">
          <n-input-number
            v-model:value="store.config.autoBackupIntervalHours"
            size="small"
            :min="1"
            :max="720"
            :disabled="!store.config.autoBackupEnabled"
            :parse="(x: string) => Number(x)" />
        </SettingField>
        <SettingField
          class="w-full sm:max-w-[440px]"
          label="自动备份保留份数"
          :hint="`默认保留最近 7 份自动备份；恢复前快照最多保留 5 份${store.config.autoBackupEnabled ? '' : '；启用自动备份后生效'}`">
          <n-input-number
            v-model:value="store.config.autoBackupRetentionCount"
            size="small"
            :min="1"
            :max="60"
            :disabled="!store.config.autoBackupEnabled"
            :parse="(x: string) => Number(x)" />
        </SettingField>
      </div>

      <div class="mt-3 flex flex-wrap items-center justify-between gap-2">
        <span class="text-xs text-gray-600">已保存到 backups 目录的备份（{{ storedBackups.length }}）</span>
        <n-button size="small" secondary :loading="loadingBackups" @click="loadStoredBackups">刷新列表</n-button>
      </div>
      <div v-if="storedBackups.length === 0" class="mt-1 text-xs text-gray-500">
        暂无自动备份或恢复前快照；开启自动备份并到达间隔后会出现在这里。
      </div>
      <div v-else class="mt-1 flex max-h-[200px] flex-col gap-1.5 overflow-auto pr-1">
        <div
          v-for="backup in storedBackups"
          :key="backup.name"
          class="flex flex-wrap items-center gap-2 rounded border border-gray-200 px-2 py-1.5 dark:border-gray-700">
          <span
            class="shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium"
            :class="
              backup.kind === 'auto'
                ? 'bg-sky-50 text-sky-700 dark:bg-sky-950/50 dark:text-sky-300'
                : 'bg-amber-50 text-amber-700 dark:bg-amber-950/50 dark:text-amber-300'
            ">
            {{ backup.kind === 'auto' ? '自动备份' : '恢复前快照' }}
          </span>
          <span class="min-w-0 flex-1 truncate font-mono text-[11px]" :title="backup.name">{{ backup.name }}</span>
          <span class="shrink-0 text-[11px] text-gray-500">{{ formatBytes(backup.sizeBytes) }}</span>
          <span class="shrink-0 text-[11px] text-gray-500">{{ formatBackupTime(backup.modifiedAt) }}</span>
          <a
            class="shrink-0 text-[11px] font-medium text-orange-600 hover:underline"
            :href="`/api/v1/admin/backups/${encodeURIComponent(backup.name)}`"
            target="_blank"
            rel="noopener">
            下载
          </a>
        </div>
      </div>
    </div>

    <div class="mt-1">
      <n-button class="w-full sm:w-auto" size="small" type="primary" secondary @click="downloadDatabaseBackup">
        下载完整备份
      </n-button>
    </div>
    <div class="mt-1 space-y-1 text-xs text-gray-500">
      <div>
        ZIP 包内含 manifest.json、db/jmcomic.db 与 secrets/jm.key（包含配置、账号、会话、任务记录和 JM
        凭据密钥），不包含漫画与导出文件。
      </div>
      <div>
        恢复推荐：先停止 jmcomic 服务容器（例如 docker compose stop，只停容器，不需要关闭 Docker 服务），再到宿主机
        compose 目录执行
        <code class="rounded bg-gray-100 px-1 py-0.5 text-[11px] dark:bg-gray-800">
          docker compose run --rm jmcomic restore-backup /data/备份.zip
        </code>
        ； 一次性恢复容器会校验归档、自动在 backups 目录生成一份恢复前快照（pre-restore-*.zip，最多保留 5
        份），再原子替换数据。若用 NAS 界面不便执行命令，停掉 jmcomic 容器后手动把 ZIP 内的 db/、secrets/ 解压覆盖到
        data 目录，再启动即可；建议操作前先下载或复制一份当前备份。
      </div>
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
