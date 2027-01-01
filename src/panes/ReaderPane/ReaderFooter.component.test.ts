// @vitest-environment happy-dom
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import ReaderFooter from './ReaderFooter.vue'

const baseProps = {
  chromeVisible: true,
  page: 3,
  pageCount: 10,
  hasPreviousChapter: true,
  hasNextChapter: true,
  chapterTitle: '第 1 话',
  pageSource: 'online' as const,
  tapZones: true,
}

describe('ReaderFooter 阅读器底部控制栏', () => {
  it('展示进度和来源标识，并派发翻页与切章事件', async () => {
    const wrapper = mount(ReaderFooter, { props: baseProps })
    expect(wrapper.text()).toContain('3 / 10')
    expect(wrapper.text()).toContain('在线')
    expect(wrapper.text()).toContain('轻点中间唤出菜单')

    await wrapper.find('button[aria-label="上一话"]').trigger('click')
    await wrapper.find('button[aria-label="上一页"]').trigger('click')
    await wrapper.find('button[aria-label="下一页"]').trigger('click')
    await wrapper.find('button[aria-label="下一话"]').trigger('click')

    expect(wrapper.emitted('previousChapter')).toHaveLength(1)
    expect(wrapper.emitted('previousPage')).toHaveLength(1)
    expect(wrapper.emitted('nextPage')).toHaveLength(1)
    expect(wrapper.emitted('nextChapter')).toHaveLength(1)
  })

  it('边界状态禁用对应按钮并隐藏非当前触发方式', () => {
    const wrapper = mount(ReaderFooter, {
      props: {
        ...baseProps,
        chromeVisible: false,
        page: 1,
        pageCount: 1,
        hasPreviousChapter: false,
        hasNextChapter: false,
        pageSource: 'archive',
        tapZones: false,
      },
    })
    expect(wrapper.classes()).toContain('translate-y-full')
    expect(wrapper.find('button[aria-label="上一话"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('button[aria-label="下一话"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('button[aria-label="上一页"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('button[aria-label="下一页"]').attributes('disabled')).toBeDefined()
    expect(wrapper.text()).toContain('归档')
    expect(wrapper.text()).not.toContain('轻点中间唤出菜单')
    expect(wrapper.text()).toContain('1 / 1')
  })
})
