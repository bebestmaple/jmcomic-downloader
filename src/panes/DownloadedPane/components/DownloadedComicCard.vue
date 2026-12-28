<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { Comic, ComicUpdateStatus, ContinueReadingItem, commands } from '../../../bindings.ts'
import { isChapterLocallyReadable } from '../../../utils/chapter.ts'
import { useStore } from '../../../store.ts'
import { PhFilePdf, PhFileZip, PhTrash } from '@phosphor-icons/vue'
import { NButton } from 'naive-ui/es/button/index'
import { NCheckbox } from 'naive-ui/es/checkbox/index'
import { NIcon } from 'naive-ui/es/icon/index'
import { NPopconfirm } from 'naive-ui/es/popconfirm/index'
import { useMessage } from 'naive-ui/es/message/index'
import {
  failedBadgeTitle,
  isCheckFailed,
  isStatusStale,
  localDownloadedChapters,
  updateBadgeText,
  updateBadgeTitle,
} from '../updateStatus.ts'

const store = useStore()
const message = useMessage()

const props = defineProps<{
  comic: Comic
  continueItem?: ContinueReadingItem
  /** 最近一次更新检查的结果，用于在封面右上角标注新增章节数。 */
  updateStatus?: ComicUpdateStatus
  checkboxChecked: (comic: Comic) => boolean
  handleCheckboxClick: (comic: Comic) => void
  handleContextMenu: (comic: Comic) => void
  handleDeleteComic: (comic: Comic) => void
  deleting?: boolean
}>()

const exporting = ref(false)
const coverFailed = ref(false)

const authorText = computed(() => props.comic.author.join(' / ') || '未知')
const downloadedCount = computed(() => localDownloadedChapters(props.comic))
const tags = computed(() => props.comic.tags.slice(0, 3))
const readableTitle = computed(
  () =>
    `可阅读 ${downloadedCount.value} / ${props.comic.chapterInfos.length} 章` +
    (tags.value.length > 0 ? ` · ${tags.value.join(' · ')}` : ''),
)
const coverSrc = computed(() =>
  coverFailed.value
    ? `https://cdn-msp2.jmapiproxy2.cc/media/albums/${props.comic.id}_3x4.jpg`
    : `/api/v1/library/comics/${props.comic.id}/cover?w=320`,
)
const readingContinue = computed(() => {
  if (props.continueItem === undefined) {
    return undefined
  }
  const chapter = props.comic.chapterInfos.find(
    (candidate) =>
      candidate.chapterId === props.continueItem?.chapterId &&
      (isChapterLocallyReadable(candidate)),
  )
  return chapter === undefined ? undefined : props.continueItem
})
const readingChapter = computed(() => {
  if (readingContinue.value !== undefined) {
    return readingContinue.value
  }
  const first = props.comic.chapterInfos
    .filter((chapter) => isChapterLocallyReadable(chapter))
    .slice()
    .sort((left, right) => left.order - right.order)[0]
  return first === undefined
    ? undefined
    : {
        chapterId: first.chapterId,
        page: 1,
      }
})
const readingLabel = computed(() => (readingContinue.value !== undefined ? '继续阅读' : '阅读'))

/** 打开漫画详情。 */
function pickComic() {
  store.chapterReturnTab = 'downloaded'
  store.pickedComic = props.comic
  store.currentTabName = 'chapter'
}

/** 打开当前漫画的阅读器。 */
function startReading() {
  if (readingChapter.value === undefined) {
    message.warning('这本漫画还没有可阅读的章节')
    return
  }
  if (!store.openReader(props.comic, readingChapter.value.chapterId, readingChapter.value.page)) {
    message.warning('这一话尚未下载或导出')
  }
}

