<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { commands, SearchScope, SearchSort, SearchTime } from '../bindings.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NInput } from 'naive-ui/es/input/index'
import { NPagination } from 'naive-ui/es/pagination/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSkeleton } from 'naive-ui/es/skeleton/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { SelectProps } from 'naive-ui/es/select/index'
import ComicCard from '../components/ComicCard.vue'
import { PhCompass, PhMagnifyingGlass } from '@phosphor-icons/vue'
import { useStore } from '../store.ts'
import { getRouteQuery, navigateToTab, openChapter, queryEnum, queryNumber, replaceTabQuery } from '../router.ts'

const store = useStore()
const message = useMessage()

const sortOptions: SelectProps['options'] = [
  { label: '最新', value: 'Latest' },
  { label: '最多点击', value: 'View' },
  { label: '最多图片', value: 'Picture' },
  { label: '最多爱心', value: 'Like' },
]

const scopeOptions: SelectProps['options'] = [
  { label: '站内', value: 'Site' },
  { label: '作品', value: 'Work' },
  { label: '作者', value: 'Author' },
  { label: '标签', value: 'Tag' },
  { label: '角色', value: 'Actor' },
]

const timeOptions: SelectProps['options'] = [
  { label: '全部时间', value: 'All' },
  { label: '今天', value: 'Day' },
  { label: '本周', value: 'Week' },
  { label: '本月', value: 'Month' },
]

const PAGE_SIZE = 80
const routeQuery = getRouteQuery()
const initialKeyword = (routeQuery.get('keyword') ?? '').trim()
const initialSort = queryEnum<SearchSort>(routeQuery, 'sort', ['Latest', 'View', 'Picture', 'Like'], 'Latest')
const initialScope = queryEnum<SearchScope>(routeQuery, 'scope', ['Site', 'Work', 'Author', 'Tag', 'Actor'], 'Site')
const initialTime = queryEnum<SearchTime>(routeQuery, 'time', ['All', 'Day', 'Week', 'Month'], 'All')
const initialPage = Math.max(1, Math.trunc(queryNumber(routeQuery, 'page', 1)))
const searchInput = ref(initialKeyword)
const searching = ref(false)
const sortSelected = ref<SearchSort>(initialSort)
const scopeSelected = ref<SearchScope>(initialScope)
const timeSelected = ref<SearchTime>(initialTime)
const searchPage = ref(initialPage)
const hasSearched = ref(false)
const searchedKeyword = ref('')

const searchPageCount = computed(() => {
  if (store.searchResult === undefined) {
    return 0
  }
  return Math.ceil(store.searchResult.total / PAGE_SIZE)
})

const showInitialState = computed(() => !searching.value && store.searchResult === undefined && !hasSearched.value)

const showEmptyState = computed(() => !searching.value && store.searchResult === undefined && hasSearched.value)

const resultSummary = computed(() => {
  if (store.searchResult === undefined) {
    return ''
  }
  return `共 ${store.searchResult.total} 部`
})

/** 执行搜索请求并维护加载/错误状态。 */
async function search(keyword: string, page: number, sort: SearchSort, scope: SearchScope, time: SearchTime) {
  const trimmedKeyword = keyword.trim()
  if (trimmedKeyword === '') {
    // 推荐已拆成独立页面，空关键词直接跳转过去，仍然能看到推荐列表。
    navigateToTab('recommend')
    return
  }
  if (searching.value) {
    message.warning('有搜索正在进行，请稍后再试')
    return
  }

  searching.value = true
  searchPage.value = page

  try {
    const result = await commands.search(trimmedKeyword, page, sort, scope, time)
    if (result.status === 'error') {
      message.error(result.error.message || '搜索失败，请检查网络或切换 API 线路')
      return
    }

    const searchResultVariant = result.data
    if ('SearchResult' in searchResultVariant) {
      const respData = searchResultVariant.SearchResult
      hasSearched.value = true
      searchedKeyword.value = trimmedKeyword
      store.searchResult = respData.content.length > 0 ? respData : undefined
      replaceTabQuery('search', {
        keyword: trimmedKeyword,
        page: page > 1 ? page : undefined,
        sort: sort === 'Latest' ? undefined : sort,
        scope: scope === 'Site' ? undefined : scope,
        time: time === 'All' ? undefined : time,
      })
    } else if ('Comic' in searchResultVariant) {
      openChapter(searchResultVariant.Comic, 'search')
    }
  } finally {
    searching.value = false
  }
}

/** 从第一页开始执行搜索。 */
function runSearch(page = 1) {
  void search(searchInput.value, page, sortSelected.value, scopeSelected.value, timeSelected.value)
}

/** 回车时触发搜索。 */
function handleEnter(event: KeyboardEvent) {
  // 使用中文输入法时，按 Enter 确认候选词也会触发 keydown，此时不应发起搜索
  if (event.isComposing || event.keyCode === 229) {
    return
  }
  runSearch(1)
}

/** 切换排序并重新搜索。 */
function handleSortChange(value: SearchSort) {
  sortSelected.value = value
  if (hasSearched.value || searchInput.value.trim() !== '') {
    runSearch(1)
  }
}

/** 切换搜索范围并重新搜索。 */
function handleScopeChange(value: SearchScope) {
  scopeSelected.value = value
  if (hasSearched.value || searchInput.value.trim() !== '') {
    runSearch(1)
  }
}

/** 切换时间范围并重新搜索。 */
function handleTimeChange(value: SearchTime) {
  timeSelected.value = value
  if (hasSearched.value || searchInput.value.trim() !== '') {
    runSearch(1)
  }
}

/** 返回推荐页。 */
function goRecommend() {
  navigateToTab('recommend')
}

