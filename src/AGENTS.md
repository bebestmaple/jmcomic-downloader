# src/（前端）

Vue 3 + TypeScript + Pinia + Naive UI + UnoCSS。构建产物是纯静态文件，由 Rust 服务同源托管。

## 入口与数据流

- `main.ts`：创建 Vue、Pinia，挂载 `App.vue`。
- `App.vue`：启动时调用 `commands.authMe()` 判断登录态，未登录显示 `LoginView`，已登录显示 `AppContent`。
- `AppContent.vue`：主框架、导航、页面切换、全局弹窗与 SSE 桥接；启动时初始化路由并由路由驱动当前标签/详情/阅读器；加载配置后记录配置保存基线，仅在配置确有变化时防抖保存。
- `router.ts`：自建 History API 路由（不引入 vue-router），负责解析/构造标签页、详情页与阅读器 URL、筛选分页 query、读写历史状态、保存/恢复滚动位置；初始根路径 `/` 会保留合法 query 后 replace 为 `/search`；`router.test.ts` 覆盖解析、导航、根路径整理与刷新恢复。
- `bindings.ts`：手写 Web API/SSE 适配层的统一出口，仅做 `export *`，保持各页面与测试原有的导入路径兼容；具体拆分在 `api/` 下：`api/types.ts` 放 DTO 与 `DownloadedComicsSnapshot`/`Result`，`api/http.ts` 放请求构造与 `TAURI_INVOKE`/响应校验，`api/commands.ts` 放 `commands` 命令映射，`api/events.ts` 放 SSE 事件映射与自动重连。
- `store.ts`：全局状态（配置、当前用户、列表结果、下载进度、导出历史、阅读会话、完整性报告、备份列表、弹窗开关）。
- `auth.ts`：会话失效事件与统一 401 处理。
- `types.ts`：前端本地类型。
- `utils/`：通用纯函数与 Vitest 用例（如 `formatBytes.ts`、负责本地/在线阅读源选择的 `chapter.ts`、负责配置基线/串行保存的 `configSave.ts`）。
- `panes/ReaderPane/progressSaveQueue.ts`：阅读进度串行保存队列（合并最新快照、keepalive 标记、卸载补交），配套 `.test.ts`；阅读器内部由 `useReaderProgress.ts` 封装队列、900ms 防抖、已读/未读标记与卸载补交。
- `*.component.test.ts`：组件交互测试，用 `@vue/test-utils` + happy-dom（文件首行 `// @vitest-environment happy-dom`），通过 mock `bindings.ts` 隔离网络请求。
- `test/phosphorStub.ts`：测试环境图标桩，由 `vitest.config.ts` 的 `@phosphor-icons/vue` 别名接入；新增用到的 Phosphor 图标时同步在桩中导出同名符号。

## 页面

`panes/` 下每个标签页一个目录或文件：推荐、搜索、书架、收藏、每周、库存、进度、章节详情和阅读器。章节详情从漫画卡片进入，不占主导航；页面按需挂载，避免常驻内存。

## 约定

