// @vitest-environment happy-dom
import { h } from 'vue'
import { flushPromises, mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { afterEach, describe, expect, it, vi } from 'vitest'
import LoginView from './LoginView.vue'
import { commands } from './bindings.ts'

vi.mock('./bindings.ts', () => ({
  commands: {
    authLogin: vi.fn(),
  },
}))

/** 把登录页放进 Naive UI 消息容器，验证真实表单交互。 */
function mountLogin() {
  return mount(
    {
      render() {
        return h(NMessageProvider, null, { default: () => h(LoginView) })
      },
    },
    { attachTo: document.body },
  )
}

/** 找到登录页里的登录按钮。 */
function submitButton(wrapper: ReturnType<typeof mountLogin>) {
  const button = wrapper.findAll('button').find((item) => item.text().includes('登录'))
  expect(button).toBeDefined()
  return button!
}

describe('LoginView 组件交互', () => {
  afterEach(() => {
    document.body.innerHTML = ''
    vi.clearAllMocks()
  })

  it('空账号与空密码不会发起请求并显示校验提示', async () => {
    const wrapper = mountLogin()
    await submitButton(wrapper).trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('请输入管理员账号和密码')
    expect(commands.authLogin).not.toHaveBeenCalled()

    await wrapper.find('input[autocomplete="username"]').setValue('admin')
    await submitButton(wrapper).trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('请输入管理员账号和密码')
    expect(commands.authLogin).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('登录成功后派发 loggedIn，输入框会去除账号首尾空白', async () => {
    const user = { id: 1, username: 'admin' }
    vi.mocked(commands.authLogin).mockResolvedValue(user as never)
    const wrapper = mountLogin()
    await wrapper.find('input[autocomplete="username"]').setValue('  admin  ')
    await wrapper.find('input[type="password"]').setValue('secret123')
    await wrapper.find('form').trigger('keydown.enter')
    await flushPromises()

    expect(commands.authLogin).toHaveBeenCalledWith('admin', 'secret123')
    const login = wrapper.findComponent(LoginView)
    expect(login.emitted('loggedIn')).toEqual([[user]])
    expect(submitButton(wrapper).attributes('disabled')).toBeUndefined()
    wrapper.unmount()
  })

  it('登录失败时展示错误信息并恢复按钮可点击', async () => {
    vi.mocked(commands.authLogin).mockRejectedValue(new Error('账号或密码错误'))
    const wrapper = mountLogin()
    await wrapper.find('input[autocomplete="username"]').setValue('admin')
    await wrapper.find('input[type="password"]').setValue('wrong-pass')
    await submitButton(wrapper).trigger('click')
    await flushPromises()

    expect(wrapper.text()).toContain('账号或密码错误')
    expect(wrapper.findComponent(LoginView).emitted('loggedIn')).toBeUndefined()
    expect(submitButton(wrapper).classes()).not.toContain('n-button--loading')
    wrapper.unmount()
  })

  it('非 Error 异常回退到通用失败文案', async () => {
    vi.mocked(commands.authLogin).mockRejectedValue('boom')
    const wrapper = mountLogin()
    await wrapper.find('input[autocomplete="username"]').setValue('admin')
    await wrapper.find('input[type="password"]').setValue('secret123')
    await submitButton(wrapper).trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('登录失败，请稍后重试')
    wrapper.unmount()
  })
})
