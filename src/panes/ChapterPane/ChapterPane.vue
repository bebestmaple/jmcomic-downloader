<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { commands, type ChapterInfo, type ReadingProgress } from '../../bindings.ts'
import { isChapterLocallyReadable } from '../../utils/chapter.ts'
import { useStore } from '../../store.ts'
import ChapterDownloadPanel from './components/ChapterDownloadPanel.vue'
import ChapterExportPanel from './components/ChapterExportPanel.vue'
import { NButton } from 'naive-ui/es/button/index'
import { NEmpty } from 'naive-ui/es/empty/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { useMessage } from 'naive-ui/es/message/index'
import { PhArrowLeft } from '@phosphor-icons/vue'
import { enterReaderFromChapter, navigateToTab } from '../../router.ts'

/** 章节面板模式：下载或导出。 */
export type ChapterPaneMode = 'download' | 'export'

const store = useStore()
const message = useMessage()

const chapterPaneMode = ref<ChapterPaneMode>('download')
const coverFailed = ref(false)
const chapterProgresses = ref<Map<number, ReadingProgress>>(new Map())
let progressRequestId = 0

/** 批量读取当前漫画各章节阅读进度，供续读入口和章节卡片标记使用。 */
async function loadComicProgress() {
  const comicId = store.pickedComic?.id
  if (comicId === undefined) {
    chapterProgresses.value = new Map()
    return
  }
  const requestId = ++progressRequestId
  try {
    const list = await commands.getComicProgress(comicId)
    if (requestId !== progressRequestId || store.pickedComic?.id !== comicId) {
      return
    }
    chapterProgresses.value = new Map(list.map((progress) => [progress.chapterId, progress]))
  } catch {
    // 阅读进度只用于增强标记，失败时继续展示章节列表
  }
}

watch(
  () => store.pickedComic,
  () => {
    chapterPaneMode.value = 'download'
    coverFailed.value = false
    void loadComicProgress()
  },
  // 刷新直达详情页时 pickedComic 在组件挂载前已存在，需要立即加载章节进度。
  { immediate: true },
)

const authorText = computed(() => store.pickedComic?.author.join(' / ') || '未知')
const tags = computed(() => store.pickedComic?.tags.slice(0, 5) ?? [])
const downloadedChapterCount = computed(
  () =>
    store.pickedComic?.chapterInfos.filter((chapter) => isChapterLocallyReadable(chapter)).length ?? 0,
)
const coverSrc = computed(() => {
  if (store.pickedComic === undefined) {
    return ''
  }
  return coverFailed.value
    ? `https://cdn-msp2.jmapiproxy2.cc/media/albums/${store.pickedComic.id}_3x4.jpg`
    : `/api/v1/library/comics/${store.pickedComic.id}/cover`
})
const orderedChapters = computed(() =>
  (store.pickedComic?.chapterInfos ?? []).slice().sort((left, right) => left.order - right.order),
)
/** 最近阅读过且未读完的本地可读章节。 */
const resumeTarget = computed<{ chapter: ChapterInfo; progress: ReadingProgress } | undefined>(() => {
  let latest: { chapter: ChapterInfo; progress: ReadingProgress } | undefined
  for (const chapter of orderedChapters.value) {
    if (!isChapterLocallyReadable(chapter)) {
      continue
    }
    const progress = chapterProgresses.value.get(chapter.chapterId)
    if (progress === undefined || progress.completed || progress.page <= 0) {
      continue
    }
    if (latest === undefined || progress.updatedAt > latest.progress.updatedAt) {
      latest = { chapter, progress }
    }
  }
  return latest
})
const firstReadableChapter = computed(
  () =>
    resumeTarget.value?.chapter ??
    orderedChapters.value.find((chapter) => isChapterLocallyReadable(chapter)) ??
    orderedChapters.value[0],
)
const startReadingLabel = computed(() => (resumeTarget.value !== undefined ? '继续阅读' : '开始阅读'))

/** 打开当前漫画的阅读入口：优先续读最近未读完的本地章节，否则选择已下载章节或第一话在线阅读。 */
function startReading() {
  if (store.pickedComic === undefined || firstReadableChapter.value === undefined) {
    message.warning('这本漫画还没有章节')
    return
  }
  const resumePage = resumeTarget.value?.progress.page ?? 0
  if (!enterReaderFromChapter(store.pickedComic, firstReadableChapter.value.chapterId, resumePage)) {
    message.warning('章节不存在')
  }
}

const backLabel = computed(() => {
  switch (store.chapterReturnTab) {
    case 'favorite':
      return '收藏夹'
    case 'weekly':
      return '每周必看'
    case 'downloaded':
      return '本地库存'
    case 'progress':
      return '下载任务'
    default:
      return '搜索'
  }
})

