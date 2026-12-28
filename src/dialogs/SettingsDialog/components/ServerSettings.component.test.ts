// @vitest-environment happy-dom
import { h } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { NMessageProvider } from 'naive-ui/es/message/index'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import ServerSettings from './ServerSettings.vue'
import { useStore } from '../../../store.ts'
import type { BackupArchiveInfo, Config, StorageOverview } from '../../../bindings.ts'

const mocks = vi.hoisted(() => ({
  getStorageOverview: vi.fn(),
  cleanupStorage: vi.fn(),
  listStoredBackups: vi.fn(),
  authChangePassword: vi.fn(),
}))

vi.mock('../../../bindings.ts', () => ({
  commands: {
    getStorageOverview: mocks.getStorageOverview,
    cleanupStorage: mocks.cleanupStorage,
    listStoredBackups: mocks.listStoredBackups,
    authChangePassword: mocks.authChangePassword,
  },
}))

function emptyBucket() {
  return { bytes: 0, files: 0 }
}

function makeStorage(): StorageOverview {
  return {
    downloads: emptyBucket(),
    onlineStaging: emptyBucket(),
    exports: emptyBucket(),
    temp: emptyBucket(),
    logs: emptyBucket(),
    readerCache: emptyBucket(),
    database: emptyBucket(),
    secrets: emptyBucket(),
    totalBytes: 1024,
    totalFiles: 3,
    disk: {
      totalBytes: 1000,
      usedBytes: 200,
      availableBytes: 800,
      availablePercent: 80,
      lowSpace: false,
    },
  }
}

function makeConfig(): Config {
  return {
    exportRetentionDays: 0,
    downloadTempZipTtlMinutes: 60,
    orphanTempRetentionHours: 24,
    maintenanceIntervalHours: 24,
    logRetentionDays: 7,
    autoBackupEnabled: false,
    autoBackupIntervalHours: 24,
    autoBackupRetentionCount: 7,
  } as unknown as Config
}

async function mountSettings() {
  const pinia = createPinia()
  setActivePinia(pinia)
  const store = useStore()
  store.config = makeConfig()
  const wrapper = mount(
    {
      render() {
        return h(NMessageProvider, null, { default: () => h(ServerSettings) })
      },
    },
    { plugins: [pinia], attachTo: document.body },
  )
  await flushPromises()
  return { wrapper, store }
}

describe('ServerSettings 自动备份与备份下载', () => {
  beforeEach(() => {
    mocks.getStorageOverview.mockReset()
    mocks.listStoredBackups.mockReset()
    mocks.getStorageOverview.mockResolvedValue(makeStorage())
    mocks.listStoredBackups.mockResolvedValue([])
    document.body.innerHTML = ''
  })

  it('展示自动备份配置与 backups 目录中的归档列表和下载地址', async () => {
    const backups: BackupArchiveInfo[] = [
      {
        name: 'auto-backup-20260101-000000-000.zip',
        kind: 'auto',
        sizeBytes: 2048,
        modifiedAt: 1_767_225_600,
      },
      {
        name: 'pre-restore-20260102-000000-000.zip',
        kind: 'preRestore',
        sizeBytes: 1024,
        modifiedAt: 0,
      },
    ]
    mocks.listStoredBackups.mockResolvedValue(backups)
    const { wrapper } = await mountSettings()
    await vi.waitFor(() => {
      expect(wrapper.text()).toContain('auto-backup-20260101-000000-000.zip')
    })
    expect(wrapper.text()).toContain('已保存到 backups 目录的备份（2）')
    expect(wrapper.text()).toContain('自动备份')
    expect(wrapper.text()).toContain('恢复前快照')
    const intervalField = wrapper
      .findAll('.setting-field')
      .find((field) => field.text().includes('自动备份间隔小时'))
    expect(intervalField).toBeDefined()
    await intervalField!.find('.setting-hint').trigger('click')
    await flushPromises()
    expect(document.body.textContent).toContain('启用自动备份后生效')

    const links = wrapper.findAll('a')
    expect(links).toHaveLength(2)
    expect(links[0]!.attributes('href')).toBe('/api/v1/admin/backups/auto-backup-20260101-000000-000.zip')
    expect(links[1]!.attributes('href')).toBe('/api/v1/admin/backups/pre-restore-20260102-000000-000.zip')
    expect(wrapper.text()).toContain('2.0 KB')
    expect(wrapper.text()).toContain('-')
    wrapper.unmount()
  })

  it('切换自动备份开关后解除间隔和保留份数输入框限制', async () => {
    const { wrapper, store } = await mountSettings()
    const switchBox = wrapper.find('.n-switch')
    expect(switchBox.exists()).toBe(true)
    const inputs = wrapper.findAll('input')
    const disabledBefore = inputs.map((input) => input.attributes('disabled') !== undefined)
    expect(disabledBefore.some(Boolean)).toBe(true)

    await switchBox.trigger('click')
    await flushPromises()
    expect(store.config?.autoBackupEnabled).toBe(true)
    const intervalField = wrapper
      .findAll('.setting-field')
      .find((field) => field.text().includes('自动备份间隔小时'))
    await intervalField!.find('.setting-hint').trigger('click')
    await flushPromises()
    expect(document.body.textContent).toContain('默认 24 小时，范围 1-720')
    expect(document.body.textContent).not.toContain('启用自动备份后生效')
    const disabledAfter = wrapper.findAll('input').map((input) => input.attributes('disabled') !== undefined)
    expect(disabledAfter.every((disabled) => !disabled)).toBe(true)
    wrapper.unmount()
  })

  it('空备份列表显示提示，读取失败时保留空态不崩溃', async () => {
    const { wrapper } = await mountSettings()
    expect(wrapper.text()).toContain('暂无自动备份或恢复前快照')

    mocks.listStoredBackups.mockRejectedValue(new Error('目录不可读'))
    const refresh = wrapper.findAll('button').find((button) => button.text().includes('刷新列表'))
    await refresh!.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('暂无自动备份或恢复前快照')
    wrapper.unmount()
  })
})
