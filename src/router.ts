import { commands, type Comic, type SearchScope, type SearchSort, type SearchTime } from './bindings.ts'
import { useStore } from './store.ts'
import type { CurrentTabName, ProgressesPaneTabName } from './types.ts'

type Store = ReturnType<typeof useStore>

/** 获取路由绑定的 store；组件单测未初始化路由时回退到当前激活的 Pinia。 */
function routerStore(): Store | undefined {
  if (activeStore !== undefined) {
    return activeStore
  }
  try {
    return useStore()
  } catch {
    return undefined
  }
}
/** 可作为独立页面路由的标签页，章节详情与阅读器有独立路径。 */
export type TabRouteName = Exclude<CurrentTabName, 'chapter'>
export type TabQueryValue = string | number | boolean | undefined | null

export type ParsedRoute =
  | { kind: 'tab'; tab: TabRouteName; query: URLSearchParams }
  | { kind: 'chapter'; comicId: number; query: URLSearchParams }
  | { kind: 'reader'; comicId: number; chapterId: number; query: URLSearchParams }
  | { kind: 'unknown' }

/** 各标签页可写入 URL 的查询参数，保证刷新后筛选与分页可以恢复。 */
const TAB_QUERY_KEYS: Record<TabRouteName, string[]> = {
  search: ['keyword', 'page', 'sort', 'scope', 'time'],
  recommend: ['type', 'category'],
  bookshelf: [],
  favorite: ['page', 'sort', 'folderId'],
  weekly: ['categoryId', 'typeId'],
  downloaded: ['q', 'sort', 'filter', 'page'],
  progress: ['pane'],
}

const TAB_NAMES: TabRouteName[] = ['search', 'recommend', 'bookshelf', 'favorite', 'weekly', 'downloaded', 'progress']
const PROGRESS_PANES: ProgressesPaneTabName[] = ['uncompleted', 'completed', 'export']

let activeStore: Store | undefined
let popstateBound = false

/** 解析路径和查询串为前端路由。 */
export function parseRoute(pathname = window.location.pathname, search = window.location.search): ParsedRoute {
  const normalized = pathname.replace(/\/+$/, '') || '/'
  const query = new URLSearchParams(search)
  if (normalized === '/') {
    return { kind: 'tab', tab: 'search', query }
  }
  for (const tab of TAB_NAMES) {
    if (normalized === `/${tab}`) {
      return { kind: 'tab', tab, query }
    }
  }
  const comicMatch = /^\/comics\/(\d+)$/.exec(normalized)
  if (comicMatch !== null) {
    return { kind: 'chapter', comicId: Number(comicMatch[1]), query }
  }
  const readerMatch = /^\/reader\/(\d+)\/(\d+)$/.exec(normalized)
  if (readerMatch !== null) {
    return { kind: 'reader', comicId: Number(readerMatch[1]), chapterId: Number(readerMatch[2]), query }
  }
  return { kind: 'unknown' }
}

/** 将查询参数转成安全数字，非法值使用默认值。 */
export function queryNumber(query: URLSearchParams, key: string, fallback: number): number {
  const raw = query.get(key)
  if (raw === null || raw.trim() === '') {
    return fallback
  }
  const value = Number(raw)
  return Number.isFinite(value) ? value : fallback
}

/** 读取枚举型查询参数，值不在允许列表时返回默认值。 */
export function queryEnum<T extends string>(query: URLSearchParams, key: string, allowed: readonly T[], fallback: T): T {
  const value = query.get(key)
  return value !== null && (allowed as readonly string[]).includes(value) ? (value as T) : fallback
}

/** 将查询参数对象拼成 URLSearchParams，过滤空值。 */
function buildQuery(params: Record<string, TabQueryValue> | undefined, allowedKeys?: string[]): string {
  const search = new URLSearchParams()
  if (params === undefined) {
    return ''
  }
  for (const [key, value] of Object.entries(params)) {
    if (allowedKeys !== undefined && !allowedKeys.includes(key)) {
      continue
    }
    if (value === undefined || value === null || value === '' || value === false) {
      continue
    }
    search.set(key, String(value))
  }
  const text = search.toString()
  return text === '' ? '' : `?${text}`
}

/** 构造标签页路径。 */
export function buildTabPath(tab: TabRouteName, params?: Record<string, TabQueryValue>): string {
  return `/${tab}${buildQuery(params, TAB_QUERY_KEYS[tab])}`
}

