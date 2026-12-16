# DownloadedPane/components/

库存页的子组件。

- `DownloadedComicCard.vue`：单本库存漫画卡片，处理封面加载失败、移动端点击/滑动、导出操作以及带确认提示的删除本地漫画按钮（`handleDeleteComic` / `deleting`）。
- `UpdateDownloadedComicsButton.vue`：调用更新库存接口，展示运行中/完成状态。

卡片交互要避免“点击进入”和“滑动”冲突；触摸设备上不要依赖 hover 才能操作。删除按钮使用 `NPopconfirm` 原地确认，避免误触；确认文案明确已导出文件不受影响，删除请求进行中禁用重复点击。
