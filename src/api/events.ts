// @ts-nocheck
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

const eventMappings: Record<string, string> = {
  checkDownloadedUpdatesEvent: "check-downloaded-updates-event",
  downloadAllFavoritesEvent: "download-all-favorites-event",
  downloadEvent: "download-event",
  exportCbzEvent: "export-cbz-event",
  exportPdfEvent: "export-pdf-event",
  logEvent: "log-event",
  onlineChapterFinalizedEvent: "online-chapter-finalized-event",
  updateDownloadedComicsEvent: "update-downloaded-comics-event",
}

const eventListeners = new Map<string, Set<EventCallback<any>>>()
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
  eventSource = new EventSource("/api/v1/events")
  for (const name of Object.values(eventMappings)) {
    eventSource.addEventListener(name, (raw) => {
      try {
        const payload = JSON.parse((raw as MessageEvent).data)
        const callbacks = eventListeners.get(name)
        if (!callbacks) return
        for (const callback of Array.from(callbacks)) {
          callback({ event: name, id: 0, payload })
        }
      } catch (error) {
        console.error("解析 SSE 事件失败", error)
      }
    })
  }
  eventSource.addEventListener("resync", () => {
    window.dispatchEvent(new CustomEvent("jm:resync"))
  })
  eventSource.onerror = () => {
    eventSource?.close()
    eventSource = undefined
    if (eventSourceRetry !== undefined) window.clearTimeout(eventSourceRetry)
    eventSourceRetry = window.setTimeout(connectEventSource, 3000)
  }
}

/** 按事件映射表生成 `listen`/`once`/`emit` 兼容对象。 */
function __makeEvents__<T extends Record<string, any>>(mappings: Record<keyof T, string>) {
  const events: Record<string, EventObj<any>> = {}
  for (const key of Object.keys(mappings)) {
    const name = mappings[key as keyof T] as string
    events[key] = {
      listen(callback) {
        ensureEventSource()
        let callbacks = eventListeners.get(name)
        if (!callbacks) {
          callbacks = new Set()
          eventListeners.set(name, callbacks)
        }
        callbacks.add(callback)
        return Promise.resolve(() => callbacks?.delete(callback))
      },
      once(callback) {
        ensureEventSource()
        let callbacks = eventListeners.get(name)
        if (!callbacks) {
          callbacks = new Set()
          eventListeners.set(name, callbacks)
        }
        /** 一次性监听包装器，触发后自动移除。 */
        const wrapped = (event: EventPayload<any>) => {
          callbacks?.delete(wrapped)
          callback(event)
        }
        callbacks.add(wrapped)
        return Promise.resolve(() => callbacks?.delete(wrapped))
      },
      emit() {
        return Promise.resolve()
      },
    }
  }
  return events as { [K in keyof T]: EventObj<T[K]> }
}

/** user-defined events **/


/** 服务端 SSE 事件集合，事件名与后端事件总线保持一致。 */
export const events = __makeEvents__<{
checkDownloadedUpdatesEvent: CheckDownloadedUpdatesEvent,
downloadAllFavoritesEvent: DownloadAllFavoritesEvent,
downloadEvent: DownloadEvent,
exportCbzEvent: ExportCbzEvent,
exportPdfEvent: ExportPdfEvent,
logEvent: LogEvent,
onlineChapterFinalizedEvent: OnlineChapterFinalizedEvent,
updateDownloadedComicsEvent: UpdateDownloadedComicsEvent
}>({
checkDownloadedUpdatesEvent: "check-downloaded-updates-event",
downloadAllFavoritesEvent: "download-all-favorites-event",
downloadEvent: "download-event",
exportCbzEvent: "export-cbz-event",
exportPdfEvent: "export-pdf-event",
logEvent: "log-event",
onlineChapterFinalizedEvent: "online-chapter-finalized-event",
updateDownloadedComicsEvent: "update-downloaded-comics-event"
})
