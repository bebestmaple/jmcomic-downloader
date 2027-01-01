<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import ComicCard from '../components/ComicCard.vue'
import { commands, RankingCategory, RankingPeriod, SearchResult } from '../bindings.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NPagination } from 'naive-ui/es/pagination/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSkeleton } from 'naive-ui/es/skeleton/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { SelectProps } from 'naive-ui/es/select/index'
import { PhArrowClockwise, PhCompass, PhFire, PhSparkle, PhTrophy } from '@phosphor-icons/vue'

type RecommendMode = 'Featured' | RankingPeriod

const message = useMessage()

const modes: { value: RecommendMode; label: string; icon: typeof PhCompass }[] = [
  { value: 'Featured', label: '编辑精选', icon: PhSparkle },
  { value: 'Day', label: '今日热门', icon: PhFire },
  { value: 'Week', label: '本周热门', icon: PhTrophy },
  { value: 'Month', label: '本月热门', icon: PhTrophy },
]

const categoryOptions: SelectProps['options'] = [
  { label: '全部分类', value: 'All' },
  { label: '同人', value: 'Doujin' },
  { label: '单本', value: 'Single' },
  { label: '短篇', value: 'Short' },
  { label: '其他', value: 'Another' },
  { label: '韩漫', value: 'Hanman' },
  { label: '美漫', value: 'Meiman' },
  { label: 'Cosplay', value: 'DoujinCosplay' },
  { label: '3D', value: 'ThreeD' },
  { label: '英文站', value: 'EnglishSite' },
]

const PAGE_SIZE = 80

const mode = ref<RecommendMode>('Featured')
const category = ref<RankingCategory>('All')
const rankPage = ref(1)
const featured = ref<SearchResult>()
const featuredLoading = ref(false)
const featuredError = ref('')
const featuredLoaded = ref(false)
const ranking = ref<SearchResult>()
const rankingLoading = ref(false)
const rankingError = ref('')
let rankingRequestSeq = 0

const currentResult = computed(() => (mode.value === 'Featured' ? featured.value : ranking.value))
const currentLoading = computed(() => (mode.value === 'Featured' ? featuredLoading.value : rankingLoading.value))
const currentError = computed(() => (mode.value === 'Featured' ? featuredError.value : rankingError.value))
const showSkeleton = computed(() => currentLoading.value && currentResult.value === undefined)
const rankingOffset = computed(() => (rankPage.value - 1) * PAGE_SIZE)
const rankingPageCount = computed(() => {
  if (ranking.value === undefined) {
    return 0
  }
  return Math.ceil(ranking.value.total / PAGE_SIZE)
})
const currentSummary = computed(() => {
  const result = currentResult.value
  if (result === undefined) {
    return ''
  }
  if (mode.value === 'Featured') {
    return `精选 ${result.content.length} 部`
  }
  return `共 ${result.total} 部`
})

/** 加载编辑精选，可选强制刷新。 */
async function loadFeatured(force = false) {
  if (featuredLoading.value || (!force && featuredLoaded.value)) {
    return
  }
  featuredLoading.value = true
  featuredError.value = ''
  try {
    const result = await commands.getRecommend()
    if (result.status === 'error') {
      featuredError.value = result.error.message || '获取推荐失败'
      return
    }
    featured.value = result.data
    featuredLoaded.value = true
  } finally {
    featuredLoading.value = false
  }
}

/** 加载指定页的排行榜。 */
async function loadRanking(page: number) {
  if (rankingLoading.value) {
    return
  }
  const requestSeq = ++rankingRequestSeq
  rankingLoading.value = true
  rankingError.value = ''
  rankPage.value = page
  try {
    const result = await commands.getRanking(mode.value as RankingPeriod, page, category.value)
    if (requestSeq !== rankingRequestSeq) {
      return
    }
    if (result.status === 'error') {
      rankingError.value = result.error.message || '获取热门排行失败'
      message.error(rankingError.value)
      return
    }
    ranking.value = result.data
  } finally {
    if (requestSeq === rankingRequestSeq) {
      rankingLoading.value = false
    }
  }
}

/** 切换精选/日榜/周榜/月榜。 */
function selectMode(value: RecommendMode) {
  mode.value = value
  if (value === 'Featured') {
    void loadFeatured()
  } else {
    ranking.value = undefined
    void loadRanking(1)
  }
}

/** 切换排行榜分类并重新加载。 */
function selectCategory(value: RankingCategory) {
  category.value = value
  ranking.value = undefined
  void loadRanking(1)
}

/** 重试当前推荐/排行榜请求。 */
function retryCurrent() {
  if (mode.value === 'Featured') {
    void loadFeatured(true)
  } else {
    void loadRanking(rankPage.value)
  }
}

