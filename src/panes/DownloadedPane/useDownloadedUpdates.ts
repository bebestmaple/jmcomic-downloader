// 已下载漫画的更新检查状态与事件处理，独立为 composable 以减少页面组件体积。

import { computed, ref } from 'vue'
import { useMessage } from 'naive-ui/es/message/index'
import { commands, type CheckDownloadedUpdatesEvent, type Comic, type ComicUpdateStatus } from '../../bindings.ts'
import { useStore } from '../../store.ts'
import {
  countFailed,
  cooldownRemaining,
  formatCheckedAgo,
  isCheckFailed,
  isStatusStale,
  latestCheckedAt,
  localDownloadedChapters,
} from './updateStatus.ts'

/** 记住本轮检查的开始时间，刷新页面后仍能显示“正在检查”。 */
const CHECK_STORAGE_KEY = 'jm:check-updates-started-at'
/** 兜底：SSE 断线时不会收到 End，10 分钟后自动解除“检查中”状态。 */
const CHECK_WATCHDOG_MS = 10 * 60_000

/** 管理已下载漫画更新检查的状态、轮询结果和进度文案。 */
export function useDownloadedUpdates() {
  const store = useStore()
  const message = useMessage()
  // 更新检查结果按漫画 ID 索引；检查按钮与卡片角标都读这里。
  const updateStatuses = ref<Map<number, ComicUpdateStatus>>(new Map())
  const checking = ref(false)
  const checkProgress = ref<{ current: number; total: number; comicTitle: string } | undefined>(undefined)
  // 相对时间和冷却倒计时每分钟刷新一次，不额外请求服务端。
  const nowSeconds = ref(Math.floor(Date.now() / 1000))
  let clockTimer: number | undefined
  let checkWatchdog: number | undefined

  /** 只有“没失败、且检查后本地章节没变”的结果才算可信的更新。 */
  function isFreshUpdate(comic: Comic): boolean {
    const status = updateStatuses.value.get(comic.id)
    if (status === undefined || status.hasUpdate !== true || isCheckFailed(status)) {
      return false
    }
    return !isStatusStale(status, localDownloadedChapters(comic))
  }

  const updatedCount = computed(() => store.downloadedComics.filter(isFreshUpdate).length)
  const failedCount = computed(() => countFailed(updateStatuses.value.values()))
  const lastCheckedAt = computed(() => latestCheckedAt(updateStatuses.value.values()))
  const lastCheckedText = computed(() => formatCheckedAgo(lastCheckedAt.value, nowSeconds.value))
  const cooldownSeconds = computed(() =>
    cooldownRemaining(lastCheckedAt.value, store.config?.comicUpdateCheckCooldownMinutes ?? 0, nowSeconds.value),
  )
  const cooldownText = computed(() => `${Math.ceil(cooldownSeconds.value / 60)} 分钟后可再次检查`)
  const checkDisabled = computed(() => checking.value || cooldownSeconds.value > 0)

  /** 读取已保存的更新检查结果。 */
  async function loadUpdateStatuses() {
    try {
      const statuses = await commands.getDownloadedUpdates()
      updateStatuses.value = new Map(statuses.map((status) => [status.comicId, status]))
    } catch {
      // 检查结果只影响角标，失败时保持上一次的数据即可。
    }
  }

  /** 恢复刷新页面前仍在运行的检查状态。 */
  function restoreCheckingState() {
    const startedAt = Number(window.sessionStorage.getItem(CHECK_STORAGE_KEY) ?? 0)
    if (startedAt > 0 && Date.now() - startedAt < CHECK_WATCHDOG_MS) {
      checking.value = true
    }
  }

  /** 启动相对时间刷新定时器。 */
  function startClock() {
    clockTimer = window.setInterval(() => {
      nowSeconds.value = Math.floor(Date.now() / 1000)
    }, 60_000)
  }

  /** 停止相对时间刷新定时器。 */
  function stopClock() {
    if (clockTimer !== undefined) {
      window.clearInterval(clockTimer)
      clockTimer = undefined
    }
  }

  /** 清理检查超时兜底定时器。 */
  function clearWatchdog() {
    if (checkWatchdog !== undefined) {
      window.clearTimeout(checkWatchdog)
      checkWatchdog = undefined
    }
  }

  /** 触发一次更新检查；冷却未到时按钮已置灰，这里只兜底提示。 */
  async function runUpdateCheck() {
    if (checking.value) {
      return
    }
    checking.value = true
    checkProgress.value = undefined
    window.sessionStorage.setItem(CHECK_STORAGE_KEY, String(Date.now()))
    clearWatchdog()
    checkWatchdog = window.setTimeout(() => {
      if (checking.value) {
        checking.value = false
        checkProgress.value = undefined
      }
    }, CHECK_WATCHDOG_MS)
    const result = await commands.checkDownloadedUpdates(false)
    if (result.status === 'error') {
      checking.value = false
      window.sessionStorage.removeItem(CHECK_STORAGE_KEY)
      message.error(result.error.message || '触发检查更新失败')
    }
  }

  /** 处理检查更新事件：维护进度、角标和结束提示。 */
  function onCheckEvent(payload: CheckDownloadedUpdatesEvent) {
    switch (payload.event) {
      case 'Start':
        checking.value = true
        checkProgress.value = { current: 0, total: payload.data.total, comicTitle: '' }
        break
      case 'Progress': {
        const {
          current,
          total,
          comicId,
          comicTitle,
          hasUpdate,
          missingChapters,
          remoteChapters,
          localChapters,
          latestChapterTitle,
        } = payload.data
        checkProgress.value = { current, total, comicTitle }
        const next = new Map(updateStatuses.value)
        next.set(comicId, {
          comicId,
          checkedAt: Math.floor(Date.now() / 1000),
          localChapters,
          remoteChapters,
          missingChapters,
          latestChapterTitle,
          hasUpdate,
          error: null,
        })
        updateStatuses.value = next
        break
      }
      case 'End': {
        const { checked, updated, failed, skipped } = payload.data
        checking.value = false
        checkProgress.value = undefined
        window.sessionStorage.removeItem(CHECK_STORAGE_KEY)
        nowSeconds.value = Math.floor(Date.now() / 1000)
        void loadUpdateStatuses()
        if (checked === 0 && failed === 0) {
          message.info(`本轮没有需要检查的漫画（跳过 ${skipped} 本，均在检查间隔内）`)
        } else {
          const suffix = failed > 0 ? `，${failed} 本失败` : ''
          message.success(`检查完成：${checked} 本，${updated} 本有更新${suffix}`)
        }
        break
      }
    }
  }

  return {
    updateStatuses,
    checking,
    checkProgress,
    updatedCount,
    failedCount,
    lastCheckedText,
    cooldownSeconds,
    cooldownText,
    checkDisabled,
    isFreshUpdate,
    loadUpdateStatuses,
    restoreCheckingState,
    startClock,
    stopClock,
    clearWatchdog,
    runUpdateCheck,
    onCheckEvent,
  }
}
