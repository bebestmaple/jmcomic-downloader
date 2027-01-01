<template>
  <span v-if="false" aria-hidden="true" />
</template>

<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue'
import { commands, events, type Comic, type ExportCbzEvent, type ExportPdfEvent } from '../bindings.ts'
import { useStore } from '../store.ts'
import type { ExportProgressData } from '../types.ts'

const store = useStore()

let unListenDownloadEvent: (() => void) | undefined
let unListenOnlineChapterFinalizedEvent: (() => void) | undefined
let unListenExportCbzEvent: (() => void) | undefined
let unListenExportPdfEvent: (() => void) | undefined
// 在线阅读连续落盘并转为正式下载时，同一本漫画合并为排队同步，避免旧响应覆盖新状态。
const pendingFinalizedComicIds = new Set<number>()
const syncingFinalizedComicIds = new Set<number>()

// 全局任务监听器：页面切换不会丢失下载事件，顶部导航和任务页共用同一份进度状态
async function loadTaskSnapshot() {
  const tasks = await commands.getDownloadTasks()
  store.progresses.clear()
  for (const task of tasks) {
    store.progresses.set(task.chapterInfo.chapterId, {
      ...task,
      percentage: task.totalImgCount > 0 ? (task.downloadedImgCount / task.totalImgCount) * 100 : 0,
      indicator: task.state === 'Completed' ? '下载完成' : task.state === 'Failed' ? '下载失败' : '排队中',
      errorReason: task.errorReason ?? null,
    })
  }
}

onMounted(async () => {
  await loadTaskSnapshot()
  window.addEventListener('jm:resync', loadTaskSnapshot)

  unListenOnlineChapterFinalizedEvent = await events.onlineChapterFinalizedEvent.listen(
    ({ payload: { event, data } }) => {
      if (event === 'Finalized') {
        scheduleOnlineChapterSync(data.comicId)
      }
    },
  )

  unListenExportCbzEvent = await events.exportCbzEvent.listen(({ payload }) => {
    handleExportCbzEvent(payload)
  })

  unListenExportPdfEvent = await events.exportPdfEvent.listen(({ payload }) => {
    handleExportPdfEvent(payload)
  })

  unListenDownloadEvent = await events.downloadEvent.listen(async ({ payload: { event, data } }) => {
    if (event === 'Speed') {
      store.downloadSpeed = data.speed
      return
    }

    if (event === 'Sleeping') {
      const progressData = store.progresses.get(data.chapterId)
      if (progressData !== undefined) {
        progressData.indicator = `将在${data.remainingSec}秒后继续下载`
      }
      return
    }

    if (event === 'TaskCreate') {
      const { chapterInfo, downloadedImgCount, totalImgCount } = data
      store.progresses.set(chapterInfo.chapterId, {
        ...data,
        percentage: 0,
        indicator: `排队中 ${downloadedImgCount}/${totalImgCount}`,
        errorReason: null,
      })
      return
    }

    if (event === 'TaskDelete') {
      store.progresses.delete(data.chapterId)
      return
    }

    if (event !== 'TaskUpdate') {
      return
    }

    const { chapterId, state, downloadedImgCount, totalImgCount, errorReason } = data
    const progressData = store.progresses.get(chapterId)
    if (progressData === undefined) {
      return
    }

    progressData.state = state
    progressData.downloadedImgCount = downloadedImgCount
    progressData.totalImgCount = totalImgCount
    progressData.errorReason = state === 'Failed' ? (errorReason ?? null) : null

    if (state === 'Completed') {
      progressData.chapterInfo.isDownloaded = true
      await syncAfterLibraryChanged(progressData.comicId)
    }

    progressData.percentage = totalImgCount > 0 ? (downloadedImgCount / totalImgCount) * 100 : 0

    let indicator = ''
    if (state === 'Pending') {
      indicator = '排队中'
    } else if (state === 'Downloading') {
      indicator = '下载中'
    } else if (state === 'Paused') {
      indicator = '已暂停'
    } else if (state === 'Completed') {
      indicator = '下载完成'
    } else if (state === 'Failed') {
      indicator = '下载失败'
    }
    if (totalImgCount !== 0) {
      indicator += ` ${downloadedImgCount}/${totalImgCount}`
    }
    progressData.indicator = indicator
  })
})

