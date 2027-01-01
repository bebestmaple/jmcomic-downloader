// @vitest-environment happy-dom
import { mount } from '@vue/test-utils'
import { afterEach, describe, expect, it } from 'vitest'
import MobileMoreSheet from './MobileMoreSheet.vue'

/** 按按钮文字精确匹配。 */
function buttonByText(wrapper: ReturnType<typeof mount>, text: string) {
  const button = wrapper.findAll('button').find((item) => item.text().trim() === text)
  expect(button, `找不到按钮 ${text}`).toBeDefined()
  return button!
}

/** 挂载展开状态的手机“更多”面板。 */
function mountSheet(props: Record<string, unknown> = {}) {
  return mount(MobileMoreSheet, {
    props: {
      showing: true,
      currentTab: 'recommend',
      activeTaskCount: 0,
      ...props,
    },
    attachTo: document.body,
    global: { stubs: { teleport: true } },
  })
}

describe('MobileMoreSheet 组件交互', () => {
  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('点击通用操作、退出登录和二级页面入口会派发对应事件并收起面板', async () => {
    const wrapper = mountSheet({ activeTaskCount: 120 })
    expect(wrapper.text()).toContain('99+')

    await buttonByText(wrapper, '设置').trigger('click')
    await buttonByText(wrapper, '运行日志').trigger('click')
    await buttonByText(wrapper, '关于').trigger('click')
    await buttonByText(wrapper, '退出登录').trigger('click')
    expect(wrapper.emitted('settings')).toHaveLength(1)
    expect(wrapper.emitted('logs')).toHaveLength(1)
    expect(wrapper.emitted('about')).toHaveLength(1)
    expect(wrapper.emitted('logout')).toHaveLength(1)

    await buttonByText(wrapper, '收藏夹').trigger('click')
    const selects = wrapper.emitted('select') ?? []
    expect(selects[selects.length - 1]).toEqual(['favorite'])
    const showingEvents = wrapper.emitted('update:showing') ?? []
    expect(showingEvents[showingEvents.length - 1]).toEqual([false])
    wrapper.unmount()
  })

  it('展示当前漫画并支持点击回到章节详情', async () => {
    const wrapper = mountSheet({ pickedComicName: '当前漫画', pickedComicId: 9 })
    expect(wrapper.find('img[src*="9_3x4.jpg"]').exists()).toBe(true)
    await wrapper.find('button:has(span.line-clamp-2)').trigger('click')
    const selects = wrapper.emitted('select') ?? []
    expect(selects[selects.length - 1]).toEqual(['chapter'])
    const showingEvents = wrapper.emitted('update:showing') ?? []
    expect(showingEvents[showingEvents.length - 1]).toEqual([false])
    wrapper.unmount()
  })

  it('没有当前漫画时不渲染入口，关闭按钮会收起面板', async () => {
    const wrapper = mountSheet({ currentTab: 'progress' })
    expect(wrapper.text()).not.toContain('99+')
    expect(wrapper.find('button:has(span.line-clamp-2)').exists()).toBe(false)
    await buttonByText(wrapper, '关闭').trigger('click')
    const showingEvents = wrapper.emitted('update:showing') ?? []
    expect(showingEvents[showingEvents.length - 1]).toEqual([false])
    wrapper.unmount()
  })
})
