# downloader/

漫画章节下载调度与执行。

## 模块职责

- `download_manager.rs`：全局下载管理器。维护任务表、章节/图片并发信号量、暂停/恢复/删除、启动恢复。
- `download_task.rs`：单个章节任务的生命周期：创建目录、拉取章节信息、下载图片、写元数据、完成/失败状态。
- `download_img_task.rs`：单张图片下载，负责重试、格式识别、落盘与进度上报。
- `download_task_state.rs`：任务状态枚举及序列化规则，状态会持久化到 SQLite。

## 数据流

1. 路由或前端创建任务 -> `DownloadManager::create_download_task(s)`。
2. 管理器按 `chapter_concurrency` 排队，任务内部按 `img_concurrency` 下载图片。
3. 每张图片完成后更新进度并广播 `DownloadEvent`。
4. 任务结束写入 `Completed` / `Failed`；失败时通过 `DownloadTask::fail_task` 记录错误摘要并随 `TaskUpdate.errorReason` 和任务持久化快照输出，重新排队/完成时清空；服务重启时未完成任务自动续跑。

## 约束

- 不要在 async 上下文里做阻塞文件 IO；重活放 `spawn_blocking`。
- 并发上限来自配置，修改时要同步 `Config` 归一化和设置页。
- 暂停/恢复必须可重复调用且不破坏已下载文件。
- 失败重试要有上限，避免坏图无限重试。
- 测试要覆盖空任务、重复操作、断点续跑和失败状态。
