// @vitest-environment happy-dom
import { createPinia, setActivePinia } from 'pinia'
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import ExportProgresses from './ExportProgresses.vue'
import { useStore } from '../../../store.ts'

describe('ExportProgresses', () => {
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
})
