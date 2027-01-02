// Web API 运行时：桌面版命令名到 REST 路径的映射、统一 fetch 与错误处理。

import type { DownloadedComicsSnapshot } from './types.ts'

type HttpMethod = 'GET' | 'POST' | 'PUT' | 'DELETE'
type QueryValue = string | number | boolean | undefined
type CommandArgs = Record<string, unknown>

type RequestSpec = {
  /** HTTP 请求方法。 */
  method: HttpMethod
  /** API 相对路径。 */
  path: string
  /** JSON 请求体。 */
  body?: unknown
  /** URL 查询参数。 */
  query?: Record<string, QueryValue>
  /** 响应数据转换函数。 */
  transform?: (value: unknown) => unknown
}

/** 读取可放入 URL 查询串的标量参数，非法类型按未传处理。 */
function queryValue(value: unknown): QueryValue {
  return typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean' ? value : undefined
}

/** 把路径参数编码为安全的字符串片段。 */
function pathValue(value: unknown): string {
  return encodeURIComponent(String(value))
}

/** 读取字符串参数，缺省时使用空串。 */
function textValue(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback
}

/** 把桌面版命令名映射为 Web API 的请求方法、路径和参数。 */
function commandSpec(command: string, args?: CommandArgs): RequestSpec {
  const a = args ?? {}
  switch (command) {
    case 'get_config':
      return { method: 'GET', path: '/api/v1/config' }
    case 'save_config':
      return { method: 'PUT', path: '/api/v1/config', body: a.config, transform: () => null }
    case 'login':
      return {
        method: 'POST',
        path: '/api/v1/jm/login',
        body: { username: a.username, password: a.password, rememberCredentials: a.rememberCredentials },
      }
    case 'search':
      return {
        method: 'GET',
        path: '/api/v1/jm/search',
        query: {
          keyword: textValue(a.keyword),
          page: queryValue(a.page),
          sort: queryValue(a.sort),
          scope: queryValue(a.scope),
          time: queryValue(a.time),
        },
      }
    case 'get_recommend':
      return { method: 'GET', path: '/api/v1/jm/recommend' }
    case 'get_ranking':
      return {
        method: 'GET',
        path: '/api/v1/jm/rankings',
        query: { period: queryValue(a.period), page: queryValue(a.page), category: queryValue(a.category) },
      }
    case 'get_comic':
      return { method: 'GET', path: `/api/v1/jm/comics/${pathValue(a.aid)}` }
    case 'get_favorite_folder':
      return {
        method: 'GET',
        path: `/api/v1/jm/favorites/${pathValue(a.folderId)}`,
        query: { page: queryValue(a.page), sort: queryValue(a.sort) },
      }
    case 'get_weekly_info':
      return { method: 'GET', path: '/api/v1/jm/weekly-info' }
    case 'get_weekly':
      return {
        method: 'GET',
        path: '/api/v1/jm/weekly',
        query: { categoryId: queryValue(a.categoryId), typeId: queryValue(a.typeId) },
      }
    case 'get_user_profile':
      return { method: 'GET', path: '/api/v1/jm/profile' }
    case 'create_download_task':
      return {
        method: 'POST',
        path: '/api/v1/download-tasks',
        body: { comic: a.comic, chapterId: a.chapterId },
      }
    case 'create_download_tasks':
      return {
        method: 'POST',
        path: '/api/v1/download-tasks/batch',
        body: { comic: a.comic, chapterIds: a.chapterIds },
      }
    case 'pause_download_task':
      return { method: 'POST', path: `/api/v1/download-tasks/${pathValue(a.chapterId)}/pause` }
    case 'resume_download_task':
      return { method: 'POST', path: `/api/v1/download-tasks/${pathValue(a.chapterId)}/resume` }
    case 'delete_download_task':
      return { method: 'DELETE', path: `/api/v1/download-tasks/${pathValue(a.chapterId)}` }
    case 'download_comic':
      return { method: 'POST', path: `/api/v1/jm/comics/${pathValue(a.aid)}/download` }
    case 'download_all_favorites':
      return { method: 'POST', path: '/api/v1/downloads/favorites' }
    case 'update_downloaded_comics':
      return { method: 'POST', path: '/api/v1/downloaded/update' }
    case 'sync_favorite_folder':
      return { method: 'POST', path: '/api/v1/jm/favorites/sync' }
    case 'get_downloaded_comics':
      return { method: 'GET', path: '/api/v1/downloaded' }
    case 'delete_downloaded_comic':
      return { method: 'DELETE', path: `/api/v1/library/comics/${pathValue(a.comicId)}` }
    case 'delete_downloaded_chapter':
      return {
        method: 'DELETE',
        path: `/api/v1/library/comics/${pathValue(a.comicId)}/chapters/${pathValue(a.chapterId)}`,
      }
    case 'check_downloaded_updates':
      return {
        method: 'POST',
        path: '/api/v1/downloaded/check-updates',
        query: { force: a.force === true ? 'true' : undefined },
        transform: () => null,
      }
    case 'get_downloaded_updates':
      return { method: 'GET', path: '/api/v1/downloaded/updates' }
    case 'get_library_comic':
      return { method: 'GET', path: `/api/v1/library/comics/${pathValue(a.comicId)}` }
    case 'get_reader_pages':
      return {
        method: 'GET',
        path: `/api/v1/library/comics/${pathValue(a.comicId)}/chapters/${pathValue(a.chapterId)}/pages`,
      }
    case 'get_online_reader_pages':
      return {
        method: 'GET',
        path: `/api/v1/online/comics/${pathValue(a.comicId)}/chapters/${pathValue(a.chapterId)}/pages`,
      }
    case 'get_reading_progress':
      return {
        method: 'GET',
        path: '/api/v1/reading/progress',
        query: { comicId: queryValue(a.comicId), chapterId: queryValue(a.chapterId) },
      }
    case 'get_comic_progress':
      return {
        method: 'GET',
        path: '/api/v1/reading/progress/comic',
        query: { comicId: queryValue(a.comicId) },
      }
    case 'save_reading_progress':
      return {
        method: 'PUT',
        path: '/api/v1/reading/progress',
        body: {
          comicId: a.comicId,
          chapterId: a.chapterId,
          page: a.page,
          pageCount: a.pageCount,
          completed: a.completed,
          comicName: a.comicName,
          chapterTitle: a.chapterTitle,
        },
      }
    case 'get_continue_reading':
      return {
        method: 'GET',
        path: '/api/v1/reading/continue',
        query: { limit: queryValue(a.limit), cursor: queryValue(a.cursor) },
      }
    case 'export_cbz':
      return { method: 'POST', path: '/api/v1/exports/cbz', body: { comic: a.comic } }
    case 'export_pdf':
      return { method: 'POST', path: '/api/v1/exports/pdf', body: { comic: a.comic } }
    case 'export_cbz_chapters':
      return {
        method: 'POST',
        path: '/api/v1/exports/cbz/chapters',
        body: { comic: a.comic, chapterIds: a.chapterIds },
      }
    case 'export_pdf_chapters':
      return {
        method: 'POST',
        path: '/api/v1/exports/pdf/chapters',
        body: { comic: a.comic, chapterIds: a.chapterIds },
      }
    case 'list_exports':
      return { method: 'GET', path: '/api/v1/exports' }
    case 'delete_export':
      return {
        method: 'DELETE',
        path: `/api/v1/exports/${pathValue(a.exportId)}`,
        transform: () => undefined,
      }
    case 'check_comic_integrity':
      return { method: 'GET', path: `/api/v1/library/comics/${pathValue(a.comicId)}/integrity` }
    case 'list_stored_backups':
      return { method: 'GET', path: '/api/v1/admin/backups' }
    case 'get_storage_overview':
      return { method: 'GET', path: '/api/v1/admin/storage' }
    case 'cleanup_storage':
      return { method: 'POST', path: '/api/v1/admin/storage/cleanup' }
    case 'get_logs_dir_size':
      return { method: 'GET', path: '/api/v1/logs/size' }
    case 'get_log_files':
      return { method: 'GET', path: '/api/v1/logs/files' }
    case 'open_log_file':
      return {
        method: 'GET',
        path: '/api/v1/logs/content',
        query: { path: textValue(a.path), limit: queryValue(a.limit) },
      }
    case 'get_synced_comic':
      return { method: 'POST', path: '/api/v1/sync/comic', body: { comic: a.comic } }
    case 'get_synced_comic_in_favorite':
      return { method: 'POST', path: '/api/v1/sync/favorite', body: { comic: a.comic } }
    case 'get_synced_comic_in_search':
      return { method: 'POST', path: '/api/v1/sync/search', body: { comic: a.comic } }
    case 'get_synced_comic_in_weekly':
      return { method: 'POST', path: '/api/v1/sync/weekly', body: { comic: a.comic } }
    case 'get_download_tasks':
      return { method: 'GET', path: '/api/v1/download-tasks' }
    case 'auth_me':
      return { method: 'GET', path: '/api/v1/auth/me' }
    case 'auth_login':
      return {
        method: 'POST',
        path: '/api/v1/auth/login',
        body: { username: a.username, password: a.password },
      }
    case 'auth_logout':
      return { method: 'POST', path: '/api/v1/auth/logout', transform: () => undefined }
    case 'auth_change_password':
      return {
        method: 'POST',
        path: '/api/v1/auth/password',
        body: { currentPassword: a.currentPassword, newPassword: a.newPassword },
        transform: () => undefined,
      }
    case 'jm_clear_credentials':
      return { method: 'POST', path: '/api/v1/jm/credentials/clear' }
    case 'show_path_in_file_manager':
      throw { err_title: '不支持', message: 'Web 版不提供服务器文件管理器' }
    case 'greet':
      return { method: 'GET', path: '/api/v1/config', transform: () => '' }
    default:
      throw { err_title: '未知命令', message: `未知命令: ${command}` }
  }
}

