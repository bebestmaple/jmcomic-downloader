// @vitest-environment happy-dom
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import ReaderHeader from './ReaderHeader.vue'

const baseProps = {
  comicName: '测试漫画',
  chapterTitle: '第 1 话',
  page: 2,
  pageCount: 10,
  isDark: true,
  settingsShowing: false,
  isFullscreen: false,
  chromeVisible: true,
}

describe('ReaderHeader 阅读器顶部栏', () => {
  it('展示章节、页码并派发关闭、日夜切换、设置与全屏事件', async () => {
    const wrapper = mount(ReaderHeader, { props: baseProps })
    expect(wrapper.text()).toContain('第 1 话')
    expect(wrapper.text()).toContain('测试漫画')
    expect(wrapper.text()).toContain('2 / 10')

    await wrapper.find('button[aria-label="退出阅读"]').trigger('click')
    await wrapper.find('button[aria-label="关闭"]').trigger('click')
    await wrapper.find('button[aria-label="切换到白天模式"]').trigger('click')
    await wrapper.find('button[aria-label="阅读设置"]').trigger('click')
    await wrapper.find('button[aria-label="全屏"]').trigger('click')

    expect(wrapper.emitted('close')).toHaveLength(2)
    expect(wrapper.emitted('toggleDayNight')).toHaveLength(1)
    expect(wrapper.emitted('toggleSettings')).toHaveLength(1)
    expect(wrapper.emitted('toggleFullscreen')).toHaveLength(1)
  })

  it('隐藏工具栏时移出视口，浅色主题和无标题时展示兜底文案', () => {
    const wrapper = mount(ReaderHeader, {
      props: {
        ...baseProps,
        chapterTitle: undefined,
        pageCount: 0,
        isDark: false,
        settingsShowing: true,
        isFullscreen: true,
        chromeVisible: false,
      },
    })
    expect(wrapper.classes()).toContain('-translate-y-full')
    expect(wrapper.text()).toContain('阅读')
    expect(wrapper.text()).toContain('2 / -')
    expect(wrapper.find('button[aria-label="切换到夜晚模式"]').exists()).toBe(true)
    expect(wrapper.find('button[aria-label="阅读设置"]').classes()).toContain('reader-active')
    expect(wrapper.find('button[aria-label="全屏"]').classes()).toContain('reader-active')
  })
})
