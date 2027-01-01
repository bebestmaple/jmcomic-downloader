<script setup lang="tsx">
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch } from 'vue'
import { commands } from './bindings.ts'
import { NAvatar } from 'naive-ui/es/avatar/index'
import { NButton } from 'naive-ui/es/button/index'
import { NDropdown } from 'naive-ui/es/dropdown/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { DropdownOption } from 'naive-ui/es/dropdown/index'
import { PhCaretDown, PhDownloadSimple, PhGearSix } from '@phosphor-icons/vue'
import { useStore } from './store.ts'
import AppNav from './components/AppNav.vue'
import MobileTabBar from './components/MobileTabBar.vue'
import MobileMoreSheet from './components/MobileMoreSheet.vue'
import DownloadEventsBridge from './components/DownloadEventsBridge.vue'
import PaneLoading from './components/PaneLoading.vue'
import type { CurrentTabName } from './types.ts'
import { logout } from './auth.ts'
import { initializeRouter, navigateToTab, openChapter, syncReaderUrl, type TabRouteName } from './router.ts'
import { hasUnsavedConfig, resetConfigSaveBaseline, saveConfigIfChanged } from './utils/configSave.ts'

// 页面和弹窗按需加载：首屏只保留外壳和全局事件桥，低配 NAS/手机不用先下载所有页面。
// delay 设成 120ms，本地几乎无感，慢链路才出现占位，避免每次切页闪一下。
const asyncPane = (loader: () => Promise<unknown>) =>
  defineAsyncComponent({
    loader: loader as never,
    loadingComponent: PaneLoading,
    delay: 120,
  })

const LoginDialog = asyncPane(() => import('./dialogs/LoginDialog.vue'))
const AboutDialog = asyncPane(() => import('./dialogs/AboutDialog.vue'))
const LogDialog = asyncPane(() => import('./dialogs/LogDialog.vue'))
const SettingsDialog = asyncPane(() => import('./dialogs/SettingsDialog/SettingsDialog.vue'))
const RecommendPane = asyncPane(() => import('./panes/RecommendPane.vue'))
const BookshelfPane = asyncPane(() => import('./panes/BookshelfPane.vue'))
const SearchPane = asyncPane(() => import('./panes/SearchPane.vue'))
const ChapterPane = asyncPane(() => import('./panes/ChapterPane/ChapterPane.vue'))
const ProgressesPane = asyncPane(() => import('./panes/ProgressesPane/ProgressesPane.vue'))
const FavoritePane = asyncPane(() => import('./panes/FavoritePane.vue'))
const WeeklyPane = asyncPane(() => import('./panes/WeeklyPane.vue'))
const DownloadedPane = asyncPane(() => import('./panes/DownloadedPane/DownloadedPane.vue'))
const ReaderPane = asyncPane(() => import('./panes/ReaderPane/ReaderPane.vue'))

const store = useStore()
const message = useMessage()

// 阅读器是必用路径，登录后空闲时预热它的代码，首次打开章节不再等下载。
function prefetchReader() {
  const run = () => void import('./panes/ReaderPane/ReaderPane.vue')
  const idle = (
    window as Window & { requestIdleCallback?: (callback: () => void, options?: { timeout: number }) => number }
  ).requestIdleCallback
  if (idle !== undefined) {
    idle(run, { timeout: 5000 })
  } else {
    globalThis.setTimeout(run, 2000)
  }
}

/** 等待指定毫秒，用于 JM 资料恢复重试。 */
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

// 服务端启动时异步用保存的凭据登录 JM，页面可能比它先加载完成；最多重试几次拿用户信息。
async function restoreJmProfile() {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const profile = await commands.getUserProfile()
      if (profile.status === 'ok') {
        store.userProfile = profile.data
        return
      }
    } catch {
      // 忽略：尚未登录或网络错误
    }
    if (store.config?.username === '') {
      return
    }
    await wait(attempt === 0 ? 2000 : 3000)
  }
}

const loginDialogShowing = ref(false)
const aboutDialogShowing = ref(false)
const logViewerShowing = ref(false)
const moreSheetShowing = ref(false)

// 配置项较多，输入过程中合并短时间内的连续修改，避免每次按键都写 SQLite。
let saveConfigTimer: number | undefined
watch(
  () => store.config,
  () => {
    if (store.config === undefined || !hasUnsavedConfig(store.config)) {
      return
    }
    if (saveConfigTimer !== undefined) {
      window.clearTimeout(saveConfigTimer)
    }
    saveConfigTimer = window.setTimeout(async () => {
      saveConfigTimer = undefined
      const config = store.config
      if (config === undefined || !hasUnsavedConfig(config)) {
        return
      }
      const result = await saveConfigIfChanged(config)
      if (result.status === 'error') {
        console.error(result.error)
        message.error(`保存配置失败：${result.error.message}`)
      }
    }, 400)
  },
  { deep: true },
)

const activeTaskCount = computed(() => {
  let count = 0
  for (const progress of store.progresses.values()) {
    if (progress.state !== 'Completed') {
      count++
    }
  }
  return count
})

