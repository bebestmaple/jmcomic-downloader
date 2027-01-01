/** 图片预取优先级，与浏览器 `fetchPriority` 取值一致。 */
export type PrefetchPriority = 'high' | 'auto' | 'low'

/** 一条图片预取请求，`key` 用于去重和按窗口取消。 */
export type PrefetchRequest = {
  key: string
  url: string
  priority?: PrefetchPriority
}

/** 预取队列依赖的最小图片接口，便于在测试中替换。 */
export interface PrefetchImage {
  decoding: string
  fetchPriority?: string
  src: string
  onload: (() => void) | null
  onerror: (() => void) | null
}

type PrefetchEntry = {
  request: PrefetchRequest
  status: 'queued' | 'loading' | 'loaded'
  image?: PrefetchImage
}

/**
 * 有上限的图片预取队列：按调用方给出的顺序优先加载靠前请求，
 * 窗口移动时取消已经不需要的排队或进行中请求，避免预读占满上游并发拖慢当前页。
 */
export class ImagePrefetchQueue {
  private readonly entries = new Map<string, PrefetchEntry>()
  private order: string[] = []
  private readonly active = new Set<string>()

  constructor(
    private readonly maxConcurrency = 2,
    private readonly createImage: () => PrefetchImage = () => new Image() as unknown as PrefetchImage,
  ) {}

  /** 用新的预取列表替换当前队列；已加载且地址未变的图片继续保留，避免重复请求。 */
  update(requests: PrefetchRequest[]): void {
    const desired = new Map(requests.map((request) => [request.key, request]))
    for (const [key, entry] of Array.from(this.entries)) {
      const next = desired.get(key)
      if (next === undefined || next.url !== entry.request.url) {
        this.drop(key)
      }
    }
    this.order = requests.map((request) => request.key)
    for (const request of requests) {
      if (!this.entries.has(request.key)) {
        this.entries.set(request.key, { request: { ...request }, status: 'queued' })
      }
    }
    this.pump()
  }

  /** 取消全部排队和进行中的预取，释放图片引用。 */
  clear(): void {
    for (const key of Array.from(this.entries.keys())) {
      this.drop(key)
    }
    this.order = []
    this.active.clear()
  }

  /** 移除单条预取；进行中的请求会立刻停止加载。 */
  private drop(key: string): void {
    const entry = this.entries.get(key)
    if (entry === undefined) {
      return
    }
    if (entry.status === 'loading') {
      const image = entry.image
      if (image !== undefined) {
        image.onload = null
        image.onerror = null
        image.src = ''
      }
      this.active.delete(key)
    }
    this.entries.delete(key)
  }

  /** 在并发上限内按顺序启动排队请求。 */
  private pump(): void {
    if (this.maxConcurrency <= 0) {
      return
    }
    for (const key of this.order) {
      if (this.active.size >= this.maxConcurrency) {
        return
      }
      const entry = this.entries.get(key)
      if (entry !== undefined && entry.status === 'queued') {
        this.start(key, entry)
      }
    }
  }

  /** 启动单条预取并绑定完成回调。 */
  private start(key: string, entry: PrefetchEntry): void {
    entry.status = 'loading'
    this.active.add(key)
    const image = this.createImage()
    image.decoding = 'async'
    if (entry.request.priority !== undefined) {
      image.fetchPriority = entry.request.priority
    }
    image.onload = () => {
      if (this.entries.get(key) !== entry) {
        return
      }
      entry.status = 'loaded'
      this.active.delete(key)
      this.pump()
    }
    image.onerror = () => {
      if (this.entries.get(key) !== entry) {
        return
      }
      this.entries.delete(key)
      this.active.delete(key)
      this.pump()
    }
    entry.image = image
    image.src = entry.request.url
  }
}
