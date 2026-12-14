import { commands } from './bindings.ts'
import { useStore } from './store.ts'

/**
 * 退出当前浏览器会话：服务端删除会话记录并清 Cookie，前端回到登录页。
 * 即使请求失败也要清理本地状态，否则页面会停在已登录但接口全 401 的状态。
 */
/** 退出当前 Web 会话；即使请求失败也会清理本地状态。 */
export async function logout(): Promise<void> {
  const store = useStore()
  try {
    await commands.authLogout()
  } finally {
    store.sessionUser = undefined
    store.userProfile = undefined
    window.dispatchEvent(new CustomEvent('jm:auth-required'))
  }
}