const pageMeta = computed<{ title: string; subtitle: string }>(() => {
  switch (store.currentTabName) {
    case 'recommend':
      return { title: '推荐', subtitle: '官方精选与日、周、月热门排行' }
    case 'bookshelf':
      return { title: '书架', subtitle: '接着上次停下的页码继续阅读' }
    case 'favorite':
      return { title: '收藏夹', subtitle: '浏览与批量下载收藏的漫画' }
    case 'weekly':
      return { title: '每周必看', subtitle: '按档期和分类发现本周更新' }
    case 'downloaded':
      return { title: '本地库存', subtitle: '管理已下载漫画并导出 PDF / CBZ' }
    case 'progress':
      return { title: '下载任务', subtitle: '查看下载、导出进度和运行配置' }
    case 'chapter':
      return { title: '章节详情', subtitle: store.pickedComic?.name ?? '选择一本漫画查看章节' }
    default:
      return { title: '搜索', subtitle: '按关键词、作者或 JM 号查找漫画' }
  }
})

const userMenuOptions = computed<DropdownOption[]>(() => {
  const options: DropdownOption[] = [
    // 当前登录的是 Web 管理员，JM 账号只是下载用的上游凭据，两者分开显示避免混淆。
    {
      label: store.sessionUser !== undefined ? `账号：${store.sessionUser.username}` : '未登录',
      key: 'account',
      disabled: true,
    },
    { type: 'divider', key: 'divider-account' },
  ]
  if (store.userProfile !== undefined) {
    options.push({ label: `JM：${store.userProfile.username}`, key: 'profile', disabled: true })
  } else {
    options.push({ label: '登录 JM', key: 'login' })
  }
  options.push({ label: '运行日志', key: 'logs' }, { label: '关于', key: 'about' })
  options.push({ type: 'divider', key: 'divider-logout' })
  options.push({ label: '退出登录', key: 'logout' })
  return options
})

const accountInitial = computed(() => (store.sessionUser?.username ?? '?').slice(0, 1).toUpperCase())

/** 处理右上角账号菜单的退出操作。 */
function handleUserMenu(key: string | number) {
  switch (key) {
    case 'login':
      loginDialogShowing.value = true
      break
    case 'logs':
      logViewerShowing.value = true
      break
    case 'about':
      aboutDialogShowing.value = true
      break
    case 'logout':
      void logout()
      break
  }
}

/** 切换主页面并同步浏览器地址。 */
function selectTab(tab: CurrentTabName) {
  if (tab === 'chapter') {
    if (store.pickedComic !== undefined) {
      const from = ['search', 'recommend', 'bookshelf', 'favorite', 'weekly', 'downloaded', 'progress'].includes(
        store.chapterReturnTab,
      )
        ? (store.chapterReturnTab as TabRouteName)
        : 'search'
      openChapter(store.pickedComic, from)
    }
  } else {
    navigateToTab(tab)
  }
  moreSheetShowing.value = false
}

/** 打开设置弹窗；手机端“更多”面板和右上角菜单都走这里。 */
function openSettingsDialog() {
  store.settingsDialogShowing = true
}

/** 打开 JM 账号登录弹窗。 */
function openLoginDialog() {
  loginDialogShowing.value = true
}

/** 路由恢复失败时展示提示。 */
function onRouteError(event: Event) {
  const detail = (event as CustomEvent<string>).detail
  if (typeof detail === 'string' && detail !== '') {
    message.error(detail)
  }
}

onMounted(async () => {
  window.addEventListener('jm:open-login', openLoginDialog)
  window.addEventListener('jm:route-error', onRouteError)
  store.config = await commands.getConfig()
  // 记录初始配置基线，页面初始化本身不应触发保存和清空上游缓存。
  resetConfigSaveBaseline(store.config)
  // 服务端可能已用保存的凭据自动登录 JM，有保存用户名时再尝试恢复前端登录态。
  if (store.config.username !== '') {
    void restoreJmProfile()
  }
  const routeError = await initializeRouter(store)
  if (routeError !== null) {
    message.error(routeError)
  }
  prefetchReader()
})

// 阅读器翻页或切章时同步 URL，刷新后可回到同一章同一页。
watch(
  () => [store.readerSession?.comic.id, store.readerSession?.chapterId, store.readerSession?.page],
  () => {
    syncReaderUrl()
  },
)

onUnmounted(() => {
  if (saveConfigTimer !== undefined) {
    window.clearTimeout(saveConfigTimer)
  }
  window.removeEventListener('jm:open-login', openLoginDialog)
  window.removeEventListener('jm:route-error', onRouteError)
})
</script>

