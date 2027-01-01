import { describe, expect, it } from 'vitest'
import { ImagePrefetchQueue, type PrefetchImage, type PrefetchRequest } from './imagePrefetchQueue.ts'

/** 可控假图片：记录创建顺序，便于验证并发上限和取消行为。 */
class FakeImage implements PrefetchImage {
  decoding = ''
  fetchPriority?: string
  src = ''
  onload: (() => void) | null = null
  onerror: (() => void) | null = null

  constructor(readonly created: FakeImage[]) {
    created.push(this)
  }

  /** 模拟图片加载完成。 */
  finish(): void {
    this.onload?.()
  }

  /** 模拟图片加载失败。 */
  fail(): void {
    this.onerror?.()
  }
}

/** 构造预取队列并返回可观察的图片创建列表。 */
function createQueue(maxConcurrency: number) {
  const created: FakeImage[] = []
  const queue = new ImagePrefetchQueue(maxConcurrency, () => new FakeImage(created))
  return { queue, created }
}

describe('ImagePrefetchQueue', () => {
  it('按请求顺序在并发上限内启动，完成一张后再启动下一张', () => {
    const { queue, created } = createQueue(2)
    const requests: PrefetchRequest[] = [
      { key: '1', url: '/1.png', priority: 'auto' },
      { key: '2', url: '/2.png', priority: 'low' },
      { key: '3', url: '/3.png', priority: 'low' },
      { key: '4', url: '/4.png', priority: 'low' },
    ]
    queue.update(requests)
    expect(created.map((image) => image.src)).toEqual(['/1.png', '/2.png'])
    expect(created[0]?.fetchPriority).toBe('auto')
    expect(created[0]?.decoding).toBe('async')

    created[0]?.finish()
    expect(created.map((image) => image.src)).toEqual(['/1.png', '/2.png', '/3.png'])
    created[1]?.finish()
    created[2]?.finish()
    expect(created[3]?.src).toBe('/4.png')
  })

  it('窗口变化时取消跑远的进行中或排队请求，并优先启动窗口内靠前页', () => {
    const { queue, created } = createQueue(1)
    queue.update([
      { key: '1', url: '/1.png' },
      { key: '2', url: '/2.png' },
      { key: '3', url: '/3.png' },
    ])
    expect(created[0]?.src).toBe('/1.png')

    queue.update([
      { key: '3', url: '/3.png' },
      { key: '4', url: '/4.png' },
    ])
    expect(created[0]?.src).toBe('')
    expect(created[0]?.onload).toBeNull()
    expect(created[0]?.onerror).toBeNull()
    expect(created[1]?.src).toBe('/3.png')
    expect(created).toHaveLength(2)
  })

  it('已加载且地址未变的图片不重复创建，地址变化时重新加载', () => {
    const { queue, created } = createQueue(2)
    queue.update([{ key: '1', url: '/1.png' }])
    created[0]?.finish()
    expect(created).toHaveLength(1)

    queue.update([{ key: '1', url: '/1.png' }])
    expect(created).toHaveLength(1)

    queue.update([{ key: '1', url: '/1.png?v=2' }])
    expect(created).toHaveLength(2)
    expect(created[1]?.src).toBe('/1.png?v=2')
  })

  it('预取失败后释放并发名额并启动下一张，窗口再次更新时可重试', () => {
    const { queue, created } = createQueue(1)
    queue.update([
      { key: '1', url: '/1.png' },
      { key: '2', url: '/2.png' },
    ])
    created[0]?.fail()
    expect(created[1]?.src).toBe('/2.png')

    queue.update([
      { key: '1', url: '/1.png' },
      { key: '2', url: '/2.png' },
    ])
    expect(created).toHaveLength(2)
    created[1]?.finish()
    expect(created).toHaveLength(3)
    expect(created[2]?.src).toBe('/1.png')
  })

  it('清理队列会取消全部请求并丢弃已加载引用', () => {
    const { queue, created } = createQueue(1)
    queue.update([
      { key: '1', url: '/1.png' },
      { key: '2', url: '/2.png' },
    ])
    created[0]?.finish()
    expect(created[1]?.src).toBe('/2.png')

    queue.clear()
    expect(created[1]?.src).toBe('')
    expect(created[1]?.onload).toBeNull()

    queue.update([{ key: '1', url: '/1.png' }])
    expect(created).toHaveLength(3)
  })
})
