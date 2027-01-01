// @vitest-environment happy-dom
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import ExportProgresses from './ExportProgresses.vue'
import { useStore } from '../../../store.ts'
import type { ExportTaskRecord } from '../../../bindings.ts'

const mocks = vi.hoisted(() => ({
  listExports: vi.fn(),
  deleteExport: vi.fn(),
}))

vi.mock('../../../bindings.ts', () => ({
  commands: {
    listExports: mocks.listExports,
    deleteExport: mocks.deleteExport,
  },
}))

function makeRecord(overrides: Partial<ExportTaskRecord>): ExportTaskRecord {
  return {
    id: 'exp-1',
    comicId: 901,
    comicTitle: '历史导出漫画',
    format: 'cbz',
    state: 'Completed',
    outputPath: '/data/exports/历史导出漫画/第1话.cbz',
    createdAt: 1_700_000_000,
    updatedAt: 1_700_000_010,
    ...overrides,
  }
}

function mountPane() {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  const wrapper = mount(ExportProgresses, { plugins: [pinia], attachTo: document.body })
  return { wrapper, store }
}

describe('ExportProgresses', () => {
  beforeEach(() => {
    mocks.listExports.mockReset()
    mocks.deleteExport.mockReset()
    mocks.listExports.mockResolvedValue([])
    document.body.innerHTML = ''
  })

  it('使用全局 store 中的导出进度，离开页面再返回仍能展示任务与下载入口', async () => {
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useStore()
    store.exportProgresses.set('export-1', {
      uuid: 'export-1',
      exportType: 'cbz',
      state: 'End',
      comicTitle: '导出测试漫画',
      current: 3,
      total: 3,
      percentage: 100,
      indicator: 'CBZ创建完成',
      chapterExportDir: '/data/exports/导出测试漫画/第1话.cbz',
      comicId: 901,
    })

    const wrapper = mount(ExportProgresses, { plugins: [pinia] })
    expect(wrapper.text()).toContain('导出测试漫画')
    expect(wrapper.text()).toContain('CBZ创建完成')
    expect(wrapper.find('[title="下载导出文件"]').exists()).toBe(true)
    wrapper.unmount()

    const reopened = mount(ExportProgresses, { plugins: [pinia] })
    expect(reopened.text()).toContain('导出测试漫画')
    expect(reopened.find('[title="下载导出文件"]').exists()).toBe(true)
    reopened.unmount()
  })

  it('恢复服务端持久化历史并转换各状态文案与下载入口', async () => {
    mocks.listExports.mockResolvedValue([
      makeRecord({ id: 'done', comicId: 11, comicTitle: '完成漫画', format: 'cbz' }),
      makeRecord({
        id: 'failed',
        comicId: 12,
        comicTitle: '失败漫画',
        format: 'pdf',
        state: 'Failed',
        outputPath: null,
      }),
      makeRecord({
        id: 'interrupted',
        comicId: 13,
        comicTitle: '中断漫画',
        format: 'pdf',
        state: 'Interrupted',
        outputPath: null,
      }),
      makeRecord({
        id: 'running',
        comicId: 14,
        comicTitle: '运行漫画',
        format: 'cbz',
        state: 'Running',
        outputPath: null,
      }),
      makeRecord({
        id: 'pending',
        comicId: 15,
        comicTitle: '排队漫画',
        format: 'pdf',
        state: 'Pending',
        outputPath: null,
      }),
    ])
    const { wrapper } = mountPane()
    await vi.waitFor(() => {
      expect(wrapper.text()).toContain('完成漫画')
    })
    expect(wrapper.text()).toContain('CBZ 导出完成')
    expect(wrapper.text()).toContain('PDF 导出失败')
    expect(wrapper.text()).toContain('任务已中断')
    expect(wrapper.findAll('[title="下载导出文件"]')).toHaveLength(1)
    expect(wrapper.findAll('.mb-2.flex.flex-col')).toHaveLength(5)
    wrapper.unmount()
  })

  it('实时任务与历史记录按漫画和格式去重，SSE 重连清理卡住的实时进度', async () => {
    mocks.listExports.mockResolvedValue([
      makeRecord({
        id: 'running',
        comicId: 21,
        comicTitle: '去重漫画',
        format: 'cbz',
        state: 'Running',
        outputPath: null,
      }),
    ])
    const pinia = createPinia()
    setActivePinia(pinia)
    const store = useStore()
    store.exportProgresses.set('live-processing', {
      uuid: 'live-processing',
      exportType: 'cbz',
      state: 'Processing',
      comicTitle: '实时占位',
      current: 1,
      total: 3,
      percentage: 33,
      indicator: '实时导出中',
      comicId: 21,
    })
    const wrapper = mount(ExportProgresses, { plugins: [pinia] })
    await vi.waitFor(() => expect(wrapper.text()).toContain('实时占位'))
    expect(wrapper.text()).toContain('实时导出中')
    // 后端 Running 占位与实时进度合并，只展示带真实百分比的实时卡片。
    expect(wrapper.text()).not.toContain('去重漫画')
    expect(wrapper.text()).not.toContain('导出进行中…')
    wrapper.unmount()

    // 重连带回终态历史后，清理对应的卡住实时项。
    const second = mountPane()
    second.store.exportProgresses.set('stale-processing', {
      uuid: 'stale-processing',
      exportType: 'pdf',
      state: 'Processing',
      comicTitle: '断线卡住',
      current: 1,
      total: 2,
      percentage: 50,
      indicator: '卡住的实时导出',
      comicId: 22,
    })
    mocks.listExports.mockResolvedValue([
      makeRecord({ id: 'finished-22', comicId: 22, comicTitle: '断线恢复漫画', format: 'pdf', state: 'Completed' }),
    ])
    window.dispatchEvent(new CustomEvent('jm:resync'))
    await vi.waitFor(() => {
      expect(second.wrapper.text()).toContain('断线恢复漫画')
      expect(second.store.exportProgresses.has('stale-processing')).toBe(false)
    })
    expect(second.wrapper.text()).not.toContain('卡住的实时导出')
    second.wrapper.unmount()
  })

  it('导出事件延迟刷新历史，右键菜单可删除持久化记录并刷新空态', async () => {
    const { wrapper, store } = mountPane()
    await vi.waitFor(() => {
      expect(mocks.listExports).toHaveBeenCalledTimes(1)
      expect(wrapper.text()).toContain('还没有导出记录')
    })

    mocks.listExports.mockResolvedValue([makeRecord({ id: 'record-1', comicId: 31, comicTitle: '可删除历史漫画' })])
    window.dispatchEvent(new CustomEvent('jm:exports-changed'))
    await vi.waitFor(
      () => {
        expect(wrapper.text()).toContain('可删除历史漫画')
      },
      { timeout: 2000 },
    )
    expect(mocks.listExports).toHaveBeenCalledTimes(2)

    const card = wrapper.find('[data-key="record:record-1"]')
    expect(card.exists()).toBe(true)
    await card.trigger('contextmenu')
    await flushPromises()
    const deleteOption = Array.from(document.querySelectorAll('.n-dropdown-option-body')).find(
      (element) => element.textContent?.trim() === '删除',
    )
    expect(deleteOption).toBeDefined()
    mocks.deleteExport.mockResolvedValue(undefined)
    mocks.listExports.mockResolvedValue([])
    deleteOption!.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.waitFor(() => {
      expect(mocks.deleteExport).toHaveBeenCalledWith('record-1')
      expect(wrapper.text()).toContain('还没有导出记录')
    })
    expect(store.exportProgresses.size).toBe(0)
    wrapper.unmount()
  })
})