/** 清空关键词和搜索结果。 */
function clearSearch() {
  searchInput.value = ''
  store.searchResult = undefined
  hasSearched.value = false
  searchedKeyword.value = ''
  searchPage.value = 1
  replaceTabQuery('search', {})
}

onMounted(() => {
  if (initialKeyword !== '') {
    void search(initialKeyword, initialPage, initialSort, initialScope, initialTime)
  }
})
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="shrink-0 px-4 pb-3 pt-4 lg:px-6 lg:pt-5">
      <div class="grid grid-cols-2 gap-2.5 min-[375px]:grid-cols-3 sm:flex sm:flex-wrap sm:items-center">
        <n-input
          v-model:value="searchInput"
          class="col-span-2 w-full min-w-0 min-[375px]:col-span-3 sm:w-auto sm:min-w-[220px] sm:flex-1"
          size="large"
          round
          clearable
          placeholder="搜索标题、作者或 JM 号"
          @keydown.enter="handleEnter">
          <template #prefix>
            <n-icon :size="19" class="text-[#94a3b8]"><PhMagnifyingGlass /></n-icon>
          </template>
        </n-input>
        <n-select
          class="w-full sm:w-[108px] sm:shrink-0"
          :value="scopeSelected"
          :options="scopeOptions"
          :show-checkmark="false"
          size="large"
          @update:value="handleScopeChange" />
        <n-select
          class="w-full sm:w-[120px] sm:shrink-0"
          :value="timeSelected"
          :options="timeOptions"
          :show-checkmark="false"
          size="large"
          @update:value="handleTimeChange" />
        <n-select
          class="col-span-2 w-full min-[375px]:col-span-1 sm:w-[128px] sm:shrink-0"
          :value="sortSelected"
          :options="sortOptions"
          :show-checkmark="false"
          size="large"
          @update:value="handleSortChange" />
        <n-button
          type="primary"
          size="large"
          class="col-span-2 w-full min-[375px]:col-span-3 sm:w-auto sm:shrink-0 sm:px-6"
          :loading="searching"
          @click="runSearch(1)">
          <template #icon>
            <n-icon :size="18"><PhMagnifyingGlass /></n-icon>
          </template>
          搜索
        </n-button>
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-auto px-4 pb-4 lg:px-6">
      <div
        v-if="searching && store.searchResult === undefined"
        class="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        <div v-for="index in 10" :key="index" class="overflow-hidden rounded-2xl border border-[#e9edf2] bg-white">
          <n-skeleton height="220px" :sharp="false" />
          <div class="p-3">
            <n-skeleton text :repeat="2" />
            <n-skeleton text width="45%" class="mt-3" />
          </div>
        </div>
      </div>

      <div v-else-if="showInitialState" class="flex min-h-[46vh] items-center justify-center">
        <div
          class="flex w-full max-w-[560px] flex-col items-center justify-center rounded-3xl border border-dashed border-[#dfe5ec] bg-white/70 px-6 py-12 text-center">
          <span class="flex h-16 w-16 items-center justify-center rounded-2xl bg-[#fff4ec] text-[#f97316]">
            <PhCompass :size="34" />
          </span>
          <h2 class="mt-5 text-[18px] font-700 tracking-tight text-[#1e293b]">发现你想看的漫画</h2>
          <p class="mt-2 max-w-md text-[12px] leading-6 text-[#8a94a6]">
            输入标题、作者或 JM 号开始搜索；也可以先去推荐页看看官方精选和热门排行。
          </p>
          <n-button class="mt-5" secondary type="primary" @click="goRecommend">浏览推荐</n-button>
        </div>
      </div>

      <div v-else-if="showEmptyState" class="flex min-h-[40vh] items-center justify-center">
        <div
          class="flex w-full max-w-[560px] flex-col items-center justify-center rounded-3xl border border-dashed border-[#dfe5ec] bg-white/70 px-6 py-10 text-center">
          <span class="flex h-14 w-14 items-center justify-center rounded-2xl bg-[#f8fafc] text-[#94a3b8]">
            <PhMagnifyingGlass :size="28" />
          </span>
          <h2 class="mt-4 text-[16px] font-700 text-[#334155]">没有找到相关漫画</h2>
          <p class="mt-2 text-[12px] text-[#8a94a6]">
            没有匹配“{{ searchedKeyword }}”的结果，换个关键词、范围或时间试试。
          </p>
          <n-button class="mt-4" quaternary @click="clearSearch">清空搜索</n-button>
        </div>
      </div>

      <template v-else-if="store.searchResult !== undefined">
        <div class="mb-3 flex items-center gap-2 text-[12px] text-[#8a94a6]">
          <span>{{ resultSummary }}</span>
          <span v-if="searchPageCount > 1" class="text-[#cbd5e1]">·</span>
          <span v-if="searchPageCount > 1">第 {{ searchPage }} / {{ searchPageCount }} 页</span>
        </div>
        <div class="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          <ComicCard
            v-for="comicInSearch in store.searchResult.content"
            :key="comicInSearch.id"
            :comic-id="comicInSearch.id"
            :comic-title="comicInSearch.name"
            :comic-author="comicInSearch.author"
            :comic-category="comicInSearch.category"
            :comic-category-sub="comicInSearch.categorySub"
            :comic-downloaded="comicInSearch.isDownloaded"
            :comic-download-dir="comicInSearch.comicDownloadDir"
            :comic-image="comicInSearch.image" />
        </div>
      </template>
    </div>

    <div v-if="searchPageCount > 1" class="shrink-0 border-t border-[#eef1f5] bg-white/80 px-4 py-3 backdrop-blur">
      <n-pagination
        class="justify-center"
        :page-count="searchPageCount"
        :page="searchPage"
        :page-slot="7"
        show-quick-jumper
        @update:page="runSearch" />
    </div>
  </div>
</template>
