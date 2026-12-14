# src/components/

跨页面复用的展示组件。

| 文件 | 作用 |
| --- | --- |
| `AppNav.vue` | 顶部/侧边导航、标签切换、账号菜单 |
| `ComicCard.vue` | 漫画网格卡片（封面、标题、下载状态、操作） |
| `DownloadAllFavoriteButton.vue` | 一键下载收藏夹按钮与运行状态 |
| `DownloadEventsBridge.vue` | 订阅下载/导出 SSE 并同步 store |
| `FloatLabelInput.vue` | 浮动标签输入框 |
| `IconButton.vue` | 统一图标按钮（提示、尺寸、禁用态） |

## 约定

- 组件只接收 props、发出事件，不直接发请求；请求由页面或 store 负责。
- 卡片要兼容移动端触摸与桌面 hover，避免只依赖 hover 展示关键操作。
- 新增通用组件先检查是否已有同类实现，避免重复。
