<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { commands, FavoriteSort } from '../bindings.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NPagination } from 'naive-ui/es/pagination/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { SelectProps } from 'naive-ui/es/select/index'
import ComicCard from '../components/ComicCard.vue'
import { useStore } from '../store.ts'
import DownloadAllFavoriteButton from '../components/DownloadAllFavoriteButton.vue'
import { PhBookmarks, PhUser } from '@phosphor-icons/vue'
import { getRouteQuery, queryEnum, queryNumber, replaceTabQuery } from '../router.ts'

const store = useStore()
const message = useMessage()

const sortOptions: SelectProps['options'] = [
  { label: '收藏时间', value: 'FavoriteTime' },
  { label: '更新时间', value: 'UpdateTime' },
]

const routeQuery = getRouteQuery()
const initialSort = queryEnum<FavoriteSort>(routeQuery, 'sort', ['FavoriteTime', 'UpdateTime'], 'FavoriteTime')
const initialPage = Math.max(1, Math.trunc(queryNumber(routeQuery, 'page', 1)))
const initialFolderId = Math.max(0, Math.trunc(queryNumber(routeQuery, 'folderId', 0)))
const sortSelected = ref<FavoriteSort>(initialSort)
const pageSelected = ref(initialPage)
const folderIdSelected = ref(initialFolderId)
const loading = ref(false)
const syncing = ref(false)
let requestSequence = 0
let initializedFromProfile = false

const favoritePageCount = computed(() => {
  const PAGE_SIZE = 20
  if (store.getFavoriteResult === undefined) {
    return 0
  }
  return Math.ceil(store.getFavoriteResult.total / PAGE_SIZE)
})

const folderOptions = computed<SelectProps['options']>(() => [
  { label: '全部收藏', value: 0 },
  ...(store.getFavoriteResult?.folderList || []).map((folder) => ({
    label: folder.name,
    value: parseInt(folder.FID),
  })),
])

watch(
  () => store.userProfile,
  async () => {
    if (store.userProfile === undefined) {
      store.getFavoriteResult = undefined
      initializedFromProfile = false
      return
    }
    if (initializedFromProfile) {
      return
    }
    initializedFromProfile = true
    await getFavourite(initialFolderId, initialPage, initialSort)
  },
  { immediate: true },
)

/** 按文件夹、页码和排序加载收藏夹。 */
async function getFavourite(folderId: number, page: number, sort: FavoriteSort) {
  const requestId = ++requestSequence
  folderIdSelected.value = folderId
  sortSelected.value = sort
  pageSelected.value = page
  replaceTabQuery('favorite', {
    folderId: folderId > 0 ? folderId : undefined,
    sort: sort === 'FavoriteTime' ? undefined : sort,
    page: page > 1 ? page : undefined,
  })
  loading.value = true
  try {
    const result = await commands.getFavoriteFolder(folderId, page, sort)
    if (requestId !== requestSequence) {
      return
    }
    if (result.status === 'error') {
      message.error(result.error.message || '获取收藏夹失败')
      return
    }
    store.getFavoriteResult = result.data
  } finally {
    if (requestId === requestSequence) {
      loading.value = false
    }
  }
}

/** 同步收藏夹并刷新当前列表。 */
async function syncFavoriteFolder() {
  if (syncing.value) return
  syncing.value = true
  try {
    const result = await commands.syncFavoriteFolder()
    if (result.status === 'error') {
      message.error(result.error.message || '同步收藏夹失败')
      return
    }
    await getFavourite(folderIdSelected.value, 1, sortSelected.value)
    message.success('收藏夹已同步')
  } finally {
    syncing.value = false
  }
}

/** 提示并打开 JM 登录弹窗。 */
function requestLogin() {
  window.dispatchEvent(new CustomEvent('jm:open-login'))
}
</script>

