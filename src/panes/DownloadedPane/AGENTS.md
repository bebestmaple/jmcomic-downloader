# DownloadedPane/

本地库存页：扫描下载目录中的漫画元数据，展示已下载漫画与章节状态。

- `DownloadedPane.vue`：刷新库存、网格列表、进入章节页/阅读器。
- `components/DownloadedComicCard.vue`：库存卡片、封面、章节统计、操作菜单。
- `components/UpdateDownloadedComicsButton.vue`：触发后端刷新库存任务并显示进度。

库存来自文件系统扫描，不是数据库；用户手工放入 `<data>/downloads/` 的目录也应能被识别。