onUnmounted(() => {
  unListenDownloadEvent?.()
  unListenOnlineChapterFinalizedEvent?.()
  unListenExportCbzEvent?.()
  unListenExportPdfEvent?.()
  pendingFinalizedComicIds.clear()
  window.removeEventListener('jm:resync', loadTaskSnapshot)
})

/** 新建或重置一条导出任务进度。 */
function startExportProgress(
  exportType: ExportProgressData['exportType'],
  uuid: string,
  comicTitle: string,
  total: number,
  indicator: string,
) {
  store.exportProgresses.set(uuid, {
    uuid,
    exportType,
    state: 'Processing',
    comicTitle,
    current: 0,
    total,
    percentage: 0,
    indicator,
  })
}

/** 更新进行中导出任务的当前进度。 */
function updateExportProgress(uuid: string, current: number, label: string) {
  const progressData = store.exportProgresses.get(uuid)
  if (progressData === undefined) {
    return
  }
  progressData.state = 'Processing'
  progressData.current = current
  progressData.percentage = progressData.total === 0 ? 100 : (current / progressData.total) * 100
  progressData.indicator = `${label} ${current}/${progressData.total}`
}

/** 把导出任务标记为失败。 */
function failExportProgress(uuid: string, indicator: string) {
  const progressData = store.exportProgresses.get(uuid)
  if (progressData === undefined) {
    return
  }
  progressData.state = 'Error'
  progressData.indicator = indicator
  window.dispatchEvent(new CustomEvent('jm:exports-changed'))
}

/** 标记导出任务完成并记录可供浏览器下载的产物路径。 */
function finishExportProgress(uuid: string, indicator: string, comicId: number, chapterExportDir: string) {
  const progressData = store.exportProgresses.get(uuid)
  if (progressData === undefined) {
    return
  }
  progressData.state = 'End'
  progressData.current = progressData.total
  progressData.percentage = 100
  progressData.chapterExportDir = chapterExportDir
  progressData.comicId = comicId
  progressData.indicator = indicator
  window.dispatchEvent(new CustomEvent('jm:exports-changed'))
}

/** 处理 CBZ 导出进度事件；导出完成后统一刷新漫画与列表状态。 */
function handleExportCbzEvent(exportEvent: ExportCbzEvent) {
  if (exportEvent.event === 'Start') {
    const { uuid, comicTitle, total } = exportEvent.data
    startExportProgress('cbz', uuid, comicTitle, total, 'CBZ创建中')
  } else if (exportEvent.event === 'Progress') {
    const { uuid, current } = exportEvent.data
    updateExportProgress(uuid, current, 'CBZ创建中')
  } else if (exportEvent.event === 'Error') {
    failExportProgress(exportEvent.data.uuid, 'CBZ创建失败')
  } else if (exportEvent.event === 'End') {
    const { uuid, comicId, chapterExportDir } = exportEvent.data
    finishExportProgress(uuid, 'CBZ创建完成', comicId, chapterExportDir)
    void syncAfterLibraryChanged(comicId)
  }
}

/** 处理 PDF 创建与合并事件；章节创建完成和整本合并完成都需要刷新状态。 */
function handleExportPdfEvent(exportEvent: ExportPdfEvent) {
  if (exportEvent.event === 'CreateStart') {
    const { uuid, comicTitle, total } = exportEvent.data
    startExportProgress('pdf', uuid, comicTitle, total, 'PDF创建中')
  } else if (exportEvent.event === 'CreateProgress') {
    const { uuid, current } = exportEvent.data
    updateExportProgress(uuid, current, 'PDF创建中')
  } else if (exportEvent.event === 'CreateError') {
    failExportProgress(exportEvent.data.uuid, '创建PDF失败')
  } else if (exportEvent.event === 'CreateEnd') {
    const { uuid, comicId, chapterExportDir } = exportEvent.data
    finishExportProgress(uuid, 'PDF创建完成', comicId, chapterExportDir)
    void syncAfterLibraryChanged(comicId)
  } else if (exportEvent.event === 'MergeStart') {
    const { uuid, comicTitle, total } = exportEvent.data
    startExportProgress('pdf', uuid, comicTitle, total, 'PDF合并中')
  } else if (exportEvent.event === 'MergeProgress') {
    const { uuid, current } = exportEvent.data
    updateExportProgress(uuid, current, 'PDF合并中')
  } else if (exportEvent.event === 'MergeError') {
    failExportProgress(exportEvent.data.uuid, 'PDF合并失败')
  } else if (exportEvent.event === 'MergeEnd') {
    const { uuid, comicId, chapterExportDir } = exportEvent.data
    finishExportProgress(uuid, 'PDF合并完成', comicId, chapterExportDir)
    void syncAfterLibraryChanged(comicId)
  }
}

