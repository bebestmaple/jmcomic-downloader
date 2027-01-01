// @vitest-environment happy-dom
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import AppNav from './AppNav.vue'
import { NAV_ITEMS } from './navItems.ts'

describe('AppNav 组件交互', () => {
  it('渲染全部导航项并标出当前页，点击后派发 select', async () => {
    const wrapper = mount(AppNav, {
      props: { currentTab: 'search', activeTaskCount: 0 },
    })
    const buttons = wrapper.findAll('nav button')
    expect(buttons).toHaveLength(NAV_ITEMS.length)
    expect(wrapper.find('nav button[aria-current="page"]').text()).toContain('搜索')

    await buttons[0].trigger('click')
    await buttons[3].trigger('click')
    expect(wrapper.emitted('select')).toEqual([[NAV_ITEMS[0].name], [NAV_ITEMS[3].name]])
  })

  it('任务数超过 99 显示 99+，点击当前漫画回到章节详情', async () => {
    const wrapper = mount(AppNav, {
      props: {
        currentTab: 'recommend',
        activeTaskCount: 120,
        pickedComicName: '测试漫画',
        pickedComicId: 42,
      },
    })
    expect(wrapper.text()).toContain('99+')
    expect(wrapper.find('img[src*="42_3x4.jpg"]').exists()).toBe(true)

    const picked = wrapper.find('button:has(span.line-clamp-2)')
    await picked.trigger('click')
    const selects = wrapper.emitted('select') ?? []
    expect(selects[selects.length - 1]).toEqual(['chapter'])
  })

  it('任务数为 1 时显示真实数字且不渲染当前漫画入口', () => {
    const wrapper = mount(AppNav, {
      props: { currentTab: 'progress', activeTaskCount: 1 },
    })
    expect(wrapper.text()).toContain('1')
    expect(wrapper.find('button:has(span.line-clamp-2)').exists()).toBe(false)
  })
})
