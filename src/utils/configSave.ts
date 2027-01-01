// 配置保存公共逻辑：跳过初始加载和未变化的配置，避免每次进入页面都写库并清空服务端缓存。

import { commands, type CommandError, type Config, type Result } from '../bindings.ts'

let savedConfigJson: string | undefined
let saveChain: Promise<Result<null, CommandError>> = Promise.resolve({ status: 'ok', data: null })

/** 判断当前配置与最近一次成功保存的配置是否存在差异。 */
export function hasUnsavedConfig(config: Config): boolean {
  return savedConfigJson === undefined || JSON.stringify(config) !== savedConfigJson
}

/** 记录服务端加载完成后的配置基线，后续只有真实修改才会触发保存。 */
export function resetConfigSaveBaseline(config: Config): void {
  savedConfigJson = JSON.stringify(config)
}

/**
 * 串行保存配置快照。
 *
 * 调用时立即序列化配置，避免等待前一次保存期间响应式对象继续变化导致提交内容错位；
 * 与最近一次成功保存的快照一致时直接返回成功，不发送请求。
 */
export function saveConfigIfChanged(config: Config): Promise<Result<null, CommandError>> {
  const json = JSON.stringify(config)
  const snapshot = JSON.parse(json) as Config
  const run = async (): Promise<Result<null, CommandError>> => {
    if (json === savedConfigJson) {
      return { status: 'ok', data: null }
    }
    const result = await commands.saveConfig(snapshot)
    if (result.status === 'ok') {
      savedConfigJson = json
    }
    return result
  }
  const next = saveChain.then(run, run)
  // 单次请求抛错时仍让后续保存可以继续执行，错误原样返回给本次调用方。
  saveChain = next.catch(() => ({ status: 'ok' as const, data: null }))
  return next
}

/** 重置模块内的保存基线与串行队列，供单元测试隔离使用。 */
export function resetConfigSaveStateForTests(): void {
  savedConfigJson = undefined
  saveChain = Promise.resolve({ status: 'ok', data: null })
}
