// @vitest-environment happy-dom
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import UncompletedProgresses from './UncompletedProgresses.vue'
import { useStore } from '../../../store.ts'
import type { ProgressData } from '../../../types.ts'

const mocks = vi.hoisted(() => ({
  resumeDownloadTask: vi.fn(),
  pauseDownloadTask: vi.fn(),
  deleteDownloadTask: vi.fn(),
}))

vi.mock('../../../bindings.ts', () => ({
  commands: {
    resumeDownloadTask: mocks.resumeDownloadTask,
    pauseDownloadTask: mocks.pauseDownloadTask,
    deleteDownloadTask: mocks.deleteDownloadTask,
  },
}))

/** 构造一条任务进度，便于验证单个与批量操作。 */
function task(chapterId: number, state: ProgressData['state']): ProgressData {
  return {
    state,
    comicId: 901,
    comicName: `漫画-${chapterId}`,
    chapterInfo: {
      chapterId,
      chapterTitle: `第${chapterId}话`,
      order: chapterId,
      isPdfExported: false,
      isCbzExported: false,
    },
    downloadedImgCount: 0,
    totalImgCount: 3,
    percentage: 0,
    indicator: state === 'Failed' ? '下载失败' : '排队中',
    errorReason: state === 'Failed' ? '下载不完整：总共有 3 张图片，但只下载了 2 张' : null,
  } as ProgressData
}

/** 挂载未完成任务组件并写入测试任务。 */
function mountTasks(tasks: ProgressData[]) {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  for (const item of tasks) {
    store.progresses.set(item.chapterInfo.chapterId, item)
  }
  const wrapper = mount(UncompletedProgresses, { plugins: [pinia] })
  return { wrapper, store }
}

describe('UncompletedProgresses', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mocks.resumeDownloadTask.mockResolvedValue({ status: 'ok', data: null })
    mocks.pauseDownloadTask.mockResolvedValue({ status: 'ok', data: null })
    mocks.deleteDownloadTask.mockResolvedValue({ status: 'ok', data: null })
  })

  it('失败任务展示显式重试按钮，点击后直接恢复任务', async () => {
    const { wrapper } = mountTasks([task(11, 'Failed')])
    expect(wrapper.text()).toContain('下载失败')
    expect(wrapper.text()).toContain('下载不完整：总共有 3 张图片，但只下载了 2 张')
    const retry = wrapper.find('button[title="重试失败任务"]')
    expect(retry.exists()).toBe(true)
    await retry.trigger('click')
    await flushPromises()
    expect(mocks.resumeDownloadTask).toHaveBeenCalledWith(11)
    wrapper.unmount()
  })

  it('移动端可开启多选并批量重试、暂停和删除选中任务', async () => {
    const { wrapper } = mountTasks([task(21, 'Failed'), task(22, 'Downloading'), task(23, 'Paused')])
    const multiSelect = wrapper.findAll('button').find((button) => button.text().includes('多选'))
    expect(multiSelect).toBeDefined()
    await multiSelect!.trigger('click')
    expect(wrapper.text()).toContain('已选 0 项')

    const cards = wrapper.findAll('[data-key]')
    await cards[0]!.trigger('click')
    await cards[1]!.trigger('click')
    await cards[2]!.trigger('click')
    expect(wrapper.text()).toContain('已选 3 项')

    const retry = wrapper.findAll('button').find((button) => button.text() === '重试失败')
    await retry!.trigger('click')
    await flushPromises()
    expect(mocks.resumeDownloadTask).toHaveBeenCalledWith(21)
    expect(mocks.resumeDownloadTask).not.toHaveBeenCalledWith(23)

    const pause = wrapper.findAll('button').find((button) => button.text() === '暂停')
    await pause!.trigger('click')
    await flushPromises()
    expect(mocks.pauseDownloadTask).toHaveBeenCalledWith(22)

    const remove = wrapper.findAll('button').find((button) => button.text() === '删除')
    await remove!.trigger('click')
    await flushPromises()
    expect(mocks.deleteDownloadTask).toHaveBeenCalledTimes(3)
    wrapper.unmount()
  })
})
