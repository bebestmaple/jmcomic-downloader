/** 阅读区手势动作：翻页、切换章节、唤出菜单或不处理。 */
export type ReaderTapAction =
  | 'previousChapter'
  | 'previousPage'
  | 'menu'
  | 'nextPage'
  | 'nextChapter'
  | 'none'

/**
 * 阅读区点击分区。从左到右固定为：上一话边缘、上一页区、菜单区、下一页区、下一话边缘。
 * RTL 只交换左右翻页方向，边缘切章仍按物理左右排列，避免手机横屏时方向混乱。
 */
export function readerTapAction(
  ratio: number,
  direction: 'ltr' | 'rtl',
  chapterZones = true,
): ReaderTapAction {
  // 点击区域宽度异常时比例为 NaN，按中间点击处理，避免误触发切章。
  const clamped = Number.isFinite(ratio) ? Math.min(Math.max(ratio, 0), 1) : 0.5
  if (!chapterZones) {
    if (clamped < 0.3) {
      return direction === 'rtl' ? 'nextPage' : 'previousPage'
    }
    if (clamped > 0.7) {
      return direction === 'rtl' ? 'previousPage' : 'nextPage'
    }
    return 'menu'
  }
  if (clamped < 0.12) {
    return 'previousChapter'
  }
  if (clamped < 0.38) {
    return direction === 'rtl' ? 'nextPage' : 'previousPage'
  }
  if (clamped < 0.62) {
    return 'menu'
  }
  if (clamped < 0.88) {
    return direction === 'rtl' ? 'previousPage' : 'nextPage'
  }
  return 'nextChapter'
}
