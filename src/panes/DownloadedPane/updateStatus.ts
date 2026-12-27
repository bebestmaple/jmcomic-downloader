import type { Comic, ComicUpdateStatus } from '../../bindings.ts'
import { isChapterLocallyReadable } from '../../utils/chapter.ts'

/**
 * 把时间戳格式化成“多久之前”的简短文案。
 *
 * 只用于展示检查时间，超过 30 天直接给天数，避免出现“5 个月前”这类模糊说法。
 */
export function formatCheckedAgo(checkedAt: number | undefined, nowSeconds: number): string {
  if (checkedAt === undefined || checkedAt <= 0) {
    return '尚未检查'
  }
  const seconds = Math.max(0, nowSeconds - checkedAt)
  if (seconds < 60) {
    return '刚刚检查'
  }
  if (seconds < 3600) {
    return `${Math.floor(seconds / 60)} 分钟前`
  }
  if (seconds < 86_400) {
    return `${Math.floor(seconds / 3600)} 小时前`
  }
  return `${Math.floor(seconds / 86_400)} 天前`
}

/** 取出最近一次检查时间；没有任何记录时返回 `undefined`。 */
export function latestCheckedAt(statuses: Iterable<ComicUpdateStatus>): number | undefined {
  let latest: number | undefined
  for (const status of statuses) {
    if (latest === undefined || status.checkedAt > latest) {
      latest = status.checkedAt
    }
  }
  return latest
}

/**
 * 计算距离下次允许检查还剩多少秒。
 *
 * 服务端同样会校验冷却，这里只用于提前把按钮置灰，减少一次必然失败的请求。
 */
export function cooldownRemaining(
  lastCheckedAt: number | undefined,
  cooldownMinutes: number,
  nowSeconds: number,
): number {
  if (cooldownMinutes <= 0 || lastCheckedAt === undefined || lastCheckedAt <= 0) {
    return 0
  }
  const elapsed = Math.max(0, nowSeconds - lastCheckedAt)
  return Math.max(0, cooldownMinutes * 60 - elapsed)
}

/** 上次检查是否失败；失败的结果不能当作“已是最新”。 */
export function isCheckFailed(status: ComicUpdateStatus | undefined): boolean {
  return status !== undefined && status.error !== null && status.error !== ''
}

/** 统计检查失败的漫画数量。 */
export function countFailed(statuses: Iterable<ComicUpdateStatus>): number {
  let total = 0
  for (const status of statuses) {
    if (isCheckFailed(status)) {
      total += 1
    }
  }
  return total
}

/** 统计一本漫画已经落盘的章节数：目录下载完成或已导出 CBZ 都算。 */
export function localDownloadedChapters(comic: Comic): number {
  return comic.chapterInfos.filter(
    (chapter) => isChapterLocallyReadable(chapter),
  ).length
}

/**
 * 检查结果是否已经过期：检查之后本地又补了章节，`missingChapters` 就不可信了。
 *
 * 过期不删除记录，只在界面提示“待复核”，等下一轮检查覆盖。
 */
export function isStatusStale(status: ComicUpdateStatus | undefined, localChapters: number): boolean {
  if (status === undefined || isCheckFailed(status)) {
    return false
  }
  return status.localChapters !== localChapters
}

/** 卡片角标文案，例如“更新 +3”。 */
export function updateBadgeText(status: ComicUpdateStatus | undefined): string | undefined {
  if (status === undefined || !status.hasUpdate || isCheckFailed(status)) {
    return undefined
  }
  return `更新 +${Math.max(1, status.missingChapters)}`
}

/** 失败角标的悬浮说明：直接给出站点的错误原因。 */
export function failedBadgeTitle(status: ComicUpdateStatus | undefined): string | undefined {
  if (!isCheckFailed(status)) {
    return undefined
  }
  return `上次检查失败：${status?.error ?? ''}`
}

/** 卡片角标的悬浮说明：尽量告诉用户最新章节叫什么。 */
export function updateBadgeTitle(status: ComicUpdateStatus | undefined): string | undefined {
  if (status === undefined || !status.hasUpdate) {
    return undefined
  }
  if (status.latestChapterTitle != null && status.latestChapterTitle !== '') {
    return `站点有 ${status.missingChapters} 章未下载，最新：${status.latestChapterTitle}`
  }
  return `站点有 ${status.missingChapters} 章未下载`
}
