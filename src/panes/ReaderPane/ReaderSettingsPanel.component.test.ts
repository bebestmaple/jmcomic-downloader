// @vitest-environment happy-dom
import { defineComponent, reactive, ref } from 'vue'
import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { NButton } from 'naive-ui/es/button/index'
import { NSelect } from 'naive-ui/es/select/index'
import { NSwitch } from 'naive-ui/es/switch/index'
import { NSlider } from 'naive-ui/es/slider/index'
import ReaderSettingsPanel from './ReaderSettingsPanel.vue'
import { DEFAULT_SETTINGS } from './readerSettings.ts'

function mountPanel(overrides: { mode?: 'paged' | 'webtoon'; zoom?: number } = {}) {
  const settings = reactive({ ...DEFAULT_SETTINGS, mode: overrides.mode ?? 'paged' })
  const zoom = ref(overrides.zoom ?? 1)
  const Host = defineComponent({
    components: { ReaderSettingsPanel },
    setup: () => ({ settings, zoom }),
    template: '<ReaderSettingsPanel v-model:zoom="zoom" :open="true" :settings="settings" />',
  })
  const wrapper = mount(Host, { attachTo: document.body })
  return { wrapper, settings, zoom }
}

describe('ReaderSettingsPanel 阅读设置面板', () => {
  it('关闭按钮、遮罩和隐藏状态正确工作', async () => {
    const { wrapper } = mountPanel()
    expect(wrapper.text()).toContain('阅读设置')
    const panel = wrapper.findComponent(ReaderSettingsPanel)

    await wrapper.find('button[aria-label="关闭设置"]').trigger('click')
    await wrapper.find('div.absolute.inset-0').trigger('click')
    expect(panel.emitted('close')).toHaveLength(2)

    // 面板内部点击不应冒泡触发遮罩关闭。
    await wrapper.find('section').trigger('click')
    expect(panel.emitted('close')).toHaveLength(2)

    const closed = mount(ReaderSettingsPanel, {
      props: { open: false, settings: { ...DEFAULT_SETTINGS }, zoom: 1 },
    })
    expect(closed.text()).not.toContain('阅读设置')
  })

  it('切换背景样式并派发标记已读、未读事件', async () => {
    const { wrapper, settings } = mountPanel()
    const panel = wrapper.findComponent(ReaderSettingsPanel)
    const backgroundButtons = wrapper
      .findAll('button')
      .filter((button) => ['深黑', '深灰', '浅色'].includes(button.text().trim()))
    expect(backgroundButtons.length).toBe(3)

    await backgroundButtons[1]!.trigger('click')
    expect(settings.background).toBe('gray')

    const markRead = wrapper.findAllComponents(NButton).find((button) => button.text().trim() === '标记已读')
    const markUnread = wrapper.findAllComponents(NButton).find((button) => button.text().trim() === '标记未读')
    await markRead!.trigger('click')
    await markUnread!.trigger('click')
    expect(panel.emitted('markRead')).toHaveLength(1)
    expect(panel.emitted('markUnread')).toHaveLength(1)
  })

  it('缩放按钮按 0.1 步进并限制在 1 到 3 之间', async () => {
    const { wrapper, zoom } = mountPanel({ zoom: 1 })
    const buttons = wrapper.findAllComponents(NButton)
    const minus = buttons.find((button) => button.text().trim() === '−')
    const plus = buttons.find((button) => button.text().trim() === '＋')

    await minus!.trigger('click')
    expect(zoom.value).toBe(1)
    await plus!.trigger('click')
    await wrapper.vm.$nextTick()
    expect(zoom.value).toBe(1.1)

    // 直接把滑块推到边界之外时会收敛到合法范围。
    const slider = wrapper.findComponent(NSlider)
    await slider.vm.$emit('update:value', 9)
    await wrapper.vm.$nextTick()
    expect(zoom.value).toBe(3)
  })

  it('Webtoon 模式禁用缩放和双页，并提示翻页模式可用', () => {
    const { wrapper } = mountPanel({ mode: 'webtoon' })
    expect(wrapper.text()).toContain('页面缩放（翻页模式可用）')
    expect(wrapper.findComponent(NSlider).props('disabled')).toBe(true)
    expect(wrapper.findAllComponents(NSelect).some((select) => select.props('disabled') === true)).toBe(true)
    expect(wrapper.findAllComponents(NSwitch).some((item) => item.props('disabled') === true)).toBe(true)
    const zoomButtons = wrapper
      .findAllComponents(NButton)
      .filter((button) => ['−', '＋'].includes(button.text().trim()))
    expect(zoomButtons).toHaveLength(2)
    expect(zoomButtons.every((button) => button.props('disabled') === true)).toBe(true)
  })
})
