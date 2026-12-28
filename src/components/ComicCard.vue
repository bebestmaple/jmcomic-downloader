<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { CategoryRespData, CategorySubRespData, commands } from '../bindings.ts'
import { useStore } from '../store.ts'
import { NButton } from 'naive-ui/es/button/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NSpin } from 'naive-ui/es/spin/index'
import { useMessage } from 'naive-ui/es/message/index'
import { openChapter } from '../router.ts'
import { PhDownloadSimple, PhImage } from '@phosphor-icons/vue'

const store = useStore()
const message = useMessage()

const props = defineProps<{
  comicId: number
  comicTitle: string
  comicAuthor: string
  comicCategory: CategoryRespData
  comicCategorySub: CategorySubRespData
  comicDownloaded: boolean
  comicDownloadDir: string
  comicImage?: string
  rank?: number
}>()

const picking = ref(false)
const downloading = ref(false)
const imageFailed = ref(false)

const coverUrl = computed(() => {
  const image = props.comicImage?.trim()
  return image !== undefined && image !== ''
    ? image
    : `https://cdn-msp2.jmapiproxy2.cc/media/albums/${props.comicId}_3x4.jpg`
})

watch(
  () => props.comicImage,
  () => {
    imageFailed.value = false
  },
)

const rankClass = computed(() => {
  if (props.rank === 1) return 'bg-[#f97316] text-white shadow-[0_4px_12px_rgba(249,115,22,0.45)]'
  if (props.rank === 2) return 'bg-[#fb923c] text-white shadow-[0_4px_12px_rgba(251,146,60,0.35)]'
  if (props.rank === 3) return 'bg-[#fdba74] text-[#7c2d12] shadow-[0_4px_12px_rgba(253,186,116,0.4)]'
  return 'bg-white/90 text-[#475569] shadow-sm'
})

/** 打开漫画详情；同时把漫画写入全局缓存。 */
async function pickComic() {
  if (picking.value) return
  picking.value = true
  try {
    const result = await commands.getComic(props.comicId)
    if (result.status === 'error') {
      message.error(result.error.message)
      return
    }
    openChapter(result.data, store.currentTabName === 'chapter' ? 'search' : store.currentTabName)
  } finally {
    picking.value = false
  }
}

/** 直接为整本漫画创建下载任务。 */
async function downloadComic() {
  if (downloading.value) return
  downloading.value = true
  try {
    const result = await commands.downloadComic(props.comicId)
    if (result.status === 'error') {
      message.error(result.error.message)
      return
    }
    message.success('已创建下载任务')
  } finally {
    downloading.value = false
  }
}
</script>

<template>
  <article
    class="group relative flex flex-col overflow-hidden rounded-2xl border border-[#e9edf2] bg-white shadow-[0_1px_2px_rgba(15,23,42,0.03)] transition duration-200 hover:-translate-y-0.5 hover:border-[#fed7aa] hover:shadow-[0_14px_30px_-18px_rgba(249,115,22,0.35)]">
    <button
      type="button"
      class="relative block aspect-[3/4] w-full overflow-hidden border-0 bg-[#f1f5f9] p-0 text-left"
      @click="pickComic">
      <img
        v-if="!imageFailed"
        :src="coverUrl"
        :alt="comicTitle"
        class="h-full w-full object-cover transition duration-300 group-hover:scale-[1.03]"
        loading="lazy"
        decoding="async"
        referrerpolicy="no-referrer"
        @error="imageFailed = true" />
      <div
        v-else
        class="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-gradient-to-br from-[#fff7ed] via-[#f8fafc] to-[#eef2f7] text-[#cbd5e1]">
        <n-icon :size="30"><PhImage /></n-icon>
        <span class="text-[10px] font-500 text-[#94a3b8]">封面暂不可用</span>
      </div>
      <div class="pointer-events-none absolute inset-x-0 bottom-0 h-16 bg-gradient-to-t from-black/55 to-transparent" />
      <span
        v-if="comicDownloaded"
        class="absolute left-2 top-2 rounded-full bg-emerald-500/95 px-2 py-0.5 text-[10px] font-700 text-white shadow">
        已下载
      </span>
      <span
        v-if="rank !== undefined"
        class="absolute right-2 top-2 inline-flex h-6 min-w-6 items-center justify-center rounded-full px-1.5 text-[11px] font-800 backdrop-blur-sm"
        :class="rankClass">
        {{ rank }}
      </span>
      <span
        class="absolute bottom-2 left-2 rounded-md bg-black/35 px-1.5 py-0.5 text-[10px] font-500 text-white/90 backdrop-blur-sm">
        {{ comicCategory.title }}
      </span>
      <span v-if="picking" class="absolute inset-0 flex items-center justify-center bg-white/70 backdrop-blur-[2px]">
        <n-spin :size="22" />
      </span>
    </button>

    <div class="flex min-h-[88px] flex-1 flex-col gap-1.5 p-3">
      <button
        type="button"
        class="line-clamp-2 min-h-[2.5rem] border-0 bg-transparent p-0 text-left text-[13px] font-600 leading-5 text-[#1e293b] transition hover:text-[#ea580c]"
        :title="comicTitle"
        @click="pickComic">
        {{ comicTitle }}
      </button>
      <div class="line-clamp-1 text-[11px] text-[#8a94a6]" :title="comicAuthor">作者：{{ comicAuthor || '未知' }}</div>
      <div class="mt-auto flex items-center gap-2 pt-1">
        <span class="line-clamp-1 min-w-0 flex-1 text-[11px] text-[#9aa4b2]">
          {{ comicCategorySub.title }}
        </span>
        <n-button
          quaternary
          circle
          size="small"
          :loading="downloading"
          title="一键下载所有章节"
          aria-label="一键下载所有章节"
          @click="downloadComic">
          <template #icon>
            <n-icon :size="18"><PhDownloadSimple /></n-icon>
          </template>
        </n-button>
      </div>
    </div>
  </article>
</template>
