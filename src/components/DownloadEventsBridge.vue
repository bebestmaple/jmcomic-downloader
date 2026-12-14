<template>
  <span v-if="false" aria-hidden="true" />
</template>

<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue'
import { commands, events } from '../bindings.ts'
import { useStore } from '../store.ts'
import type { ProgressData } from '../types.ts'

const store = useStore()

let unListenDownloadEvent: (() => void) | undefined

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
        syncPickedComic(progressData),
        syncComicInSearch(progressData),
        syncComicInFavorite(progressData),
        syncComicInWeekly(progressData),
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
  window.removeEventListener('jm:resync', loadTaskSnapshot)
})

/** 下载进度变化时同步当前打开的漫画详情。 */
async function syncPickedComic(progressData: ProgressData) {
  if (store.pickedComic === undefined || store.pickedComic.id !== progressData.comicId) {
    return
  }
  const result = await commands.getSyncedComic(store.pickedComic)
  if (result.status === 'error') {
    console.error(result.error)
    return
  }
  Object.assign(store.pickedComic, result.data)
}

/** 同步搜索结果中的漫画下载状态。 */
async function syncComicInSearch(progressData: ProgressData) {
  if (store.searchResult === undefined) {
    return
  }
  const comic = store.searchResult.content.find((item) => item.id === progressData.comicId)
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
async function syncComicInFavorite(progressData: ProgressData) {
  if (store.getFavoriteResult === undefined) {
    return
  }
  const comic = store.getFavoriteResult.list.find((item) => item.id === progressData.comicId)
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
async function syncComicInWeekly(progressData: ProgressData) {
  if (store.getWeeklyResult === undefined) {
    return
  }
  const comic = store.getWeeklyResult.list.find((item) => item.id === progressData.comicId)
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
