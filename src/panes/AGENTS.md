# src/panes/

主界面的标签页，每个页面负责一类数据和一个主要用户任务。

| 页面 | 作用 |
| --- | --- |
| `RecommendPane.vue` | 首页编辑精选推荐 |
| `SearchPane.vue` | 关键词搜索、范围/排序/时间筛选、分页 |
| `BookshelfPane.vue` | 书架：游标分页展示未读完记录（每页 50 本，滚动到底自动加载，也可点按钮），按最近阅读排序并续读；监听 `jm:library-changed` 自动刷新 |
| `bookshelfPagination.ts` | 书架分页合并纯函数，按漫画 + 章节去重，配套 `.test.ts` |
| `FavoritePane.vue` | 收藏夹分页与一键下载 |
| `WeeklyPane.vue` | 每周必看档期与分类 |
| `DownloadedPane/` | 本地库存扫描、排序、搜索、批量选择与导出入口，监听 `jm:library-changed` 静默刷新库存与继续阅读；`sortComics.ts` 有纯函数测试，`DownloadedPane.component.test.ts` 覆盖自动刷新 |
| `ProgressesPane/` | 未完成/已完成下载、导出进度 |
| `ChapterPane/` | 单本漫画详情、章节选择、下载与导出；从卡片进入，不在主导航展示 |
| `ReaderPane/` | 在线阅读器；点击分区逻辑在 `readerGestures.ts`，有 Vitest 边界用例 |

## 约定

- 页面切换由 `store.currentTabName` 驱动，非当前页不常驻挂载。
- 列表数据保存在 store，页面只触发加载与渲染；返回列表时尽量复用已有数据。
- 移动端与桌面端共用组件，交互要同时验证触摸与鼠标。
