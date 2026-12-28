// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { describe, expect, it } from 'vitest'
import ChapterPane from './ChapterPane.vue'
import { useStore } from '../../store.ts'
import type { Comic } from '../../bindings.ts'

/** 构造指定本地状态的测试漫画。 */
function makeComic(localChapterId?: number): Comic {
  return {
    id: 501,
    name: '开始阅读测试漫画',
    author: ['作者'],
    tags: [],
    chapterInfos: [
      {
        chapterId: 301,
        chapterTitle: '第1话',
        order: 1,
        isPdfExported: false,
        isCbzExported: false,
      },
      {
        chapterId: 302,
        chapterTitle: '第2话',
        order: 2,
        isPdfExported: false,
        isCbzExported: false,
        chapterDownloadDir: localChapterId === 302 ? '/data/downloads/c2' : null,
      },
    ],
  } as unknown as Comic
}

/** 挂载章节面板并注入一本测试漫画。 */
function mountPane(comic: Comic) {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  store.pickedComic = comic
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, { default: () => h(ChapterPane) })
      },
    },
    {
      plugins: [pinia],
      global: {
        stubs: {
          ChapterDownloadPanel: { template: '<div class="chapter-download-stub" />' },
          ChapterExportPanel: { template: '<div class="chapter-export-stub" />' },
        },
      },
      attachTo: document.body,
    },
  )
  return { wrapper, store }
}

describe('ChapterPane 开始阅读入口', () => {
  it('本地没有可读章节时直接从第一话在线阅读', async () => {
    const { wrapper, store } = mountPane(makeComic())
    expect(wrapper.text()).toContain('共 2 章 · 本地 0 章')
    const startButton = wrapper.findAll('button').find((button) => button.text().includes('开始阅读'))
    expect(startButton?.exists()).toBe(true)

    await startButton?.trigger('click')

    expect(store.readerSession?.chapterId).toBe(301)
    expect(store.readerSession?.comic.id).toBe(501)
    wrapper.unmount()
  })

  it('存在本地章节时优先打开本地已下载章节', async () => {
    const { wrapper, store } = mountPane(makeComic(302))
    const startButton = wrapper.findAll('button').find((button) => button.text().includes('开始阅读'))

    await startButton?.trigger('click')

    expect(store.readerSession?.chapterId).toBe(302)
    wrapper.unmount()
  })
})
