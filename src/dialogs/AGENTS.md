# src/dialogs/

全局弹窗组件。

- `LoginDialog.vue`：JM 账号登录，可选记住凭据。
- `SettingsDialog/SettingsDialog.vue`：应用设置入口。
- `LogDialog.vue`：实时日志查看、级别过滤、原始日志下载。
- `AboutDialog.vue`：版本与项目信息。

弹窗通过 `store` 的布尔状态控制显示；关闭时释放大列表/定时器，避免后台占用内存。
