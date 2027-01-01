// @vitest-environment happy-dom
import { ref } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Comic, PageInfo } from '../../bindings.ts'
import { useStore } from '../../store.ts'
import { useReaderProgress } from './useReaderProgress.ts'

const mocks = vi.hoisted(() => ({
  saveReadingProgress: vi.fn(),
  messageSuccess: vi.fn(),
  messageError: vi.fn(),
}))

vi.mock('naive-ui/es/message/index', () => ({
  useMessage: () => ({ success: mocks.messageSuccess, error: mocks.messageError }),
}))

vi.mock('../../bindings.ts', () => ({
  commands: {
    saveReadingProgress: mocks.saveReadingProgress,
  },
}))

const comic = {
  id: 88,
  name: '进度测试漫画',
  chapterInfos: [{ chapterId: 7, chapterTitle: '第 7 话' }],
} as unknown as Comic

const pages = [
  { page: 1, url: '/1.png' },
  { page: 2, url: '/2.png' },
  { page: 3, url: '/3.png' },
] as PageInfo[]

function setup() {
  setActivePinia(createPinia())
  const store = useStore()
  store.readerSession = { comic, chapterId: 7, page: 1, returnTab: 'search' }
  const page = ref(2)
  const pageList = ref<PageInfo[]>([...pages])
  const progressOverride = ref<{ page: number; completed: boolean }>()
  const reader = useReaderProgress({ page, pages: pageList, progressOverride })
  return { store, page, pageList, progressOverride, reader }
}

describe('useReaderProgress 阅读进度 composable', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.clearAllMocks()
    mocks.saveReadingProgress.mockResolvedValue(undefined)
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('防抖保存当前页并补充漫画名和章节标题', async () => {
    const { reader } = setup()
    reader.scheduleSave()
    expect(mocks.saveReadingProgress).not.toHaveBeenCalled()

    await vi.advanceTimersByTimeAsync(900)
    await vi.waitFor(() => expect(mocks.saveReadingProgress).toHaveBeenCalledTimes(1))
    expect(mocks.saveReadingProgress).toHaveBeenCalledWith(88, 7, 2, 3, false, '进度测试漫画', '第 7 话', false)

    await reader.flushProgress(undefined, true)
    expect(mocks.saveReadingProgress).toHaveBeenLastCalledWith(88, 7, 2, 3, false, '进度测试漫画', '第 7 话', true)
  })

  it('标记已读和未读会覆盖当前进度并给出反馈', async () => {
    const { reader, progressOverride } = setup()
    await reader.markRead()
    expect(progressOverride.value).toEqual({ page: 3, completed: true })
    expect(mocks.saveReadingProgress).toHaveBeenLastCalledWith(88, 7, 3, 3, true, '进度测试漫画', '第 7 话', false)
    expect(mocks.messageSuccess).toHaveBeenCalledWith('已标记本话为已读')

    await reader.markUnread()
    expect(progressOverride.value).toEqual({ page: 0, completed: false })
    expect(mocks.saveReadingProgress).toHaveBeenLastCalledWith(88, 7, 0, 3, false, '进度测试漫画', '第 7 话', false)
    expect(mocks.messageSuccess).toHaveBeenCalledWith('已标记本话为未读')
  })

  it('标记失败时展示错误且保留原进度', async () => {
    const { reader, progressOverride } = setup()
    // 标记前会先补交一次当前进度，这里让同一轮内的全部保存失败以覆盖错误提示分支。
    mocks.saveReadingProgress.mockRejectedValue(new Error('网络中断'))
    await reader.markRead()
    expect(mocks.messageError).toHaveBeenCalledWith('网络中断')
    expect(progressOverride.value).toBeUndefined()

    mocks.saveReadingProgress.mockRejectedValue('未知异常')
    await reader.markUnread()
    expect(mocks.messageError).toHaveBeenLastCalledWith('标记失败')
  })

  it('卸载时补交防抖中的最近进度，并保留 keepalive 标记', async () => {
    const { reader, store } = setup()
    reader.scheduleSave()
    // 浏览器后退会先清空会话再卸载组件，队列仍应补交最近快照。
    store.readerSession = undefined
    reader.flushPendingOnUnmount()

    await vi.waitFor(() => expect(mocks.saveReadingProgress).toHaveBeenCalledTimes(1))
    expect(mocks.saveReadingProgress).toHaveBeenCalledWith(88, 7, 2, 3, false, '进度测试漫画', '第 7 话', true)
    await vi.advanceTimersByTimeAsync(1000)
    expect(mocks.saveReadingProgress).toHaveBeenCalledTimes(1)
  })

  it('没有会话或页面清单时相关操作安全跳过', async () => {
    const { reader, store, pageList } = setup()
    store.readerSession = undefined
    reader.scheduleSave()
    await reader.flushProgress()
    await reader.markRead()
    await reader.markUnread()
    reader.flushPendingOnUnmount()
    expect(mocks.saveReadingProgress).not.toHaveBeenCalled()
    expect(mocks.messageSuccess).not.toHaveBeenCalled()

    store.readerSession = { comic, chapterId: 7, page: 1, returnTab: 'search' }
    pageList.value = []
    await reader.markRead()
    expect(mocks.saveReadingProgress).not.toHaveBeenCalled()
  })
})
