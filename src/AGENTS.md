# src/（前端）

Vue 3 + TypeScript + Pinia + Naive UI + UnoCSS。构建产物是纯静态文件，由 Rust 服务同源托管。

## 入口与数据流

- `main.ts`：创建 Vue、Pinia，挂载 `App.vue`。
- `App.vue`：启动时调用 `commands.authMe()` 判断登录态，未登录显示 `LoginView`，已登录显示 `AppContent`。
- `AppContent.vue`：主框架、导航、页面切换、全局弹窗与 SSE 桥接。
- `bindings.ts`：手写的 Web API/SSE 适配层，把原桌面命令名映射为 `fetch` 请求；类型与后端 DTO 对应。
- `store.ts`：全局状态（配置、当前用户、列表结果、下载进度、阅读会话、弹窗开关）。
- `auth.ts`：会话失效事件与统一 401 处理。
- `types.ts`：前端本地类型。

## 页面

`panes/` 下每个标签页一个目录或文件：推荐、搜索、书架、收藏、每周、库存、进度、章节详情和阅读器。章节详情从漫画卡片进入，不占主导航；页面按需挂载，避免常驻内存。

## 约定

- 不直接调用 Tauri；所有后端交互走 `bindings.ts`。
- 新增接口先改后端，再同步 `bindings.ts` 类型与命令映射。
- SSE 事件通过 `components/DownloadEventsBridge.vue` 等桥接组件写入 store，不要在每个页面重复订阅。
- 样式优先使用 Naive UI 组件与 UnoCSS 原子类；阅读器有独立手势与全屏逻辑，改动要兼顾手机/平板。
- 修改后执行 `pnpm test`（Vitest 纯逻辑测试）和 `pnpm run build`（含 `vue-tsc` 类型检查）。
