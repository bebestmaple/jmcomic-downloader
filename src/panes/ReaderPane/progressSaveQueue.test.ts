import { describe, expect, it, vi } from 'vitest'
import type { Comic } from '../../bindings.ts'
import { ReadingProgressSaveQueue, type ReadingProgressSnapshot } from './progressSaveQueue.ts'

const comic = { id: 88, name: '进度测试漫画', chapterInfos: [] } as unknown as Comic

function snapshot(page: number, completed = false): ReadingProgressSnapshot {
  return { comic, chapterId: 7, page, pageCount: 10, completed }
}

describe('ReadingProgressSaveQueue', () => {
  it('同步连续排队时只保留最新快照并合并 keepalive 标记', async () => {
    const calls: Array<{ page: number; keepalive: boolean }> = []
    const queue = new ReadingProgressSaveQueue(async (task, keepalive) => {
      calls.push({ page: task.page, keepalive })
    })
    const first = queue.enqueue(snapshot(1), false)
    const second = queue.enqueue(snapshot(2), true)
    await Promise.all([first, second])
    expect(calls).toEqual([{ page: 2, keepalive: true }])
  })

  it('在途写入完成后按顺序保存排队快照，单个失败不影响后续保存', async () => {
    let release!: () => void
    const firstGate = new Promise<void>((resolve) => {
      release = resolve
    })
    const calls: number[] = []
    const errors: unknown[] = []
    const queue = new ReadingProgressSaveQueue(
      async (task) => {
        calls.push(task.page)
        if (task.page === 1) {
          await firstGate
          throw new Error('网络中断')
        }
      },
      (reason) => errors.push(reason),
    )

    queue.enqueue(snapshot(1), false)
    await Promise.resolve()
    expect(calls).toEqual([1])

    const pending = queue.enqueue(snapshot(2), false)
    const latest = queue.enqueue(snapshot(3), false)
    release()
    await Promise.all([pending, latest])

    expect(calls).toEqual([1, 3])
    expect(errors).toHaveLength(1)
  })

  it('persist 记住快照，flushLatest 在没有会话时也能补交最近一次进度', async () => {
    const saved: ReadingProgressSnapshot[] = []
    const flags: boolean[] = []
    const queue = new ReadingProgressSaveQueue(async (task, keepalive) => {
      saved.push({ ...task })
      flags.push(keepalive)
    })
    await queue.flushLatest()
    expect(saved).toHaveLength(0)

    await queue.persist(snapshot(4), false)
    await queue.flushLatest(true)
    expect(saved.map((task) => task.page)).toEqual([4, 4])
    expect(flags).toEqual([false, true])

    queue.remember(snapshot(6, true))
    await queue.flushLatest()
    expect(saved[2]).toMatchObject({ page: 6, completed: true })
    expect(flags[2]).toBe(true)
  })

  it('persist 在保存失败时记录错误但保持队列可继续使用', async () => {
    const error = vi.fn()
    const saved: number[] = []
    const queue = new ReadingProgressSaveQueue(async (task) => {
      saved.push(task.page)
      if (task.page === 5) {
        throw new Error('写入失败')
      }
    }, error)
    await queue.persist(snapshot(5))
    await queue.persist(snapshot(6))
    expect(error).toHaveBeenCalledTimes(1)
    expect(saved).toEqual([5, 6])
  })
})