/** 构造章节详情路径。 */
export function buildChapterPath(comicId: number, from: TabRouteName = 'search'): string {
  const query = new URLSearchParams()
  if (from !== 'search') {
    query.set('from', from)
  }
  const text = query.toString()
  return `/comics/${comicId}${text === '' ? '' : `?${text}`}`
}

/** 构造阅读器路径。 */
export function buildReaderPath(
  comicId: number,
  chapterId: number,
  page: number,
  from: TabRouteName,
  source?: 'tab',
): string {
  const query = new URLSearchParams()
  const safePage = Number.isFinite(page) && page > 0 ? Math.trunc(page) : 0
  if (safePage > 0) {
    query.set('page', String(safePage))
  }
  if (from !== 'search') {
    query.set('from', from)
  }
  if (source === 'tab') {
    query.set('source', 'tab')
  }
  const text = query.toString()
  return `/reader/${comicId}/${chapterId}${text === '' ? '' : `?${text}`}`
}

/** 当前地址的路径与查询串，用于比较和记录返回地址。 */
function currentUrl(): string {
  return `${window.location.pathname}${window.location.search}`
}

/** 写入浏览器历史；相同 URL 且为 replace 时跳过重复写入。 */
function writeHistory(url: string, replace: boolean, state: Record<string, unknown> = {}): void {
  const nextState = { jm: true, ...state }
  if (replace) {
    if (url === currentUrl()) {
      return
    }
    window.history.replaceState(nextState, '', url)
    return
  }
  if (url === currentUrl()) {
    return
  }
  window.history.pushState(nextState, '', url)
}

/** 把查询值标准化为当前页面路由名。 */
function validTabName(value: string | null, fallback: TabRouteName = 'search'): TabRouteName {
  return value !== null && (TAB_NAMES as string[]).includes(value) ? (value as TabRouteName) : fallback
}

/** 将当前页码同步进路由查询（不产生历史记录）。 */
function syncPaneQuery(tab: TabRouteName, params: Record<string, TabQueryValue>): void {
  writeHistory(buildTabPath(tab, params), true)
  const store = routerStore()
  if (store !== undefined && tab === 'progress') {
    const pane = params.pane
    if (typeof pane === 'string' && (PROGRESS_PANES as string[]).includes(pane)) {
      store.progressesPaneTabName = pane as ProgressesPaneTabName
    }
  }
}

/** 读取当前 URL 查询参数，供页面组件初始化筛选条件。 */
export function getRouteQuery(): URLSearchParams {
  return new URLSearchParams(window.location.search)
}

/** 切换主标签页并写入浏览器历史。 */
export function navigateToTab(
  tab: TabRouteName,
  params?: Record<string, TabQueryValue>,
  options: { replace?: boolean } = {},
): void {
  const store = routerStore()
  if (store === undefined) {
    return
  }
  store.readerSession = undefined
  store.currentTabName = tab
  if (tab === 'progress' && typeof params?.pane === 'string' && (PROGRESS_PANES as string[]).includes(params.pane)) {
    store.progressesPaneTabName = params.pane as ProgressesPaneTabName
  }
  writeHistory(buildTabPath(tab, params), options.replace === true)
}

/** 仅更新当前标签页的查询参数，不新增历史记录。 */
export function replaceTabQuery(tab: TabRouteName, params: Record<string, TabQueryValue>): void {
  syncPaneQuery(tab, params)
}

/** 打开漫画详情页并记录来源标签。 */
export function openChapter(
  comic: Comic,
  from: TabRouteName,
  options: { replace?: boolean } = {},
): void {
  const store = routerStore()
  if (store === undefined) {
    return
  }
  store.readerSession = undefined
  store.cacheComic(comic)
  store.chapterReturnTab = from
  store.pickedComic = comic
  store.currentTabName = 'chapter'
  writeHistory(buildChapterPath(comic.id, from), options.replace === true)
}

/** 从章节详情页打开阅读器。 */
export function enterReaderFromChapter(comic: Comic, chapterId: number, page = 0): boolean {
  const store = routerStore()
  if (store === undefined) {
    return false
  }
  const previous = currentUrl()
  if (!store.openReader(comic, chapterId, page)) {
    return false
  }
  const from = validTabName(store.chapterReturnTab)
  writeHistory(buildReaderPath(comic.id, chapterId, store.readerSession?.page ?? page, from), false, {
    readerBack: previous,
  })
  return true
}

