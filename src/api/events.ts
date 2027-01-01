// 服务端 SSE 事件：事件名映射、自动重连与 listen/once/emit 兼容对象。

import type {
  CheckDownloadedUpdatesEvent,
  DownloadAllFavoritesEvent,
  DownloadEvent,
  ExportCbzEvent,
  ExportPdfEvent,
  LogEvent,
  OnlineChapterFinalizedEvent,
  UpdateDownloadedComicsEvent,
} from './types.ts'

type EventPayload<T> = { event: string; id: number; payload: T }
type EventCallback<T> = (event: EventPayload<T>) => void
type EventObj<T> = {
  /** 持续监听事件，返回取消订阅函数。 */
  listen: (cb: EventCallback<T>) => Promise<() => void>
  /** 只监听一次事件。 */
  once: (cb: EventCallback<T>) => Promise<() => void>
  /** 触发一次本地事件。 */
  emit: (payload?: T) => Promise<void>
}

type ServerEventMap = {
  checkDownloadedUpdatesEvent: CheckDownloadedUpdatesEvent
  downloadAllFavoritesEvent: DownloadAllFavoritesEvent
  downloadEvent: DownloadEvent
  exportCbzEvent: ExportCbzEvent
  exportPdfEvent: ExportPdfEvent
  logEvent: LogEvent
  onlineChapterFinalizedEvent: OnlineChapterFinalizedEvent
  updateDownloadedComicsEvent: UpdateDownloadedComicsEvent
}

const eventMappings: Record<keyof ServerEventMap, string> = {
  checkDownloadedUpdatesEvent: 'check-downloaded-updates-event',
  downloadAllFavoritesEvent: 'download-all-favorites-event',
  downloadEvent: 'download-event',
  exportCbzEvent: 'export-cbz-event',
  exportPdfEvent: 'export-pdf-event',
  logEvent: 'log-event',
  onlineChapterFinalizedEvent: 'online-chapter-finalized-event',
  updateDownloadedComicsEvent: 'update-downloaded-comics-event',
}

const eventListeners = new Map<string, Set<EventCallback<unknown>>>()
let eventSource: EventSource | undefined
let eventSourceRetry: number | undefined
let eventSourceStarted = false

/** 懒启动 SSE 连接，确保只建立一次。 */
function ensureEventSource() {
  if (eventSourceStarted) return
  eventSourceStarted = true
  connectEventSource()
}

/** 建立 SSE 连接，并在断开后自动重连。 */
function connectEventSource() {
  if (eventSource) eventSource.close()
  eventSource = new EventSource('/api/v1/events')
  for (const name of Object.values(eventMappings)) {
    eventSource.addEventListener(name, (raw) => {
      try {
        const payload: unknown = JSON.parse((raw as MessageEvent).data)
        const callbacks = eventListeners.get(name)
        if (!callbacks) return
        for (const callback of Array.from(callbacks)) {
          callback({ event: name, id: 0, payload })
        }
      } catch (error) {
        console.error('解析 SSE 事件失败', error)
      }
    })
  }
  eventSource.addEventListener('resync', () => {
    window.dispatchEvent(new CustomEvent('jm:resync'))
  })
  eventSource.onerror = () => {
    eventSource?.close()
    eventSource = undefined
    if (eventSourceRetry !== undefined) window.clearTimeout(eventSourceRetry)
    eventSourceRetry = window.setTimeout(connectEventSource, 3000)
  }
}

/** 注册监听器，并把未知载荷转发给对应事件的具体回调。 */
function addListener<T>(name: string, callback: EventCallback<T>): () => void {
  let callbacks = eventListeners.get(name)
  if (!callbacks) {
    callbacks = new Set()
    eventListeners.set(name, callbacks)
  }
  const wrapped: EventCallback<unknown> = (event) => callback(event as EventPayload<T>)
  callbacks.add(wrapped)
  return () => callbacks?.delete(wrapped)
}

/** 按事件映射表生成 `listen`/`once`/`emit` 兼容对象。 */
function __makeEvents__<T extends Record<string, unknown>>(mappings: { [K in keyof T]: string }) {
  const events: Record<string, EventObj<unknown>> = {}
  for (const key of Object.keys(mappings) as Array<keyof T & string>) {
    const name = mappings[key]
    events[key] = {
      listen(callback) {
        ensureEventSource()
        return Promise.resolve(addListener(name, callback))
      },
      once(callback) {
        ensureEventSource()
        const holder: { unlisten?: () => void } = {}
        const wrapped: EventCallback<unknown> = (event) => {
          holder.unlisten?.()
          callback(event)
        }
        holder.unlisten = addListener(name, wrapped)
        return Promise.resolve(() => holder.unlisten?.())
      },
      emit() {
        return Promise.resolve()
      },
    }
  }
  return events as unknown as { [K in keyof T]: EventObj<T[K]> }
}

/** 服务端 SSE 事件集合，事件名与后端事件总线保持一致。 */
export const events = __makeEvents__<ServerEventMap>(eventMappings)
