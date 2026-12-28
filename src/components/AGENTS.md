# src/components/

跨页面复用的展示组件。

| 文件 | 作用 |
| --- | --- |
| `AppNav.vue` | 侧边导航（推荐、搜索、书架、收藏、每周、库存、任务）与当前漫画入口；`md`–`lg` 收缩成图标栏，`lg` 起显示完整文案；章节详情不占导航项；交互测试见 `AppNav.component.test.ts` |
| `navItems.ts` | 导航项唯一数据源：`NAV_ITEMS`、手机主标签 `MOBILE_PRIMARY_TABS`、`findNavItem`；新增页面只改这里 |
| `MobileTabBar.vue` | 手机（`<md`）底部标签栏：推荐/书架/搜索/库存 + “更多”，带任务小红点与安全区适配 |
| `MobileMoreSheet.vue` | 手机“更多”底部面板：收藏夹、每周必看、下载任务、当前漫画、设置/日志/关于/退出登录；交互测试见 `MobileMoreSheet.component.test.ts` |
| `ComicCard.vue` | 漫画网格卡片（封面、标题、下载状态、操作） |
| `DownloadAllFavoriteButton.vue` | 一键下载收藏夹按钮与运行状态 |
| `DownloadEventsBridge.vue` | 订阅下载/导出/在线阅读整章转正式 SSE，写入 `store.progresses` / `store.exportProgresses`，同步 store 与漫画详情，并通过 `jm:library-changed` 通知库存/书架刷新；导出完成与下载完成复用同一套同步；组件测试见 `DownloadEventsBridge.component.test.ts` |
| `FloatLabelInput.vue` | 浮动标签输入框 |
| `IconButton.vue` | 统一图标按钮（提示、尺寸、禁用态） |

## 约定

- 组件只接收 props、发出事件，不直接发请求；请求由页面或 store 负责。
- 卡片要兼容移动端触摸与桌面 hover，避免只依赖 hover 展示关键操作。
- 新增通用组件先检查是否已有同类实现，避免重复。
- 组件交互测试使用 happy-dom 和 `@vue/test-utils`，`bindings.ts` 用 `vi.mock` 替换；测试文件命名为 `*.component.test.ts`。
