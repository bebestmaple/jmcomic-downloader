# src/assets/

参与 Vite 构建的前端资源。

- `icon.png`：应用图标，被 `../App.vue`、导航和关于弹窗引用。
- `vue.svg`：脚手架遗留图标，如无引用可删除。

新增资源优先使用 SVG/WebP 并在组件中 `import`，让 Vite 生成带哈希的文件名；不要在这里放运行时用户上传内容。
