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

- `ReaderPane.vue`：阅读器主体编排，保留页面布局、视口/手势/键盘绑定、章节加载与图片重试。
- `ReaderHeader.vue`：顶部栏，包含退出、日夜切换、阅读设置、全屏与关闭按钮。
- `ReaderFooter.vue`：底栏，包含章节切换、翻页滑块、页码与来源标记。
- `ReaderSettingsPanel.vue`：阅读设置面板，承载主题/模式/方向/适应方式/双页/预加载/缩放/背景/点击分区与已读标记操作。
- `readerSettings.ts`：阅读设置类型、默认值、localStorage 读写（读取异常时回退默认值）、预加载页数归一化与选项列表。
- `readerPageRatios.ts`：Webtoon 图片宽高比 localStorage 缓存（键 `jmcomic.reader.page-ratios.v1`、最多 1200 条、校验 0.05–20），用于首屏前回填 `aspectRatio`/`containIntrinsicSize`，读写失败静默降级。
- `readerWebtoonWindow.ts`：Webtoon 图片挂载窗口纯函数（当前页前 2 页、后 `preloadAhead` 页且至少 2 页），配套 `.test.ts`。
- `useReaderWebtoonLayout.ts`：封装 Webtoon 页面元素引用、图片挂载判断、滚动定位与可视页二分检测、已挂载图片高度/比例缓存、窗口 resize 与卸载清理；`ReaderPane.vue` 只保留模板与业务编排。
- `useReaderProgress.ts`：封装进度保存队列、防抖提交、显式标记已读/未读、关闭前刷新与卸载补交。
- `useReaderPrefetch.ts`：封装当前章预加载队列、下一章清单/首图预取、合并式消费预取章节与卸载清理。
- `reader.css`：阅读器独立样式（chrome、设置面板、Webtoon 页面布局与接缝修复），子组件共用。
- `readerGestures.ts`：点击分区到动作的映射，纯函数，便于单测。
- `progressSaveQueue.ts`：`ReadingProgressSaveQueue` 串行保存队列，合并防抖快照、保留 keepalive 标记、卸载/后退时补交最近快照；配套 `.test.ts`。

## 修改提示

- 手势改动必须同时验证手机、平板、桌面和 RTL/双页模式。
- Webtoon 页面用 `readerPageRatios` 记录图片真实比例并在布局前计算占位高度，减少滚动条跳动；滚动时只对当前页附近窗口挂载 `<img>`，窗口外保留 `[data-page]` 占位元素，避免长章节 DOM/解码内存过高；卸载时 flush 防抖写入，不要把原始图片比例直接写满 localStorage。
- 预取要限制并发与数量；不要把整章图片一次性加入 DOM。图片预取统一走 `ImagePrefetchQueue`，章节清单请求传入 `AbortSignal` 并带 20 秒超时，切章和卸载时同时取消请求与图片队列。切章加载中保留旧页面避免空白；失败后需按失败请求的章节与页码重试。
- 图片 URL 带 `v`（源版本）与 `m`（转码指纹），修改缓存策略时同步后端。
- 阅读器 URL 为 `/reader/<comicId>/<chapterId>?page=N`，翻页/切章通过 `syncReaderUrl` 更新（保留 `history.state.readerBack`），刷新与直接打开按 URL 恢复页码；关闭阅读器优先回退原列表/详情。进度保存不要在组件内另写防抖链，统一由 `useReaderProgress.ts` 封装 `progressSaveQueue`；`onBeforeUnmount` 调用 `flushPendingOnUnmount()` 补交最近快照，防止 popstate 先清会话后丢进度。