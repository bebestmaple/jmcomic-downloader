// 阅读进度保存 composable：串行队列、防抖提交、显式标记已读/未读与卸载补交。

import type { Ref } from 'vue'
import { useMessage } from 'naive-ui/es/message/index'
import { commands, type Comic, type PageInfo } from '../../bindings.ts'
import { useStore } from '../../store.ts'
import { ReadingProgressSaveQueue, type ReadingProgressSnapshot } from './progressSaveQueue.ts'

export type ProgressOverride = { page: number; completed: boolean }

/** 保存指定章节进度，同时记录漫画名称与章节标题供书架续读。 */
export function saveChapterProgress(
  targetComic: Comic,
  chapterId: number,
  targetPage: number,
  targetPageCount: number,
  targetCompleted: boolean,
  keepalive = false,
) {
  const chapterTitle = targetComic.chapterInfos.find((chapter) => chapter.chapterId === chapterId)?.chapterTitle
  return commands.saveReadingProgress(
    targetComic.id,
    chapterId,
    targetPage,
    targetPageCount,
    targetCompleted,
    targetComic.name,
    chapterTitle,
    keepalive,
  )
}

export function useReaderProgress(params: {
  page: Ref<number>
  pages: Ref<PageInfo[]>
  progressOverride: Ref<ProgressOverride | undefined>
}) {
  const { page, pages, progressOverride } = params
  const store = useStore()
  const message = useMessage()
  let saveTimer: number | undefined
  // 阅读进度写入串行执行，后排队的最新快照覆盖旧快照，避免慢请求晚到覆盖新进度。
  // 队列同时记住最近快照：浏览器后退先清空会话再卸载组件时也能补交未落盘的进度。
  const progressSaveQueue = new ReadingProgressSaveQueue((snapshot, keepalive) =>
    saveChapterProgress(
      snapshot.comic,
      snapshot.chapterId,
      snapshot.page,
      snapshot.pageCount,
      snapshot.completed,
      keepalive,
    ),
  )

  /** 采集当前会话的阅读进度快照；会话不存在时返回 undefined。 */
  function captureProgressSnapshot(completed?: boolean): ReadingProgressSnapshot | undefined {
    const activeSession = store.readerSession
    if (activeSession === undefined || pages.value.length === 0) {
      return undefined
    }
    const override = progressOverride.value
    return {
      comic: activeSession.comic,
      chapterId: activeSession.chapterId,
      page: completed === true ? pages.value.length : (override?.page ?? page.value),
      pageCount: pages.value.length,
      completed: completed ?? override?.completed ?? page.value >= pages.value.length,
    }
  }

  /** 防抖安排一次阅读进度保存。 */
  function scheduleSave() {
    const snapshot = captureProgressSnapshot()
    if (snapshot !== undefined) {
      progressSaveQueue.remember(snapshot)
    }
    if (saveTimer !== undefined) {
      window.clearTimeout(saveTimer)
    }
    saveTimer = window.setTimeout(() => {
      saveTimer = undefined
      void persistProgress()
    }, 900)
  }

  /** 采集并排队保存当前阅读进度。 */
  function persistProgress(completed?: boolean, keepalive = false): Promise<void> {
    const snapshot = captureProgressSnapshot(completed)
    if (snapshot === undefined) {
      return progressSaveQueue.whenIdle()
    }
    return progressSaveQueue.persist(snapshot, keepalive)
  }

  /** 立即保存进度，用于关闭阅读器、页面隐藏或刷新。 */
  async function flushProgress(completed?: boolean, keepalive = false) {
    if (saveTimer !== undefined) {
      window.clearTimeout(saveTimer)
      saveTimer = undefined
    }
    await persistProgress(completed, keepalive)
  }

  /** 把当前章节标记为已读。 */
  async function markRead() {
    const activeSession = store.readerSession
    if (activeSession === undefined || pages.value.length === 0) {
      return
    }
    try {
      await flushProgress()
      await saveChapterProgress(
        activeSession.comic,
        activeSession.chapterId,
        pages.value.length,
        pages.value.length,
        true,
      )
      // 用户显式标记后，关闭阅读器时不能被“当前页自动完成”逻辑覆盖。
      progressOverride.value = { page: pages.value.length, completed: true }
      message.success('已标记本话为已读')
    } catch (reason) {
      message.error(reason instanceof Error ? reason.message : '标记失败')
    }
  }

  /** 把当前章节标记为未读。 */
  async function markUnread() {
    const activeSession = store.readerSession
    if (activeSession === undefined || pages.value.length === 0) {
      return
    }
    try {
      await flushProgress()
      await saveChapterProgress(activeSession.comic, activeSession.chapterId, 0, pages.value.length, false)
      // 保持 page=0 的未读状态，避免关闭阅读器时把当前最后一页重新写成已读。
      progressOverride.value = { page: 0, completed: false }
      message.success('已标记本话为未读')
    } catch (reason) {
      message.error(reason instanceof Error ? reason.message : '标记失败')
    }
  }

  /** 卸载时若仍有防抖中的进度，立即用最近快照补交一次。 */
  function flushPendingOnUnmount(): void {
    if (saveTimer !== undefined) {
      // 浏览器后退会先清空 readerSession 再卸载组件，这里用最近快照补交防抖中的进度。
      window.clearTimeout(saveTimer)
      saveTimer = undefined
      void progressSaveQueue.flushLatest(true)
    }
  }

  return {
    scheduleSave,
    persistProgress,
    flushProgress,
    markRead,
    markUnread,
    flushPendingOnUnmount,
  }
}
