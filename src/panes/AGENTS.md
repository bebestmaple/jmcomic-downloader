# src/panes/

主界面的标签页，每个页面负责一类数据和一个主要用户任务。

| 页面 | 作用 |
| --- | --- |
| `RecommendPane.vue` | 首页编辑精选推荐 |
| `SearchPane.vue` | 关键词搜索、范围/排序/时间筛选、分页 |
| `FavoritePane.vue` | 收藏夹分页与一键下载 |
| `WeeklyPane.vue` | 每周必看档期与分类 |
| `DownloadedPane/` | 本地库存扫描、章节查看、导出入口 |
| `ProgressesPane/` | 未完成/已完成下载、导出进度 |
| `ChapterPane/` | 单本漫画详情、章节选择、下载与导出 |
| `ReaderPane/` | 在线阅读器 |

## 约定

- 页面切换由 `store.currentTabName` 驱动，非当前页不常驻挂载。
- 列表数据保存在 store，页面只触发加载与渲染；返回列表时尽量复用已有数据。
- 移动端与桌面端共用组件，交互要同时验证触摸与鼠标。