/** 把整本漫画导出为 CBZ 或 PDF。 */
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
      size="small"
      class="absolute left-1.5 top-1.5 z-10 rounded-md bg-white/85 p-1 shadow-sm backdrop-blur"
      :checked="checkboxChecked(comic)"
      @click.stop="handleCheckboxClick(comic)" />

    <button type="button" class="relative block w-full overflow-hidden border-0 bg-[#f1f5f9] p-0" @click="pickComic">
      <img
        class="aspect-[3/4] w-full object-cover transition duration-300 group-hover:scale-[1.03]"
        :src="coverSrc"
        :alt="comic.name"
        :draggable="false"
        loading="lazy"
        decoding="async"
        referrerpolicy="no-referrer"
        @error="coverFailed = true" />
      <div class="pointer-events-none absolute inset-x-0 bottom-0 h-14 bg-gradient-to-t from-black/55 to-transparent" />
      <span
        class="absolute bottom-1.5 left-1.5 rounded-md bg-black/35 px-1.5 py-0.5 text-[10px] font-500 text-white/90 backdrop-blur-sm">
        {{ comic.chapterInfos.length }} 章
      </span>
      <!-- 右上角最多三枚角标，纵向排列避免互相遮挡；检查失败要显眼，不能让人误以为“已是最新”。 -->
      <div class="absolute right-1.5 top-1.5 flex flex-col items-end gap-1">
        <span
          v-if="isCheckFailed(updateStatus)"
          class="rounded-md bg-[#dc2626] px-1.5 py-0.5 text-[10px] font-700 text-white shadow-sm"
          :title="failedBadgeTitle(updateStatus)">
          检查失败
        </span>
        <span
          v-else-if="isStatusStale(updateStatus, downloadedCount)"
          class="rounded-md bg-[#94a3b8] px-1.5 py-0.5 text-[10px] font-700 text-white shadow-sm"
          title="检查之后本地章节有变化，重新检查才能拿到准确结果">
          待复核
        </span>
        <span
          v-if="updateBadgeText(updateStatus) !== undefined"
          class="rounded-md bg-[#f97316] px-1.5 py-0.5 text-[10px] font-700 text-white shadow-sm"
          :title="updateBadgeTitle(updateStatus)">
          {{ updateBadgeText(updateStatus) }}
        </span>
        <span class="rounded-md bg-emerald-500/95 px-1.5 py-0.5 text-[10px] font-700 text-white">已下载</span>
      </div>
    </button>

    <div class="flex min-h-[76px] flex-1 flex-col gap-1 p-2.5">
      <button
        type="button"
        class="line-clamp-2 min-h-[2.25rem] border-0 bg-transparent p-0 text-left text-[12px] font-600 leading-[18px] text-[#1e293b] transition hover:text-[#ea580c]"
        :title="comic.name"
        @click="pickComic">
        {{ comic.name }}
      </button>
      <div class="line-clamp-1 text-[11px] text-[#8a94a6]">作者：{{ authorText }}</div>

      <div class="mt-auto pt-1">
        <!-- 手机卡片宽度有限，把章节数量单独放一行，避免和阅读/导出按钮挤在一起。 -->
        <div class="mb-1 truncate text-[10px] text-[#9aa4b2] sm:hidden" :title="readableTitle">
          可阅读 {{ downloadedCount }} / {{ comic.chapterInfos.length }}
        </div>
        <div class="flex items-center gap-1">
          <span class="hidden min-w-0 flex-1 truncate text-[10px] text-[#9aa4b2] sm:block" :title="readableTitle">
            可阅读 {{ downloadedCount }} / {{ comic.chapterInfos.length }}
          </span>
          <n-button
            size="tiny"
            type="primary"
            secondary
            class="shrink-0"
            :disabled="readingChapter === undefined"
            @click.stop="startReading">
            {{ readingLabel }}
          </n-button>
          <n-button quaternary circle size="tiny" :disabled="exporting" title="导出 CBZ" @click="exportComic('cbz')">
            <template #icon>
              <n-icon :size="15"><PhFileZip /></n-icon>
            </template>
          </n-button>
          <n-button quaternary circle size="tiny" :disabled="exporting" title="导出 PDF" @click="exportComic('pdf')">
            <template #icon>
              <n-icon :size="15"><PhFilePdf /></n-icon>
            </template>
          </n-button>
          <n-popconfirm
            positive-text="删除"
            negative-text="取消"
            @positive-click="handleDeleteComic(comic)">
            <template #trigger>
              <n-button
                quaternary
                circle
                size="tiny"
                :loading="deleting"
                :disabled="deleting"
                title="删除本地漫画"
                aria-label="删除本地漫画"
                @click.stop>
                <template #icon>
                  <n-icon :size="15"><PhTrash /></n-icon>
                </template>
              </n-button>
            </template>
            <div class="max-w-[230px] text-xs leading-5">
              删除《{{ comic.name }}》的全部本地章节？阅读进度会同步清除，已导出的 PDF/CBZ 不受影响。
            </div>
          </n-popconfirm>
        </div>
      </div>
    </div>
  </article>
</template>