onMounted(() => {
  void loadFeatured()
})
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="shrink-0 border-b border-[#e9edf2] bg-white px-4 py-3 lg:px-6">
      <div class="flex flex-wrap items-center gap-3">
        <div class="flex max-w-full items-center gap-0.5 overflow-x-auto rounded-xl bg-[#f4f6f9] p-1">
          <button
            v-for="item in modes"
            :key="item.value"
            type="button"
            class="flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border-0 px-2 text-[12px] font-600 transition-colors sm:px-3"
            :class="
              mode === item.value
                ? 'bg-white text-[#e85d04] shadow-sm'
                : 'bg-transparent text-[#64748b] hover:text-[#162033]'
            "
            @click="selectMode(item.value)">
            <n-icon :size="15" class="shrink-0" :class="mode === item.value ? 'text-[#f97316]' : 'text-[#94a3b8]'">
              <component :is="item.icon" />
            </n-icon>
            {{ item.label }}
          </button>
        </div>

        <n-select
          v-if="mode !== 'Featured'"
          class="w-[132px] shrink-0"
          size="medium"
          :value="category"
          :options="categoryOptions"
          :show-checkmark="false"
          @update:value="selectCategory" />

        <div class="ml-auto flex items-center gap-3">
          <span v-if="currentSummary !== ''" class="text-[12px] text-[#8a94a6]">{{ currentSummary }}</span>
          <n-button
            v-if="mode === 'Featured'"
            quaternary
            circle
            size="small"
            :loading="featuredLoading"
            title="刷新推荐"
            aria-label="刷新推荐"
            @click="loadFeatured(true)">
            <template #icon>
              <n-icon :size="18"><PhArrowClockwise /></n-icon>
            </template>
          </n-button>
        </div>
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-auto px-4 py-4 lg:px-6">
      <div
        v-if="showSkeleton"
        class="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        <div v-for="index in 10" :key="index" class="overflow-hidden rounded-2xl border border-[#e9edf2] bg-white">
          <n-skeleton height="220px" :sharp="false" />
          <div class="p-3">
            <n-skeleton text :repeat="2" />
            <n-skeleton text width="45%" class="mt-3" />
          </div>
        </div>
      </div>

      <div v-else-if="currentError !== ''" class="flex min-h-[42vh] items-center justify-center">
        <div
          class="flex w-full max-w-[560px] flex-col items-center justify-center rounded-3xl border border-dashed border-[#dfe5ec] bg-white/70 px-6 py-10 text-center">
          <span class="flex h-14 w-14 items-center justify-center rounded-2xl bg-[#fff4ec] text-[#f97316]">
            <PhCompass :size="28" />
          </span>
          <h2 class="mt-4 text-[16px] font-700 text-[#334155]">推荐加载失败</h2>
          <p class="mt-2 max-w-md text-[12px] leading-5 text-[#8a94a6]">{{ currentError }}</p>
          <n-button class="mt-4" secondary type="primary" @click="retryCurrent">重试</n-button>
        </div>
      </div>

      <div
        v-else-if="currentResult === undefined || currentResult.content.length === 0"
        class="flex min-h-[42vh] items-center justify-center">
        <div
          class="flex w-full max-w-[560px] flex-col items-center justify-center rounded-3xl border border-dashed border-[#dfe5ec] bg-white/70 px-6 py-10 text-center">
          <span class="flex h-14 w-14 items-center justify-center rounded-2xl bg-[#f8fafc] text-[#94a3b8]">
            <PhCompass :size="28" />
          </span>
          <h2 class="mt-4 text-[16px] font-700 text-[#334155]">
            {{ mode === 'Featured' ? '暂无推荐内容' : '该分类暂无排行数据' }}
          </h2>
          <p class="mt-2 text-[12px] text-[#8a94a6]">稍后再试，或切换分类查看其他热门漫画。</p>
          <n-button class="mt-4" quaternary @click="retryCurrent">重新加载</n-button>
        </div>
      </div>

      <template v-else>
        <div class="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          <ComicCard
            v-for="(comicInSearch, index) in currentResult.content"
            :key="comicInSearch.id"
            :comic-id="comicInSearch.id"
            :comic-title="comicInSearch.name"
            :comic-author="comicInSearch.author"
            :comic-category="comicInSearch.category"
            :comic-category-sub="comicInSearch.categorySub"
            :comic-downloaded="comicInSearch.isDownloaded"
            :comic-download-dir="comicInSearch.comicDownloadDir"
            :comic-image="comicInSearch.image"
            :rank="mode === 'Featured' ? undefined : rankingOffset + index + 1" />
        </div>
      </template>
    </div>

    <div
      v-if="mode !== 'Featured' && rankingPageCount > 1"
      class="shrink-0 border-t border-[#eef1f5] bg-white/80 px-4 py-3 backdrop-blur">
      <n-pagination
        class="justify-center"
        :page-count="rankingPageCount"
        :page="rankPage"
        :page-slot="7"
        show-quick-jumper
        @update:page="loadRanking" />
    </div>
  </div>
</template>
