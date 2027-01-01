import { describe, expect, it } from 'vitest'
import type { Comic } from '../../bindings'
import { sortDownloadedComics } from './sortComics'

/** 构造一本库存漫画，只填写排序会用到的字段。 */
function comic(id: number, name: string, comicDownloadDir?: string): Comic {
  return {
    id,
    name,
    comicDownloadDir,
  } as Comic
}

describe('sortDownloadedComics', () => {
  it('recent 保持服务端返回的顺序，且返回副本', () => {
    const comics = [comic(3, 'C'), comic(1, 'A'), comic(2, 'B')]
    const sorted = sortDownloadedComics(comics, 'recent')
    expect(sorted.map((entry) => entry.id)).toEqual([3, 1, 2])
    expect(sorted).not.toBe(comics)
  })

  it('oldest 反转服务端顺序且不修改原数组', () => {
    const comics = [comic(3, 'C'), comic(1, 'A'), comic(2, 'B')]
    const sorted = sortDownloadedComics(comics, 'oldest')
    expect(sorted.map((entry) => entry.id)).toEqual([2, 1, 3])
    expect(comics.map((entry) => entry.id)).toEqual([3, 1, 2])
  })

  it('标题升序使用目录名自然排序，数字按大小比较', () => {
    const comics = [
      comic(1, '第10卷', 'C:\\downloads\\第10卷'),
      comic(2, '第2卷', 'C:/downloads/第2卷/'),
      comic(3, '第1卷', '/data/downloads/第1卷'),
    ]
    const sorted = sortDownloadedComics(comics, 'name-asc')
    expect(sorted.map((entry) => entry.id)).toEqual([3, 2, 1])
  })

  it('标题降序与升序相反', () => {
    const comics = [comic(1, 'B'), comic(2, 'A'), comic(3, 'C')]
    const sorted = sortDownloadedComics(comics, 'name-desc')
    expect(sorted.map((entry) => entry.id)).toEqual([3, 1, 2])
  })

  it('目录缺失时退回漫画标题，目录为空时也使用标题', () => {
    const comics = [comic(1, '第10卷'), comic(2, '第2卷', ''), comic(3, '第1卷', '/')]
    const sorted = sortDownloadedComics(comics, 'name-asc')
    expect(sorted.map((entry) => entry.id)).toEqual([3, 2, 1])
  })
})