/** 合并同一本漫画的连续整章转正式事件，保证最后一次同步发生在全部落盘事件之后。 */
function scheduleOnlineChapterSync(comicId: number) {
  pendingFinalizedComicIds.add(comicId)
  if (syncingFinalizedComicIds.has(comicId)) {
    return
  }
  syncingFinalizedComicIds.add(comicId)
  void (async () => {
    try {
      while (pendingFinalizedComicIds.delete(comicId)) {
        try {
          await syncAfterLibraryChanged(comicId)
        } catch (error) {
          console.error('同步在线阅读整章转正式状态失败', error)
        }
      }
    } finally {
      syncingFinalizedComicIds.delete(comicId)
    }
  })()
}

/** 下载/导出完成或在线阅读整章转正式后刷新库存/书架，并同步漫画详情与各列表中的下载状态。 */
async function syncAfterLibraryChanged(comicId: number) {
  // 服务端在广播事件前已完成目录写入与缓存失效，这里先通知已挂载的库存/书架重新拉取。
  window.dispatchEvent(new CustomEvent('jm:library-changed', { detail: { comicId } }))
  const results = await Promise.allSettled([
    syncComicDetails(comicId),
    syncComicInSearch(comicId),
    syncComicInFavorite(comicId),
    syncComicInWeekly(comicId),
  ])
  for (const result of results) {
    if (result.status === 'rejected') {
      console.error('同步漫画下载/导出状态失败', result.reason)
    }
  }
}

/** 下载完成或在线阅读整章落盘后，同步当前详情、阅读会话和漫画缓存中的同一本漫画。 */
async function syncComicDetails(comicId: number) {
  const targets: Comic[] = []
  const addTarget = (comic: Comic | undefined) => {
    if (comic?.id === comicId && !targets.includes(comic)) {
      targets.push(comic)
    }
  }
  addTarget(store.pickedComic)
  addTarget(store.readerSession?.comic)
  addTarget(store.comicCache.get(comicId))
  if (targets.length === 0) {
    return
  }
  const result = await commands.getSyncedComic(targets[0]!)
  if (result.status === 'error') {
    console.error(result.error)
    return
  }
  for (const comic of targets) {
    Object.assign(comic, result.data)
  }
}

/** 同步搜索结果中的漫画下载状态。 */
async function syncComicInSearch(comicId: number) {
  if (store.searchResult === undefined) {
    return
  }
  const comic = store.searchResult.content.find((item) => item.id === comicId)
  if (comic === undefined) {
    return
  }
  const result = await commands.getSyncedComicInSearch(comic)
  if (result.status === 'error') {
    console.error(result.error)
    return
  }
  Object.assign(comic, result.data)
}

/** 同步收藏夹中的漫画下载状态。 */
async function syncComicInFavorite(comicId: number) {
  if (store.getFavoriteResult === undefined) {
    return
  }
  const comic = store.getFavoriteResult.list.find((item) => item.id === comicId)
  if (comic === undefined) {
    return
  }
  const result = await commands.getSyncedComicInFavorite(comic)
  if (result.status === 'error') {
    console.error(result.error)
    return
  }
  Object.assign(comic, result.data)
}

/** 同步每周必看中的漫画下载状态。 */
async function syncComicInWeekly(comicId: number) {
  if (store.getWeeklyResult === undefined) {
    return
  }
  const comic = store.getWeeklyResult.list.find((item) => item.id === comicId)
  if (comic === undefined) {
    return
  }
  const result = await commands.getSyncedComicInWeekly(comic)
  if (result.status === 'error') {
    console.error(result.error)
    return
  }
  Object.assign(comic, result.data)
}
</script>
