import type { Comic } from '../../bindings.ts'

/** 本地库存的排序方式。 */
export type DownloadedSortMode = 'recent' | 'oldest' | 'name-asc' | 'name-desc'

// 中文标题里经常混有数字，用 numeric 让“第2卷”排在“第10卷”前面。
const collator = new Intl.Collator('zh-Hans-CN', { numeric: true, sensitivity: 'base' })

/** 取漫画目录名；目录缺失时退回漫画标题。 */
function comicDirName(comic: Comic): string {
  const path = comic.comicDownloadDir?.replace(/\\/g, '/').replace(/\/+$/, '') ?? ''
  const name = path.slice(path.lastIndexOf('/') + 1)
  return name === '' ? comic.name : name
}

/**
 * 按指定方式排序库存。
 *
 * `recent` 依赖后端返回顺序：服务端按 `元数据.json` 的修改时间倒序扫描，
 * 因此最近新增或更新过章节的漫画会排在前面。
 */
export function sortDownloadedComics(comics: readonly Comic[], mode: DownloadedSortMode): Comic[] {
  const sorted = [...comics]
  switch (mode) {
    case 'recent':
      return sorted
    case 'oldest':
      return sorted.reverse()
    case 'name-asc':
      return sorted.sort((left, right) => collator.compare(comicDirName(left), comicDirName(right)))
    case 'name-desc':
      return sorted.sort((left, right) => collator.compare(comicDirName(right), comicDirName(left)))
  }
}