<template>
  <div class="flex h-full flex-col">
    <div
      v-if="store.userProfile !== undefined && store.getFavoriteResult !== undefined"
      class="shrink-0 px-4 pb-3 pt-4 lg:px-6 lg:pt-5">
      <div class="flex flex-wrap items-center gap-2.5 rounded-2xl border border-[#e9edf2] bg-white p-3 shadow-sm">
        <n-select
          v-model:value="folderIdSelected"
          class="w-[190px]"
          :options="folderOptions"
          :show-checkmark="false"
          @update:value="getFavourite($event, 1, sortSelected)" />
        <n-select
          v-model:value="sortSelected"
          class="w-[136px]"
          :options="sortOptions"
          :show-checkmark="false"
          @update:value="getFavourite(folderIdSelected, 1, $event)" />
        <n-button type="primary" secondary :loading="syncing" @click="syncFavoriteFolder">同步收藏夹</n-button>
        <download-all-favorite-button />
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-auto px-4 pb-4 lg:px-6">
      <div v-if="store.userProfile === undefined" class="flex min-h-[52vh] items-center justify-center">
        <div class="w-full max-w-md rounded-3xl border border-[#e9edf2] bg-white px-8 py-10 text-center shadow-sm">
          <span class="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl bg-[#fff4ec] text-[#f97316]">
            <PhBookmarks :size="28" />
          </span>
          <h2 class="mt-4 text-[17px] font-700 text-[#334155]">登录后查看收藏夹</h2>
          <p class="mt-2 text-[12px] leading-6 text-[#8a94a6]">
            收藏夹数据来自 JM 账号，登录后即可浏览、同步和批量下载。
          </p>
          <n-button class="mt-5" type="primary" @click="requestLogin">
            <template #icon>
              <n-icon><PhUser /></n-icon>
            </template>
            登录 JM
          </n-button>
        </div>
      </div>

      <div
        v-else-if="loading && store.getFavoriteResult === undefined"
        class="flex min-h-[44vh] items-center justify-center">
        <n-spin size="medium" />
      </div>

      <div v-else-if="store.getFavoriteResult === undefined" class="flex min-h-[44vh] items-center justify-center">
        <n-empty description="收藏夹暂时无法加载">
          <template #extra>
            <n-button size="small" quaternary @click="getFavourite(initialFolderId, initialPage, initialSort)">
              重试
            </n-button>
          </template>
        </n-empty>
      </div>

      <div v-else-if="store.getFavoriteResult.list.length === 0" class="flex min-h-[44vh] items-center justify-center">
        <n-empty description="这个收藏夹还是空的">
          <template #icon>
            <PhBookmarks :size="44" class="text-[#cbd5e1]" />
          </template>
        </n-empty>
      </div>

      <template v-else>
        <div class="mb-3 flex items-center gap-2 text-[12px] text-[#8a94a6]">
          <span>共 {{ store.getFavoriteResult.total }} 部</span>
          <span class="text-[#cbd5e1]">·</span>
          <span>第 {{ pageSelected }} / {{ favoritePageCount || 1 }} 页</span>
        </div>
        <div class="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          <ComicCard
            v-for="comicInFavorite in store.getFavoriteResult.list"
            :key="comicInFavorite.id"
            :comic-id="comicInFavorite.id"
            :comic-title="comicInFavorite.name"
            :comic-author="comicInFavorite.author"
            :comic-category="comicInFavorite.category"
            :comic-category-sub="comicInFavorite.categorySub"
            :comic-downloaded="comicInFavorite.isDownloaded"
            :comic-download-dir="comicInFavorite.comicDownloadDir"
            :comic-image="comicInFavorite.image" />
        </div>
      </template>
    </div>

    <div v-if="favoritePageCount > 1" class="shrink-0 border-t border-[#eef1f5] bg-white/80 px-4 py-3 backdrop-blur">
      <n-pagination
        class="justify-center"
        :page-count="favoritePageCount"
        :page="pageSelected"
        :page-slot="7"
        show-quick-jumper
        @update:page="getFavourite(folderIdSelected, $event, sortSelected)" />
    </div>
  </div>
</template>