/** 从标签页（如书架、本地库存续读）直接打开阅读器。 */
export function enterReaderFromTab(
  comic: Comic,
  chapterId: number,
  page: number,
  from: TabRouteName,
): boolean {
  const store = routerStore()
  if (store === undefined) {
    return false
  }
  const previous = currentUrl()
  store.chapterReturnTab = from
  store.currentTabName = from
  if (!store.openReader(comic, chapterId, page)) {
    store.currentTabName = from
    return false
  }
  writeHistory(buildReaderPath(comic.id, chapterId, store.readerSession?.page ?? page, from, 'tab'), false, {
    readerBack: previous,
  })
  return true
}

/** 同步阅读器当前页码到 URL 查询参数，刷新或复制链接时可以恢复到同一页。 */
export function syncReaderUrl(): void {
  const store = routerStore()
  if (store?.readerSession === undefined) {
    return
  }
  const session = store.readerSession
  if (!window.location.pathname.startsWith('/reader/')) {
    return
  }
  const from = validTabName(store.chapterReturnTab)
  const sourceTab = session.returnTab !== 'chapter'
  const currentState =
    window.history.state !== null && typeof window.history.state === 'object'
      ? (window.history.state as Record<string, unknown>)
      : {}
  // 保留进入阅读器时写入的 readerBack，翻页后点击关闭仍能通过 history.back 回到原列表筛选状态。
  writeHistory(
    buildReaderPath(session.comic.id, session.chapterId, session.page, from, sourceTab ? 'tab' : undefined),
    true,
    currentState,
  )
}

/** 关闭阅读器：优先返回浏览器上一页，直接打开链接时按来源构造目标路径。 */
export function leaveReader(): void {
  const store = routerStore()
  if (store === undefined || store.readerSession === undefined) {
    return
  }
  const state = window.history.state as { jm?: boolean; readerBack?: unknown } | null
  if (state?.jm === true && typeof state.readerBack === 'string') {
    window.history.back()
    return
  }
  const session = store.readerSession
  const returnTab = session.returnTab
  const comic = session.comic
  store.readerSession = undefined
  if (returnTab !== 'chapter' && (TAB_NAMES as string[]).includes(returnTab)) {
    store.currentTabName = returnTab
    store.routeVersion += 1
    writeHistory(buildTabPath(returnTab), true)
    return
  }
  store.pickedComic = comic
  store.cacheComic(comic)
  store.currentTabName = 'chapter'
  store.routeVersion += 1
  const from = validTabName(store.chapterReturnTab)
  writeHistory(buildChapterPath(comic.id, from), true)
}

/** 按漫画 ID 拉取详情：本地库存来源优先尝试本地数据，失败再走上游接口。 */
async function loadComicForRoute(comicId: number, from: TabRouteName): Promise<Comic | undefined> {
  if (from === 'downloaded') {
    try {
      return await commands.getLibraryComic(comicId)
    } catch {
      // 本地漫画信息缺失时回退到上游详情
    }
  }
  const result = await commands.getComic(comicId)
  if (result.status === 'error') {
    return undefined
  }
  return result.data
}