<template>
  <div v-if="store.config !== undefined" class="flex h-[100dvh] overflow-hidden bg-[#f5f6f8] text-[#172033]">
    <DownloadEventsBridge />

    <aside class="hidden w-[76px] shrink-0 md:flex lg:w-[236px]">
      <AppNav
        :current-tab="store.currentTabName"
        :picked-comic-name="store.pickedComic?.name"
        :picked-comic-id="store.pickedComic?.id"
        :active-task-count="activeTaskCount"
        @select="selectTab" />
    </aside>

    <div class="flex min-w-0 flex-1 flex-col">
      <header
        class="z-10 flex h-[calc(4rem+env(safe-area-inset-top))] shrink-0 items-center gap-3 border-b border-[#e9edf2] bg-white/95 px-3 pt-[env(safe-area-inset-top)] backdrop-blur lg:px-6">
        <div class="min-w-0 flex-1">
          <h1 class="truncate text-[16px] font-700 tracking-tight text-[#162033]">{{ pageMeta.title }}</h1>
          <p class="mt-0.5 truncate text-[11px] leading-4 text-[#8a94a6]">{{ pageMeta.subtitle }}</p>
        </div>

        <button
          type="button"
          class="hidden h-9 items-center gap-2 rounded-full border border-[#e9edf2] py-0 bg-white px-3 text-[12px] font-500 text-[#5b6577] shadow-sm transition hover:border-[#fed7aa] hover:text-[#c2410c] sm:flex"
          title="查看下载任务"
          @click="selectTab('progress')">
          <PhDownloadSimple :size="17" class="text-[#f97316]" />
          <span>任务</span>
          <span
            v-if="activeTaskCount > 0"
            class="inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-[#fff1e6] px-1.5 text-[11px] font-700 text-[#e85d04]">
            {{ activeTaskCount > 99 ? '99+' : activeTaskCount }}
          </span>
          <span
            v-if="store.downloadSpeed !== '' && activeTaskCount > 0"
            class="max-w-[92px] truncate font-mono text-[11px] text-[#94a3b8]">
            {{ store.downloadSpeed }}
          </span>
        </button>

        <n-button quaternary circle aria-label="设置" title="设置" @click="openSettingsDialog">
          <template #icon>
            <n-icon :size="20"><PhGearSix /></n-icon>
          </template>
        </n-button>

        <n-dropdown trigger="click" :options="userMenuOptions" @select="handleUserMenu">
          <button
            type="button"
            class="flex h-10 items-center gap-2 rounded-xl border-0 bg-transparent px-1.5 text-left transition hover:bg-[#f7f9fb] sm:px-2"
            title="账号菜单">
            <n-avatar
              v-if="store.userProfile !== undefined"
              round
              :size="30"
              :src="store.userProfile.photo"
              fallback-src="https://cdn-msp.18comic.vip/templates/frontend/airav/img/title-png/more-ms-jm.webp?v=2" />
            <span
              v-else
              class="flex h-[30px] w-[30px] items-center justify-center rounded-full bg-[#fff1e6] text-[12px] font-700 text-[#f97316]">
              {{ accountInitial }}
            </span>
            <span class="hidden max-w-[110px] truncate text-[12px] font-600 text-[#334155] md:block">
              {{ store.sessionUser?.username ?? '未登录' }}
            </span>
            <n-icon :size="14" class="text-[#94a3b8]"><PhCaretDown /></n-icon>
          </button>
        </n-dropdown>
      </header>

      <main class="relative min-h-0 flex-1 overflow-hidden">
        <PaneLoading v-if="!store.routeReady" />
        <template v-else>
          <RecommendPane v-if="store.currentTabName === 'recommend'" :key="`recommend:${store.routeVersion}`" />
          <SearchPane v-else-if="store.currentTabName === 'search'" :key="`search:${store.routeVersion}`" />
          <BookshelfPane v-else-if="store.currentTabName === 'bookshelf'" :key="`bookshelf:${store.routeVersion}`" />
          <FavoritePane v-else-if="store.currentTabName === 'favorite'" :key="`favorite:${store.routeVersion}`" />
          <WeeklyPane v-else-if="store.currentTabName === 'weekly'" :key="`weekly:${store.routeVersion}`" />
          <DownloadedPane v-else-if="store.currentTabName === 'downloaded'" :key="`downloaded:${store.routeVersion}`" />
          <ProgressesPane v-else-if="store.currentTabName === 'progress'" :key="`progress:${store.routeVersion}`" />
          <ChapterPane v-else-if="store.currentTabName === 'chapter'" :key="`chapter:${store.routeVersion}`" />
        </template>
        <div v-if="store.routeLoading" class="absolute inset-0 z-20">
          <PaneLoading />
        </div>
      </main>

      <MobileTabBar
        :current-tab="store.currentTabName"
        :active-task-count="activeTaskCount"
        @select="selectTab"
        @more="moreSheetShowing = true" />
    </div>

    <MobileMoreSheet
      v-model:showing="moreSheetShowing"
      :current-tab="store.currentTabName"
      :picked-comic-name="store.pickedComic?.name"
      :picked-comic-id="store.pickedComic?.id"
      :active-task-count="activeTaskCount"
      @select="selectTab"
      @settings="openSettingsDialog"
      @logs="logViewerShowing = true"
      @about="aboutDialogShowing = true"
      @logout="logout()" />

    <LoginDialog v-model:showing="loginDialogShowing" />
    <SettingsDialog v-model:showing="store.settingsDialogShowing" />
    <AboutDialog v-model:showing="aboutDialogShowing" />
    <LogDialog v-model:showing="logViewerShowing" />
    <ReaderPane v-if="store.readerSession !== undefined" />
  </div>
</template>
