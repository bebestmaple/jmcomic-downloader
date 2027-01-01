import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Config } from '../bindings.ts'
import {
  hasUnsavedConfig,
  resetConfigSaveBaseline,
  resetConfigSaveStateForTests,
  saveConfigIfChanged,
} from './configSave.ts'

const mocks = vi.hoisted(() => ({
  saveConfig: vi.fn(),
}))

vi.mock('../bindings.ts', () => ({
  commands: {
    saveConfig: mocks.saveConfig,
  },
}))

/** 构造仅用于配置保存测试的最小配置对象。 */
function makeConfig(): Config {
  return {
    username: '',
    password: '',
    imgConcurrency: 8,
    chapterConcurrency: 2,
  } as unknown as Config
}

describe('configSave 配置保存基线', () => {
  beforeEach(() => {
    resetConfigSaveStateForTests()
    mocks.saveConfig.mockReset()
    mocks.saveConfig.mockResolvedValue({ status: 'ok', data: null })
  })

  it('记录加载基线后未修改的配置不会再次保存', async () => {
    const config = makeConfig()
    resetConfigSaveBaseline(config)
    expect(hasUnsavedConfig(config)).toBe(false)

    const result = await saveConfigIfChanged(config)

    expect(result).toEqual({ status: 'ok', data: null })
    expect(mocks.saveConfig).not.toHaveBeenCalled()
  })

  it('修改后只保存真实变化，并在成功后更新基线', async () => {
    const config = makeConfig()
    resetConfigSaveBaseline(config)
    config.imgConcurrency = 16
    expect(hasUnsavedConfig(config)).toBe(true)

    const first = await saveConfigIfChanged(config)
    const second = await saveConfigIfChanged(config)

    expect(first).toEqual({ status: 'ok', data: null })
    expect(second).toEqual({ status: 'ok', data: null })
    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
    expect(mocks.saveConfig.mock.calls[0]?.[0]).toMatchObject({ imgConcurrency: 16 })
    expect(hasUnsavedConfig(config)).toBe(false)
  })

  it('连续保存按队列串行并保持调用时的配置快照', async () => {
    const config = makeConfig()
    resetConfigSaveBaseline(config)
    let finishFirst: ((value: unknown) => void) | undefined
    mocks.saveConfig
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishFirst = resolve
          }),
      )
      .mockResolvedValueOnce({ status: 'ok', data: null })

    config.imgConcurrency = 12
    const first = saveConfigIfChanged(config)
    config.imgConcurrency = 24
    const second = saveConfigIfChanged(config)

    await Promise.resolve()
    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
    expect(mocks.saveConfig.mock.calls[0]?.[0]).toMatchObject({ imgConcurrency: 12 })

    finishFirst?.({ status: 'ok', data: null })
    await Promise.all([first, second])

    expect(mocks.saveConfig).toHaveBeenCalledTimes(2)
    expect(mocks.saveConfig.mock.calls[1]?.[0]).toMatchObject({ imgConcurrency: 24 })
  })

  it('保存失败或抛错时不更新基线，后续仍可重试', async () => {
    const config = makeConfig()
    resetConfigSaveBaseline(config)
    config.imgConcurrency = 18
    mocks.saveConfig
      .mockResolvedValueOnce({ status: 'error', error: { err_title: '失败', message: '写入失败' } })
      .mockRejectedValueOnce(new Error('网络错误'))
      .mockResolvedValueOnce({ status: 'ok', data: null })

    expect((await saveConfigIfChanged(config)).status).toBe('error')
    expect(hasUnsavedConfig(config)).toBe(true)
    await expect(saveConfigIfChanged(config)).rejects.toThrow('网络错误')
    expect(hasUnsavedConfig(config)).toBe(true)
    expect(await saveConfigIfChanged(config)).toEqual({ status: 'ok', data: null })
    expect(hasUnsavedConfig(config)).toBe(false)
    expect(mocks.saveConfig).toHaveBeenCalledTimes(3)
  })

  it('未记录基线时视为需要保存', async () => {
    const config = makeConfig()
    expect(hasUnsavedConfig(config)).toBe(true)
    await saveConfigIfChanged(config)
    expect(mocks.saveConfig).toHaveBeenCalledTimes(1)
  })
})
