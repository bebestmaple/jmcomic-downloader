# ReaderPane/

在线阅读器，是本项目交互最复杂的页面。

## 能力

- 翻页模式与 Webtoon 纵向滚动；单页/双页、RTL、适应屏幕/宽度/高度/原始尺寸、缩放、全屏。
- 键盘、鼠标滚轮、触摸滑动与点击分区翻页；点击左/中/右区域分别上一页、唤出菜单、下一页。
- 章节切换、页码跳转、阅读进度保存与“继续阅读”。
- 图片按需请求，支持 Range、ETag、浏览器缓存；后端可转码为 WebP/JPEG/PNG 并缓存。
- 支持目录章节与 CBZ/ZIP 归档章节；未下载章节在线阅读由服务端边读边保存到下载目录，读完整章后转为正式已下载章节，提示文案需说明“已读页面会自动保存到下载目录”。
- 根据设备性能调整预取页数与转码开关，避免低配 NAS 或手机内存过高。

## 文件

- `ReaderPane.vue`：阅读器主体、页面布局、预取、进度、菜单与手势绑定。
- `readerGestures.ts`：点击分区到动作的映射，纯函数，便于单测。
- `progressSaveQueue.ts`：`ReadingProgressSaveQueue` 串行保存队列，合并防抖快照、保留 keepalive 标记、卸载/后退时补交最近快照；配套 `.test.ts`。

## 修改提示

- 手势改动必须同时验证手机、平板、桌面和 RTL/双页模式。
- 预取要限制并发与数量；不要把整章图片一次性加入 DOM。图片预取统一走 `ImagePrefetchQueue`，章节清单请求传入 `AbortSignal` 并带 20 秒超时，切章和卸载时同时取消请求与图片队列。切章加载中保留旧页面避免空白；失败后需按失败请求的章节与页码重试。
- 图片 URL 带 `v`（源版本）与 `m`（转码指纹），修改缓存策略时同步后端。
- 阅读器 URL 为 `/reader/<comicId>/<chapterId>?page=N`，翻页/切章通过 `syncReaderUrl` 更新（保留 `history.state.readerBack`），刷新与直接打开按 URL 恢复页码；关闭阅读器优先回退原列表/详情。进度保存不要在组件内另写防抖链，统一用 `progressSaveQueue`；`onBeforeUnmount` 必须 `flushLatest(true)`，防止 popstate 先清会话后丢进度。