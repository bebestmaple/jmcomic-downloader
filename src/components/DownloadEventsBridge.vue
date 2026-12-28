<template>
  <span v-if="false" aria-hidden="true" />
</template>

<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue'
import { commands, events, type Comic } from '../bindings.ts'
import { useStore } from '../store.ts'

const store = useStore()

let unListenDownloadEvent: (() => void) | undefined
let unListenOnlineChapterFinalizedEvent: (() => void) | undefined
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
    })
  }
}

onMounted(async () => {
  await loadTaskSnapshot()
  window.addEventListener('jm:resync', loadTaskSnapshot)

  unListenOnlineChapterFinalizedEvent = await events.onlineChapterFinalizedEvent.listen(({ payload: { event, data } }) => {
    if (event === 'Finalized') {
      scheduleOnlineChapterSync(data.comicId)
    }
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

    const { chapterId, state, downloadedImgCount, totalImgCount } = data
    const progressData = store.progresses.get(chapterId)
    if (progressData === undefined) {
      return
    }

    progressData.state = state
    progressData.downloadedImgCount = downloadedImgCount
    progressData.totalImgCount = totalImgCount

    if (state === 'Completed') {
      progressData.chapterInfo.isDownloaded = true
      await Promise.all([
        syncComicDetails(progressData.comicId),
        syncComicInSearch(progressData.comicId),
        syncComicInFavorite(progressData.comicId),
        syncComicInWeekly(progressData.comicId),
      ])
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
  pendingFinalizedComicIds.clear()
  window.removeEventListener('jm:resync', loadTaskSnapshot)
})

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
          await syncAfterOnlineChapterFinalized(comicId)
        } catch (error) {
          console.error('同步在线阅读整章转正式状态失败', error)
        }
      }
    } finally {
      syncingFinalizedComicIds.delete(comicId)
    }
  })()
}

/** 在线阅读整章转正式后刷新库存/书架，并同步漫画详情与各列表中的下载状态。 */
async function syncAfterOnlineChapterFinalized(comicId: number) {
  // 服务端在广播事件前已完成正式目录落盘与缓存失效，这里先通知已挂载的库存/书架重新拉取。
  window.dispatchEvent(new CustomEvent('jm:library-changed', { detail: { comicId } }))
  const results = await Promise.allSettled([
    syncComicDetails(comicId),
    syncComicInSearch(comicId),
    syncComicInFavorite(comicId),
    syncComicInWeekly(comicId),
  ])
  for (const result of results) {
    if (result.status === 'rejected') {
      console.error('同步在线阅读落盘后的漫画状态失败', result.reason)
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
