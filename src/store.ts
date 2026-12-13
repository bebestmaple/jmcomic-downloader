import { defineStore } from 'pinia'
import { CurrentTabName, ProgressData, ProgressesPaneTabName } from './types.ts'
import { Comic, Config, GetFavoriteResult, GetUserProfileRespData, GetWeeklyResult, SearchResult } from './bindings.ts'
import { ref } from 'vue'

export const useStore = defineStore('store', () => {
  const config = ref<Config>()
  const userProfile = ref<GetUserProfileRespData>()
  const pickedComic = ref<Comic>()
  const currentTabName = ref<CurrentTabName>('search')
  // 从哪个列表页进入章节详情，返回时回到原页面
  const chapterReturnTab = ref<CurrentTabName>('search')
  const progresses = ref<Map<number, ProgressData>>(new Map())
  // 下载事件不再携带整本Comic，按id缓存一份，供失败任务重试时重新创建任务
  const comicCache = ref<Map<number, Comic>>(new Map())
  const COMIC_CACHE_MAX_ENTRIES = 16
  const downloadSpeed = ref('')
  const settingsDialogShowing = ref(false)

  // 只保留最近使用的少量漫画，避免长时间使用后缓存整本漫画导致内存持续增长
  function cacheComic(comic: Comic) {
    comicCache.value.delete(comic.id)
    comicCache.value.set(comic.id, comic)
    while (comicCache.value.size > COMIC_CACHE_MAX_ENTRIES) {
      const oldestComicId = comicCache.value.keys().next().value
      if (oldestComicId === undefined) {
        break
      }
      comicCache.value.delete(oldestComicId)
    }
  }

  const getFavoriteResult = ref<GetFavoriteResult>()
  const searchResult = ref<SearchResult>()
  const progressesPaneTabName = ref<ProgressesPaneTabName>('uncompleted')
  const getWeeklyResult = ref<GetWeeklyResult>()
  const downloadedComics = ref<Comic[]>([])

  return {
    config,
    userProfile,
    pickedComic,
    currentTabName,
    chapterReturnTab,
    progresses,
    comicCache,
    cacheComic,
    downloadSpeed,
    settingsDialogShowing,
    getFavoriteResult,
    searchResult,
    progressesPaneTabName,
    getWeeklyResult,
    downloadedComics,
  }
})