/** 兼容桌面版 `invoke` 的调用入口，实际转发到 Web API。 */
export async function TAURI_INVOKE<T = unknown>(command: string, args?: CommandArgs, signal?: AbortSignal): Promise<T> {
  const spec = commandSpec(command, args)
  const url = new URL(spec.path, window.location.origin)
  if (spec.query) {
    for (const [key, value] of Object.entries(spec.query)) {
      if (value !== undefined && value !== null) url.searchParams.set(key, String(value))
    }
  }
  const response = await fetch(url.toString(), {
    method: spec.method,
    credentials: 'include',
    headers: spec.body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: spec.body === undefined ? undefined : JSON.stringify(spec.body),
    signal,
    keepalive: command === 'save_reading_progress' && args?.keepalive === true,
  })
  await ensureResponseOk(response)
  if (response.status === 204) return null as T
  const value: unknown = await response.json()
  return (spec.transform ? spec.transform(value) : value) as T
}

/** 统一处理登录失效与非 2xx 错误，保持桌面版命令和直接请求行为一致。 */
async function ensureResponseOk(response: Response): Promise<void> {
  if (response.status === 401) {
    window.dispatchEvent(new CustomEvent('jm:auth-required'))
    throw { err_title: '未登录', message: '登录已失效，请重新登录' }
  }
  if (!response.ok) {
    let message = `请求失败 (${response.status})`
    try {
      const body = (await response.json()) as { error?: { message?: string } }
      message = body?.error?.message ?? message
    } catch {
      // 非 JSON 错误响应保留状态码
    }
    throw { err_title: '请求失败', message }
  }
}

export async function getDownloadedComicsSnapshot(): Promise<DownloadedComicsSnapshot> {
  const response = await fetch(new URL('/api/v1/downloaded', window.location.origin).toString(), {
    method: 'GET',
    credentials: 'include',
  })
  await ensureResponseOk(response)
  const comics = (await response.json()) as DownloadedComicsSnapshot['comics']
  return { comics, stale: response.headers.get('x-inventory-stale') === '1' }
}