/** 返回进入章节详情前的页面。 */
function goBack() {
  navigateToTab(store.chapterReturnTab === 'chapter' ? 'search' : store.chapterReturnTab)
}

/** 重新拉取漫画详情并刷新章节状态。 */
async function reloadPickedComic() {
  if (store.pickedComic === undefined) {
    return
  }
  const result = await commands.getComic(store.pickedComic.id)
  if (result.status === 'error') {
    message.error(result.error.message || '刷新漫画信息失败')
    return
  }
  store.pickedComic = result.data
}

onMounted(() => {
  window.addEventListener('jm:reading-progress', loadComicProgress)
  window.addEventListener('jm:library-changed', loadComicProgress)
})

onUnmounted(() => {
  window.removeEventListener('jm:reading-progress', loadComicProgress)
  window.removeEventListener('jm:library-changed', loadComicProgress)
})
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="flex h-12 shrink-0 items-center gap-3 px-4 lg:px-6">
      <n-button quaternary size="small" @click="goBack">
        <template #icon>
          <n-icon :size="17"><PhArrowLeft /></n-icon>
        </template>
        返回{{ backLabel }}
      </n-button>
      <span v-if="store.pickedComic !== undefined" class="truncate text-[12px] text-[#9aa4b2]">
        共 {{ store.pickedComic.chapterInfos.length }} 章 · 本地 {{ downloadedChapterCount }} 章
      </span>
      <n-button
        v-if="firstReadableChapter !== undefined"
        class="ml-auto shrink-0"
        size="small"
        type="primary"
        secondary
        @click="startReading">
        {{ startReadingLabel }}
      </n-button>
    </div>

    <div class="min-h-0 flex-1 overflow-auto px-4 pb-5 lg:px-6">
      <div
        v-if="store.pickedComic === undefined"
        class="flex min-h-[52vh] items-center justify-center rounded-3xl border border-dashed border-[#dfe5ec] bg-white/60">
        <n-empty description="请先从搜索、收藏夹、每周必看或本地库存选择一本漫画" />
      </div>

      <div
        v-else
        class="mx-auto grid max-w-[1440px] gap-4 sm:grid-cols-[170px_minmax(0,1fr)] xl:grid-cols-[228px_minmax(0,1fr)]">
        <aside class="self-start sm:sticky sm:top-0">
          <div class="overflow-hidden rounded-2xl border border-[#e9edf2] bg-white shadow-sm">
            <img
              :src="coverSrc"
              :alt="store.pickedComic.name"
              class="mx-auto aspect-[3/4] w-full max-w-[220px] object-cover sm:max-w-none"
              loading="eager"
              referrerpolicy="no-referrer"
              @error="coverFailed = true" />
            <div class="p-4">
              <h2 class="line-clamp-3 text-[15px] font-700 leading-6 text-[#1e293b]">{{ store.pickedComic.name }}</h2>
              <div class="mt-2 line-clamp-2 text-[11px] leading-5 text-[#8a94a6]">作者：{{ authorText }}</div>

              <div v-if="tags.length > 0" class="mt-3 flex flex-wrap gap-1.5">
                <span
                  v-for="tag in tags"
                  :key="tag"
                  class="rounded-md bg-[#f8fafc] px-2 py-0.5 text-[10px] text-[#64748b] ring-1 ring-[#eef2f7]">
                  {{ tag }}
                </span>
              </div>

              <div class="mt-4 grid grid-cols-2 gap-2 border-t border-[#f1f5f9] pt-3 text-center">
                <div>
                  <div class="text-[16px] font-700 tabular-nums text-[#334155]">
                    {{ store.pickedComic.total_views }}
                  </div>
                  <div class="text-[10px] text-[#9aa4b2]">浏览</div>
                </div>
                <div>
                  <div class="text-[16px] font-700 tabular-nums text-[#334155]">{{ store.pickedComic.likes }}</div>
                  <div class="text-[10px] text-[#9aa4b2]">爱心</div>
                </div>
              </div>
            </div>
          </div>
        </aside>

        <section
          class="flex min-h-[480px] flex-col overflow-hidden rounded-2xl border border-[#e9edf2] bg-white shadow-sm"
          style="height: calc(100vh - 188px); max-height: 860px">
          <ChapterDownloadPanel
            v-if="chapterPaneMode === 'download'"
            v-model:chapter-pane-mode="chapterPaneMode"
            :reload="reloadPickedComic"
            :chapter-progresses="chapterProgresses" />
          <ChapterExportPanel v-else v-model:chapter-pane-mode="chapterPaneMode" :reload="reloadPickedComic" />
        </section>
      </div>
    </div>
  </div>
</template>
