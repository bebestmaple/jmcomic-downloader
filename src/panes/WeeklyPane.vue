<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { GetWeeklyInfoRespData, commands } from '../bindings.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { NTabPane, NTabs } from 'naive-ui/es/tabs/index'
import { useMessage } from 'naive-ui/es/message/index'
import type { SelectProps } from 'naive-ui/es/select/index'
import ComicCard from '../components/ComicCard.vue'
import { useStore } from '../store.ts'
import { PhCalendarDots } from '@phosphor-icons/vue'
import { getRouteQuery, replaceTabQuery } from '../router.ts'

const store = useStore()
const message = useMessage()

const weeklyInfo = ref<GetWeeklyInfoRespData>()
const routeQuery = getRouteQuery()
let initialCategoryId: string | undefined = routeQuery.get('categoryId') ?? undefined
let initialTypeId: string | undefined = routeQuery.get('typeId') ?? undefined
const selectedCategoryId = ref('')
const currentWeeklyTypeId = ref('')
const loading = ref(false)
const infoLoading = ref(true)
const infoError = ref('')
const weeklyError = ref('')
let ready = false
let requestSequence = 0

const categoryOptions = computed<SelectProps['options']>(() =>
  weeklyInfo.value?.categories.map((category) => ({
    label: category.time,
    value: category.id,
  })),
)

onMounted(loadWeeklyInfo)

/** 加载每周必看的档期与分类。 */
async function loadWeeklyInfo() {
  infoLoading.value = true
  infoError.value = ''
  try {
    const result = await commands.getWeeklyInfo()
    if (result.status === 'error') {
      infoError.value = result.error.message || '获取每周必看信息失败'
      return
    }

    weeklyInfo.value = result.data
    const firstCategory = result.data.categories[0]
    const lastType = result.data.type[result.data.type.length - 1]
    if (firstCategory === undefined || lastType === undefined) {
      infoError.value = '每周必看数据为空'
      return
    }

    const targetCategory = result.data.categories.find((category) => category.id === initialCategoryId) ?? firstCategory
    const targetType = result.data.type.find((type) => type.id === initialTypeId) ?? lastType
    selectedCategoryId.value = targetCategory.id
    currentWeeklyTypeId.value = targetType.id
    replaceTabQuery('weekly', { categoryId: targetCategory.id, typeId: targetType.id })
    ready = true
    await getWeekly()
  } finally {
    infoLoading.value = false
  }
}

watch([selectedCategoryId, currentWeeklyTypeId], () => {
  if (ready) {
    replaceTabQuery('weekly', { categoryId: selectedCategoryId.value, typeId: currentWeeklyTypeId.value })
    void getWeekly()
  }
})

/** 按当前档期和分类加载漫画。 */
async function getWeekly() {
  if (selectedCategoryId.value === '' || currentWeeklyTypeId.value === '') {
    return
  }
  const requestId = ++requestSequence
  loading.value = true
  weeklyError.value = ''
  store.getWeeklyResult = undefined
  try {
    const result = await commands.getWeekly(selectedCategoryId.value, currentWeeklyTypeId.value)
    if (requestId !== requestSequence) {
      return
    }
    if (result.status === 'error') {
      weeklyError.value = result.error.message || '获取每周必看失败'
      message.error(weeklyError.value)
      return
    }
    store.getWeeklyResult = result.data
  } finally {
    if (requestId === requestSequence) {
      loading.value = false
    }
  }
}
</script>

<template>
  <div v-if="weeklyInfo !== undefined" class="flex h-full flex-col">
    <div class="shrink-0 px-4 pb-2 pt-4 lg:px-6 lg:pt-5">
      <div class="flex flex-wrap items-center gap-3 rounded-2xl border border-[#e9edf2] bg-white p-3 shadow-sm">
        <n-select
          v-model:value="selectedCategoryId"
          class="w-[220px]"
          :options="categoryOptions"
          :show-checkmark="false" />
        <div class="ml-auto hidden items-center gap-2 text-[11px] text-[#9aa4b2] sm:flex">
          <PhCalendarDots :size="16" class="text-[#f97316]" />
          <span>数据来自 JM 每周必看</span>
        </div>
      </div>
    </div>

    <n-tabs
      v-model:value="currentWeeklyTypeId"
      class="min-h-0 flex-1 overflow-hidden px-4 lg:px-6"
      type="line"
      animated>
      <n-tab-pane
        v-for="weeklyType in weeklyInfo.type"
        :key="weeklyType.id"
        class="h-full overflow-auto pb-4"
        :name="weeklyType.id"
        :tab="weeklyType.title">
        <div v-if="loading" class="flex min-h-[36vh] items-center justify-center">
          <n-spin size="medium" />
        </div>

        <div v-else-if="store.getWeeklyResult === undefined" class="flex min-h-[36vh] items-center justify-center">
          <n-empty :description="weeklyError || '该档期暂时没有内容'">
            <template v-if="weeklyError" #extra>
              <n-button size="small" secondary type="primary" @click="getWeekly">重试</n-button>
            </template>
          </n-empty>
        </div>

        <div v-else-if="store.getWeeklyResult.list.length === 0" class="flex min-h-[36vh] items-center justify-center">
          <n-empty description="该分类下暂无漫画" />
        </div>

        <template v-else>
          <div class="mb-3 flex items-center gap-2 text-[12px] text-[#8a94a6]">
            <span>共 {{ store.getWeeklyResult.total }} 部</span>
            <span class="text-[#cbd5e1]">·</span>
            <span>{{ weeklyType.title }}</span>
          </div>
          <div
            class="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
            <ComicCard
              v-for="comicInWeekly in store.getWeeklyResult.list"
              :key="comicInWeekly.id"
              :comic-id="comicInWeekly.id"
              :comic-title="comicInWeekly.name"
              :comic-author="comicInWeekly.author"
              :comic-category="comicInWeekly.category"
              :comic-category-sub="comicInWeekly.category_sub"
              :comic-downloaded="comicInWeekly.is_downloaded"
              :comic-download-dir="comicInWeekly.comic_download_dir"
              :comic-image="comicInWeekly.image" />
          </div>
        </template>
      </n-tab-pane>
    </n-tabs>
  </div>

  <div v-else class="flex h-full items-center justify-center p-6">
    <n-spin v-if="infoLoading" size="medium" />
    <n-empty v-else :description="infoError || '每周必看暂时不可用'">
      <template #extra>
        <n-button size="small" secondary type="primary" @click="loadWeeklyInfo">重试</n-button>
      </template>
    </n-empty>
  </div>
</template>
