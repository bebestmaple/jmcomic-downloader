import type { Comic } from '../../bindings.ts'

/** 一次阅读进度快照，包含保存进度所需的完整上下文。 */
export type ReadingProgressSnapshot = {
  comic: Comic
  chapterId: number
  page: number
  pageCount: number
  completed: boolean
}

/** 实际写入阅读进度的函数，`keepalive` 用于页面关闭或刷新时尽力提交。 */
export type ReadingProgressSaver = (snapshot: ReadingProgressSnapshot, keepalive: boolean) => Promise<unknown>

/** 阅读进度串行写入队列：在途请求按顺序执行，排队期间只保留最新快照。 */
export class ReadingProgressSaveQueue {
  private chain: Promise<void> = Promise.resolve()
  private pending: (ReadingProgressSnapshot & { keepalive: boolean }) | undefined
  private latest: ReadingProgressSnapshot | undefined

  constructor(
    private readonly save: ReadingProgressSaver,
    private readonly onError: (reason: unknown) => void = (reason) => console.warn('保存阅读进度失败', reason),
  ) {}

  /** 记住最近一次进度快照，供路由先清空会话再卸载组件时补交。 */
  remember(snapshot: ReadingProgressSnapshot): void {
    this.latest = snapshot
  }

  /** 把快照排入串行队列；尚未开始的旧快照会被新快照覆盖。 */
  enqueue(snapshot: ReadingProgressSnapshot, keepalive = false): Promise<void> {
    this.pending = {
      ...snapshot,
      keepalive: keepalive || this.pending?.keepalive === true,
    }
    this.chain = this.chain.then(async () => {
      const task = this.pending
      this.pending = undefined
      if (task === undefined) {
        return
      }
      try {
        await this.save(task, task.keepalive)
      } catch (reason) {
        this.onError(reason)
      }
    })
    return this.chain
  }

  /** 记住并排队保存一次进度。 */
  persist(snapshot: ReadingProgressSnapshot, keepalive = false): Promise<void> {
    this.remember(snapshot)
    return this.enqueue(snapshot, keepalive)
  }

  /** 用最近快照补交一次保存；没有快照时只等待当前队列结束。 */
  flushLatest(keepalive = true): Promise<void> {
    if (this.latest === undefined) {
      return this.chain
    }
    return this.enqueue(this.latest, keepalive)
  }

  /** 等待当前已排队的保存全部结束。 */
  whenIdle(): Promise<void> {
    return this.chain
  }
}
