# DownloadedPane/components/

库存页的子组件。

- `DownloadedComicCard.vue`：单本库存漫画卡片，处理封面加载失败、移动端点击/滑动与操作菜单。
- `UpdateDownloadedComicsButton.vue`：调用更新库存接口，展示运行中/完成状态。

卡片交互要避免“点击进入”和“滑动”冲突；触摸设备上不要依赖 hover 才能操作。
