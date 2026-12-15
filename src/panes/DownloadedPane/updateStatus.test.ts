import { describe, expect, it } from 'vitest'
import type { ComicUpdateStatus } from '../../bindings.ts'
import {
  cooldownRemaining,
  countFailed,
  failedBadgeTitle,
  formatCheckedAgo,
  isCheckFailed,
  isStatusStale,
  latestCheckedAt,
  localDownloadedChapters,
  updateBadgeText,
  updateBadgeTitle,
} from './updateStatus.ts'

/** 构造一条检查结果，未指定的字段用默认值补齐。 */
function status(overrides: Partial<ComicUpdateStatus>): ComicUpdateStatus {
  return {
    comicId: 1,
    checkedAt: 1_000,
    localChapters: 1,
    remoteChapters: 1,
    missingChapters: 0,
    latestChapterTitle: null,
    hasUpdate: false,
    error: null,
    ...overrides,
  }
}

describe('更新检查展示辅助', () => {
  it('按时间跨度给出紧凑的相对时间', () => {
    // 用真实量级的时间戳，避免减法出现负数被当成“尚未检查”。
    const now = 1_700_000_000
    expect(formatCheckedAgo(undefined, now)).toBe('尚未检查')
    expect(formatCheckedAgo(0, now)).toBe('尚未检查')
    expect(formatCheckedAgo(now - 10, now)).toBe('刚刚检查')
    expect(formatCheckedAgo(now - 120, now)).toBe('2 分钟前')
    expect(formatCheckedAgo(now - 7_200, now)).toBe('2 小时前')
    expect(formatCheckedAgo(now - 2 * 86_400, now)).toBe('2 天前')
    // 时钟回拨导致的负数不能显示成“负分钟前”。
    expect(formatCheckedAgo(now + 60, now)).toBe('刚刚检查')
  })

  it('统计有更新的本数并取最近检查时间', () => {
    const list = [
      status({ comicId: 1, hasUpdate: true, checkedAt: 100 }),
      status({ comicId: 2, checkedAt: 300 }),
      status({ comicId: 3, hasUpdate: true, checkedAt: 200 }),
    ]
    expect(latestCheckedAt(list)).toBe(300)
    expect(latestCheckedAt([])).toBeUndefined()
  })

  it('冷却剩余秒数随时间递减', () => {
    expect(cooldownRemaining(undefined, 10, 1_000)).toBe(0)
    expect(cooldownRemaining(0, 10, 1_000)).toBe(0)
    expect(cooldownRemaining(1_000, 0, 1_000)).toBe(0)
    expect(cooldownRemaining(1_000, 10, 1_000)).toBe(600)
    expect(cooldownRemaining(1_000, 10, 1_300)).toBe(300)
    expect(cooldownRemaining(1_000, 10, 1_900)).toBe(0)
  })

  it('角标只在有更新时出现，并带出章节数', () => {
    expect(updateBadgeText(undefined)).toBeUndefined()
    expect(updateBadgeText(status({}))).toBeUndefined()
    expect(updateBadgeText(status({ hasUpdate: true, missingChapters: 3 }))).toBe('更新 +3')
    // 数据异常时至少显示 +1，避免出现“更新 +0”。
    expect(updateBadgeText(status({ hasUpdate: true, missingChapters: 0 }))).toBe('更新 +1')
  })

  it('检查失败单独计数，并且不冒充“有更新”', () => {
    const failed = status({ hasUpdate: false, error: '请求超时' })
    expect(isCheckFailed(failed)).toBe(true)
    expect(isCheckFailed(status({}))).toBe(false)
    expect(isCheckFailed(undefined)).toBe(false)
    expect(countFailed([failed, status({}), status({ error: '' })])).toBe(1)
    // 失败的结果即使残留 hasUpdate 也不显示更新角标，避免误导用户去下载。
    expect(updateBadgeText(status({ hasUpdate: true, missingChapters: 2, error: '网络错误' }))).toBeUndefined()
    expect(failedBadgeTitle(failed)).toBe('上次检查失败：请求超时')
    expect(failedBadgeTitle(status({}))).toBeUndefined()
  })

  it('本地章节变化后检查结果标记为过期', () => {
    const fresh = status({ localChapters: 2, hasUpdate: true, missingChapters: 1 })
    expect(isStatusStale(fresh, 2)).toBe(false)
    expect(isStatusStale(fresh, 3)).toBe(true)
    expect(isStatusStale(undefined, 3)).toBe(false)
    // 失败结果另有“检查失败”提示，不再叠加过期标记。
    expect(isStatusStale(status({ error: '超时', localChapters: 1 }), 5)).toBe(false)
  })

  it('按落盘与导出状态统计本地章节', () => {
    const comic = {
      chapterInfos: [
        { chapterDownloadDir: '/a', isCbzExported: false },
        { chapterDownloadDir: null, isCbzExported: true },
        { chapterDownloadDir: null, isCbzExported: false },
      ],
    } as never
    expect(localDownloadedChapters(comic)).toBe(2)
  })

  it('角标说明优先展示最新章节标题', () => {
    expect(updateBadgeTitle(status({}))).toBeUndefined()
    expect(
      updateBadgeTitle(status({ hasUpdate: true, missingChapters: 2, latestChapterTitle: '第9话' })),
    ).toBe('站点有 2 章未下载，最新：第9话')
    expect(updateBadgeTitle(status({ hasUpdate: true, missingChapters: 1 }))).toBe(
      '站点有 1 章未下载',
    )
  })
})