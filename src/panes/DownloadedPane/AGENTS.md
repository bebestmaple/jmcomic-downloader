# DownloadedPane/

本地库存页：扫描下载目录中的漫画元数据，展示已下载漫画与章节状态。

- `DownloadedPane.vue`：刷新库存、网格列表、搜索、排序、批量选择、导出与删除（单本卡片删除 + 勾选批量删除，逐本请求并提示成功/失败）。
- `sortComics.ts`：库存排序纯函数，支持最近/最早更新和标题自然排序。
- `components/DownloadedComicCard.vue`：库存卡片、封面、章节统计、操作菜单，以及带二次确认的删除本地漫画按钮；组件交互测试见 `components/DownloadedComicCard.component.test.ts`。
- `components/UpdateDownloadedComicsButton.vue`：触发后端刷新库存任务并显示进度。

库存来自文件系统扫描，不是数据库；用户手工放入 `<data>/downloads/` 的目录也应能被识别。删除入口调用 `deleteDownloadedComic`，仅删除下载目录并同步清理阅读进度，不影响 `exports/`；存在活动下载任务时后端返回 409，前端直接展示服务端提示。

加载行为：库存列表通过 `getDownloadedComicsSnapshot()` 请求 `/api/v1/downloaded` 并读取 `x-inventory-stale` 响应头。首次进入（`store.downloadedComicsLoaded` 为 `false`）才显示全屏 `loading`，之后进入页面先展示 Pinia 中已有列表并静默刷新；返回旧快照时按 400/800/1500/2500/4000 毫秒递增间隔静默重拉，之后保持 4000 毫秒间隔持续补拉（慢速 NAS 扫描也能在完成后自动更新），直到 `stale=false` 或组件卸载。已有本地列表时忽略旧快照覆盖，避免删除的卡片被旧缓存闪回；删除成功后会先在本地过滤已删漫画再刷新。组件卸载时取消重试定时器并丢弃过期请求。`DownloadEventsBridge` 在在线阅读整章转为正式下载后会派发 `jm:library-changed`，库存页监听该事件静默重拉库存与继续阅读，无需手动刷新页面。
