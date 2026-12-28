import { defineStore } from 'pinia'
import { CurrentTabName, ExportProgressData, ProgressData, ProgressesPaneTabName } from './types.ts'
import {
  Comic,
  Config,
  ContinueReadingItem,
  CurrentUser,
  GetFavoriteResult,
  GetUserProfileRespData,
  GetWeeklyResult,
  SearchResult,
} from './bindings.ts'
import { ref } from 'vue'

/** 阅读会话：当前漫画、章节、页码以及返回时的标签页。 */
export type ReaderSession = {
  /** 当前阅读的漫画。 */
  comic: Comic
  /** 当前章节 ID。 */
  chapterId: number
  /** 当前页码。 */
  page: number
  /** 退出阅读后返回的标签页。 */
  returnTab: CurrentTabName
}

/** 全局 Pinia 状态：配置、登录用户、列表选择、下载进度与阅读会话。 */
export const useStore = defineStore('store', () => {
  const config = ref<Config>()
  // 当前登录 Web 的管理员账号，用于账号菜单展示与退出登录
  const sessionUser = ref<CurrentUser>()
  const userProfile = ref<GetUserProfileRespData>()
  const pickedComic = ref<Comic>()
  const currentTabName = ref<CurrentTabName>('search')
  // 从哪个列表页进入章节详情，返回时回到原页面
  const chapterReturnTab = ref<CurrentTabName>('search')
  const progresses = ref<Map<number, ProgressData>>(new Map())
  // 导出进度由全局事件桥维护，切换标签页后仍保留，避免离开任务页丢失正在进行的导出
  const exportProgresses = ref<Map<string, ExportProgressData>>(new Map())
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
  // 首次加载完成标记：再次进入库存页时先展示已有列表，不再用全屏转圈遮挡
  const downloadedComicsLoaded = ref(false)
  const continueReading = ref<ContinueReadingItem[]>([])
  const readerSession = ref<ReaderSession>()
  // 路由恢复状态：启动时先解析当前 URL，再挂载主界面；popstate 切换时递增 routeVersion 让页面按新查询重新初始化。
  const routeReady = ref(false)
  const routeLoading = ref(false)
  const routeVersion = ref(0)

  /** 打开阅读会话；未下载章节会自动走在线阅读，章节不存在时返回 `false`。 */
  function openReader(comic: Comic, chapterId: number, page = 1): boolean {
    const chapter = comic.chapterInfos.find((item) => item.chapterId === chapterId)
    if (chapter === undefined) {
      return false
    }
    // 记录最近浏览的漫画详情，供书架在线续读和下载失败重试复用。
    cacheComic(comic)
    readerSession.value = {
      comic,
      chapterId,
      page: Number.isFinite(page) ? Math.max(0, Math.trunc(page)) : 1,
      returnTab: currentTabName.value,
    }
    return true
  }

  /** 更新当前阅读会话的页码。 */
  function updateReaderPage(page: number) {
    if (readerSession.value === undefined) {
      return
    }
    readerSession.value.page = page
  }

  /** 关闭阅读器并回到进入前的页面。 */
  function closeReader() {
    const returnTab = readerSession.value?.returnTab
    readerSession.value = undefined
    if (returnTab !== undefined) {
      currentTabName.value = returnTab
    }
  }

  return {
    config,
    sessionUser,
    userProfile,
    pickedComic,
    currentTabName,
    chapterReturnTab,
    progresses,
    exportProgresses,
    comicCache,
    cacheComic,
    downloadSpeed,
    settingsDialogShowing,
    getFavoriteResult,
    searchResult,
    progressesPaneTabName,
    getWeeklyResult,
    downloadedComics,
    downloadedComicsLoaded,
    continueReading,
    readerSession,
    routeReady,
    routeLoading,
    routeVersion,
    openReader,
    updateReaderPage,
    closeReader,
  }
})
