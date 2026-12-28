# SettingsDialog/

设置弹窗外壳与分区容器。

- `SettingsDialog.vue`：加载配置、维护表单模型、保存/重置、切换分区。
- `components/DownloadSettings.vue`：下载目录、图片格式、`dir_fmt` 目录格式、目录名简繁转换。
- `components/ExportSettings.vue`：PDF 创建并发、导出策略（跳过模式/是否合并）。
- `components/NetworkSettings.vue`：章节/图片并发与间隔、收藏夹与库存任务间隔、扫描缓存 TTL、代理、自定义 API 域名。
- `components/ReaderSettings.vue`：阅读转码开关、目标格式、质量、最大像素、缓存保留时长与容量上限。
- `components/ServerSettings.vue`：导出/临时 ZIP/孤儿目录/日志保留策略、维护间隔、存储占用、自动备份开关/间隔/保留份数、`backups/` 列表（auto/preRestore 标签、大小、时间、下载链接）、完整备份下载与恢复提示、修改密码与退出登录；恢复提示要区分“停止 jmcomic 服务容器”和“关闭 Docker 服务”，说明 `docker compose run --rm jmcomic restore-backup` 及停容器后手动解压覆盖两种方式，并说明恢复前会自动生成 `pre-restore` 快照。组件测试见 `ServerSettings.component.test.ts`，覆盖配置表单、备份列表/下载链接、空态与读取失败。
- `components/SettingField.vue` / `SettingHint.vue`：统一表单行与说明文案。

保存时一次性提交完整 `Config`；敏感字段由后端脱敏返回，前端不要假设能读回明文密码。