/** 应用当前浏览器地址对应的页面状态。 */
async function applyLocation(store: Store, initial: boolean): Promise<string | null> {
  const parsed = parseRoute()
  store.routeLoading = true
  try {
    if (parsed.kind === 'unknown') {
      window.history.replaceState({ jm: true }, '', '/search')
      store.readerSession = undefined
      store.currentTabName = 'search'
      if (!initial) {
        store.routeVersion += 1
      }
      return null
    }
    if (parsed.kind === 'tab') {
      // 根路径统一整理为 /search（保留合法查询参数），刷新后地址与当前标签一致。
      const rawPath = window.location.pathname.replace(/\/+$/, '') || '/'
      if (rawPath === '/') {
        const params = Object.fromEntries(parsed.query.entries())
        window.history.replaceState({ jm: true }, '', buildTabPath(parsed.tab, params))
      }
      store.readerSession = undefined
      store.currentTabName = parsed.tab
      if (parsed.tab === 'progress') {
        const pane = parsed.query.get('pane')
        if (pane !== null && (PROGRESS_PANES as string[]).includes(pane)) {
          store.progressesPaneTabName = pane as ProgressesPaneTabName
        }
      }
      if (!initial) {
        store.routeVersion += 1
      }
      return null
    }
    if (parsed.kind === 'chapter') {
      const from = validTabName(parsed.query.get('from') ?? store.chapterReturnTab)
      store.readerSession = undefined
      store.chapterReturnTab = from
      const reuseCurrent = store.pickedComic?.id === parsed.comicId
      if (!reuseCurrent) {
        const comic = await loadComicForRoute(parsed.comicId, from)
        if (comic === undefined) {
          window.history.replaceState({ jm: true }, '', buildTabPath(from))
          store.currentTabName = from
          store.routeVersion += 1
          return '未找到这本漫画，已返回上一页'
        }
        store.cacheComic(comic)
        store.pickedComic = comic
        store.routeVersion += 1
      } else if (!initial) {
        store.routeVersion += 1
      }
      store.currentTabName = 'chapter'
      return null
    }
    const from = validTabName(parsed.query.get('from') ?? store.chapterReturnTab)
    const page = Math.max(0, Math.trunc(queryNumber(parsed.query, 'page', 0)))
    const sourceTab = parsed.query.get('source') === 'tab'
    const sameSession =
      store.readerSession?.comic.id === parsed.comicId &&
      store.readerSession.chapterId === parsed.chapterId &&
      !sourceTab
    if (sameSession) {
      store.updateReaderPage(page)
      return null
    }
    let comic = store.pickedComic?.id === parsed.comicId ? store.pickedComic : undefined
    if (comic === undefined) {
      comic = await loadComicForRoute(parsed.comicId, from)
      if (comic === undefined) {
        window.history.replaceState({ jm: true }, '', buildTabPath(from))
        store.currentTabName = from
        store.routeVersion += 1
        return '未找到这本漫画，已返回上一页'
      }
      store.cacheComic(comic)
    }
    store.pickedComic = comic
    store.chapterReturnTab = from
    if (sourceTab) {
      store.currentTabName = from
      store.openReader(comic, parsed.chapterId, page)
      if (store.readerSession === undefined) {
        window.history.replaceState({ jm: true }, '', buildTabPath(from))
        store.routeVersion += 1
        return '章节不存在，已返回故事列表'
      }
    } else {
      store.currentTabName = 'chapter'
      const opened = store.openReader(comic, parsed.chapterId, page)
      if (!opened) {
        window.history.replaceState({ jm: true }, '', buildChapterPath(parsed.comicId, from))
        store.routeVersion += 1
        return '章节不存在，已打开漫画详情'
      }
    }
    if (!initial) {
      store.routeVersion += 1
    }
    return null
  } finally {
    store.routeLoading = false
  }
}

/** 初始化浏览器路由，绑定前进/后退监听，并返回启动恢复失败提示。 */
export async function initializeRouter(store: Store): Promise<string | null> {
  activeStore = store
  if (!popstateBound) {
    window.addEventListener('popstate', () => {
      if (activeStore === undefined) {
        return
      }
      void applyLocation(activeStore, false).then((error) => {
        if (error !== null) {
          window.dispatchEvent(new CustomEvent('jm:route-error', { detail: error }))
        }
      })
    })
    popstateBound = true
  }
  const error = await applyLocation(store, true)
  store.routeReady = true
  return error
}

/** 浏览器返回时同步滚动位置：按完整路径保存主内容滚动偏移。 */
const SCROLL_STORAGE_KEY = 'jm:scroll-positions'

/** 保存指定路径的主滚动容器位置。 */
export function saveScrollPosition(scrollTop?: number): void {
  try {
    const raw = window.sessionStorage.getItem(SCROLL_STORAGE_KEY)
    const map = raw === null ? {} : (JSON.parse(raw) as Record<string, number>)
    map[currentUrl()] = scrollTop ?? 0
    window.sessionStorage.setItem(SCROLL_STORAGE_KEY, JSON.stringify(map))
  } catch {
    // 隐私模式或存储额度不足时忽略滚动恢复
  }
}

/** 读取指定路径保存的滚动位置。 */
export function readScrollPosition(url = currentUrl()): number {
  try {
    const raw = window.sessionStorage.getItem(SCROLL_STORAGE_KEY)
    if (raw === null) {
      return 0
    }
    const map = JSON.parse(raw) as Record<string, number>
    const value = map[url]
    return typeof value === 'number' && Number.isFinite(value) ? value : 0
  } catch {
    return 0
  }
}

/** 类型辅助：让搜索结果相关的枚举保持具名导出供调用方统一引用。 */
export type { SearchScope, SearchSort, SearchTime }
/** 重置模块级路由绑定，供单元测试隔离使用。 */
export function resetRouterForTests(): void {
  activeStore = undefined
}