- 不直接调用 Tauri；所有后端交互走 `bindings.ts`。章节是否走在线阅读统一用 `utils/chapter.ts` 的 `isChapterLocallyReadable` / `fetchChapterPages` 判定，不要在各页面重复写 `chapterDownloadDir`/`isCbzExported` 条件；未下载章节显示“在线读”，阅读器章节序列包含全部章节以支持本地/在线连续阅读。`fetchChapterPages` 接收可选 `AbortSignal`，单次请求 20 秒超时，成功且非空的页清单在前端缓存 5 分钟（最多 12 章，键区分本地/在线来源），测试需调用 `clearChapterPagesCache()` 隔离状态。
- 新增接口先改后端，再同步 `src/api/types.ts` 与 `src/api/commands.ts`（或事件在 `src/api/events.ts`），对外仍通过 `bindings.ts` 导出；`commands.ts` 统一通过 `runCommand<T>` 保持命令返回值类型，不要再用 `any`/`@ts-nocheck` 绕过类型检查。日志读取 `openLogFile(path, limit?)` 默认只拉最近 5000 行（服务端最大 20000 行），需要完整日志时使用下载接口。
- 配置保存统一调用 `utils/configSave.ts` 的 `saveConfigIfChanged`（`AppContent.vue` 负责记录基线、防抖保存与串行队列）；只有首次加载或外部重置后用 `resetConfigSaveBaseline` 更新基线，页面按钮不要直接调用 `save_config`。
- SSE 事件通过 `components/DownloadEventsBridge.vue` 等桥接组件写入 store，不要在每个页面重复订阅；该桥接组件先注册全部事件监听再加载任务快照，并将同一漫画的在线阅读整章转正式、下载完成、导出完成事件按漫画 ID 合并为排队同步，统一更新当前详情、阅读会话、搜索/收藏/每周列表，并派发 `window` 事件 `jm:library-changed` 通知库存页与书架页刷新。
- URL 是页面状态的唯一入口：每个标签页从 `getRouteQuery()` 初始化筛选/分页/子标签并回写 query（`replaceTabQuery` 避免污染历史）；详情用 `openChapter(comicId, from)`，阅读器用 `enterReaderFromChapter`/`enterReaderFromTab` 与 `syncReaderUrl`，返回用 `leaveReader`；刷新/前进后退必须能恢复，不要再用独立局部 mode 绕过 URL。直接打开 `/reader/...` 要能拉取漫画详情构建章节序列，缺失时提示并回退。
- 列表页的筛选控件/分页变化要先更新 URL 再请求数据，watch query 时注意避免重复请求；组件单测无路由时 `router.ts` 回退 `useStore()`，不要在组件里直接访问 `window.history`。
- 样式优先使用 Naive UI 组件与 UnoCSS 原子类；阅读器有独立手势与全屏逻辑，改动要兼顾手机/平板。
- 响应式约定：`<640px` 为手机，卡片 2 列；`sm` 起 3 列，`md` 起 3 列，`lg` 起 4 列，`xl` 起 5 列，`2xl` 起 6 列。
- 导航形态：`<md` 用底部标签栏 `MobileTabBar`（推荐/书架/搜索/库存 + “更多”面板），`md`–`lg` 用 76px 图标侧栏，`lg` 起用 236px 完整侧栏；新增页面只需改 `src/components/navItems.ts`。
- 工具栏在手机端必须换行或改成网格，不能产生横向滚动；`n-pagination` 的跳页输入框在 `sm` 以下隐藏（全局样式已处理）。
- 顶部栏和阅读器使用 `env(safe-area-inset-*)` 适配刘海屏；`index.html` 的 viewport 已开启 `viewport-fit=cover`，新增全屏层时不要写死高度。
- 阅读器点击分区逻辑在 `panes/ReaderPane/readerGestures.ts`，有独立 Vitest 用例；修改分区比例、RTL 或切章区域时要同步测试。Webtoon 页面比例缓存在 `panes/ReaderPane/readerPageRatios.ts`（localStorage、最多 1200 条、写入失败忽略），用于回填 `aspectRatio`/`containIntrinsicSize` 减少长图滚动条跳动；Webtoon 布局与滚动测量在 `panes/ReaderPane/useReaderWebtoonLayout.ts`，只对当前页附近窗口挂载 `<img>`（窗口计算在 `readerWebtoonWindow.ts`），窗口外仅保留占位元素，长章节不会一次挂载整章图片。
- 阅读器切换章节时保留旧页面作为加载遮罩背景，失败后“重试本章”按失败请求记录的章节和页码重试，不再跳回第一页；`PageList.source` 有三种值 `directory`/`archive`/`online`，`ReaderPane` 通过 `fetchChapterPages` 选择接口，并在底栏显示“归档”或“在线”标记；保存进度时同时传漫画名与章节标题，供书架在线续读使用。阅读器章节/页码通过 `syncReaderUrl` 写入 URL 并保留 `history.state.readerBack`，翻页后关闭仍回到原列表筛选。进度保存统一走 `ReadingProgressSaveQueue`，`onBeforeUnmount` 要用最近快照补交，不能在卸载时直接丢弃防抖中的进度。在线续读条目（`ContinueReadingItem.online=true`）在书架打开时优先复用 `store.comicCache` 中仍包含目标章节的漫画详情，未命中再调用 `commands.getComic` 并写入缓存。
- 本地库存删除必须二次确认并提示“阅读进度同步清除，已导出 PDF/CBZ 不受影响”；删除成功后刷新库存、继续阅读与更新状态。章节删除成功后重新拉取漫画详情，避免 stale 状态残留。
- 修改后执行 `pnpm run lint`、`pnpm run format:check`、`pnpm test`（Vitest 纯逻辑 + 组件交互测试）和 `pnpm run build`（含 `vue-tsc` 类型检查）；布局改动至少检查 320px、390px、834px、1440px 四种宽度无横向溢出。
- Naive UI 必须从 `naive-ui/es/<组件>/index` 深层导入（主题从 `naive-ui/es/themes/dark`），禁止从 `naive-ui` 桶入口导入，否则 Vitest 会展开整库导致收集阶段耗时数分钟；组件测试中 `@phosphor-icons/vue` 由 `src/test/phosphorStub.ts` 轻量桩替代，新增图标时同步补充桩的具名导出。
- `vite.config.ts` 只固定拆分 `vue`/`pinia` 与 `@phosphor-icons/vue`；不要重新把 `naive-ui` 合并成单 chunk，否则会产生 >500KB 警告并拖慢首屏。
