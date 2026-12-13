<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { Comic, commands } from '../../../bindings.ts'
import { useStore } from '../../../store.ts'
import { PhFilePdf, PhFileZip } from '@phosphor-icons/vue'
import { NButton, NCheckbox, NIcon, useMessage } from 'naive-ui'

const store = useStore()
const message = useMessage()

const props = defineProps<{
  comic: Comic
  checkboxChecked: (comic: Comic) => boolean
  handleCheckboxClick: (comic: Comic) => void
  handleContextMenu: (comic: Comic) => void
}>()

const exporting = ref(false)

const authorText = computed(() => props.comic.author.join(' / ') || '未知')
const downloadedCount = computed(
  () => props.comic.chapterInfos.filter((chapter) => chapter.isDownloaded === true).length,
)
const tags = computed(() => props.comic.tags.slice(0, 2))

function pickComic() {
  store.chapterReturnTab = 'downloaded'
  store.pickedComic = props.comic
  store.currentTabName = 'chapter'
}

async function exportComic(kind: 'cbz' | 'pdf') {
  if (exporting.value) return
  exporting.value = true
  store.progressesPaneTabName = 'export'
  store.currentTabName = 'progress'
  await nextTick()
  try {
    const result = kind === 'cbz' ? await commands.exportCbz(props.comic) : await commands.exportPdf(props.comic)
    if (result.status === 'error') {
      message.error(result.error.message || `创建 ${kind.toUpperCase()} 导出任务失败`)
      return
    }
    message.success(`已创建 ${kind.toUpperCase()} 导出任务`)
  } finally {
    exporting.value = false
  }
}
</script>

<template>
  <article
    class="group relative flex flex-col overflow-hidden rounded-2xl border border-[#e9edf2] bg-white shadow-[0_1px_2px_rgba(15,23,42,0.03)] transition duration-200 hover:-translate-y-0.5 hover:border-[#fed7aa] hover:shadow-[0_14px_30px_-18px_rgba(249,115,22,0.35)]"
    @contextmenu="handleContextMenu(comic)">
    <n-checkbox
      size="large"
      class="absolute left-2 top-2 z-10 rounded-lg bg-white/85 p-1 shadow-sm backdrop-blur"
      :checked="checkboxChecked(comic)"
      @click.stop="handleCheckboxClick(comic)" />

    <button type="button" class="relative block w-full overflow-hidden border-0 bg-[#f1f5f9] p-0" @click="pickComic">
      <img
        class="aspect-[3/4] w-full object-cover transition duration-300 group-hover:scale-[1.03]"
        :src="`https://cdn-msp2.jmapiproxy2.cc/media/albums/${comic.id}_3x4.jpg`"
        :alt="comic.name"
        :draggable="false"
        loading="lazy"
        decoding="async"
        referrerpolicy="no-referrer" />
      <div class="pointer-events-none absolute inset-x-0 bottom-0 h-16 bg-gradient-to-t from-black/55 to-transparent" />
      <span
        class="absolute bottom-2 left-2 rounded-md bg-black/35 px-1.5 py-0.5 text-[10px] font-500 text-white/90 backdrop-blur-sm">
        {{ comic.chapterInfos.length }} 章
      </span>
      <span
        class="absolute bottom-2 right-2 rounded-md bg-emerald-500/95 px-1.5 py-0.5 text-[10px] font-700 text-white">
        已下载
      </span>
    </button>

    <div class="flex min-h-[94px] flex-1 flex-col gap-1.5 p-3">
      <button
        type="button"
        class="line-clamp-2 min-h-[2.5rem] border-0 bg-transparent p-0 text-left text-[13px] font-600 leading-5 text-[#1e293b] transition hover:text-[#ea580c]"
        :title="comic.name"
        @click="pickComic">
        {{ comic.name }}
      </button>
      <div class="line-clamp-1 text-[11px] text-[#8a94a6]">作者：{{ authorText }}</div>

      <div class="mt-auto flex items-center gap-2 pt-1">
        <div class="min-w-0 flex-1">
          <div class="text-[10px] text-[#9aa4b2]">
            已下载 {{ downloadedCount }} / {{ comic.chapterInfos.length }} 章
          </div>
          <div v-if="tags.length > 0" class="mt-0.5 line-clamp-1 text-[10px] text-[#b0b8c4]">
            {{ tags.join(' · ') }}
          </div>
        </div>
        <n-button quaternary circle size="small" :disabled="exporting" title="导出 CBZ" @click="exportComic('cbz')">
          <template #icon>
            <n-icon :size="18"><PhFileZip /></n-icon>
          </template>
        </n-button>
        <n-button quaternary circle size="small" :disabled="exporting" title="导出 PDF" @click="exportComic('pdf')">
          <template #icon>
            <n-icon :size="18"><PhFilePdf /></n-icon>
          </template>
        </n-button>
      </div>
    </div>
  </article>
</template>
