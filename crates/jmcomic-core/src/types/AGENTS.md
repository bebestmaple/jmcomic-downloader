# types/

领域模型与前后端共享的数据结构。

## 核心类型

- `comic.rs`：漫画、章节列表、下载/导出目录推导、元数据读写。
- `chapter_info.rs`：章节信息、目录格式 `dir_fmt`、临时目录与相对路径。
- `search_result.rs`、`get_favorite_result.rs`、`get_weekly_result.rs`：列表接口的领域结果与“已下载”标记。
- `download_format.rs`、`favorite_sort.rs`、`search_sort.rs`、`search_scope.rs`、`search_time.rs`、`ranking.rs`、`proxy_mode.rs`：枚举与上游参数映射。
- `comic_info.rs`：`ComicInfo.xml` 结构。
- `log_metadata.rs`：结构化日志。

## 约定

- 面向 JSON 的结构使用 `#[serde(rename_all = "camelCase")]`，字段名变更会影响前端。
- `Comic::from_metadata` 读取漫画目录下的 `元数据.json`，失败时按调用方预期返回错误或默认值；不要假设一定抛错。
- `Comic::update_chapter_infos_fields` 用 `ScannedChapterInfo.is_readable` 决定章节是否已下载：空目录或只有元数据时清空 `chapter_download_dir`/`is_downloaded`，保留 `is_cbz_exported`/`is_pdf_exported`；`create_chapter_metadata_for_old_version` 只给确实有可读图片的旧版目录补建元数据。
- 路径推导集中在 `Comic` / `ChapterInfo`，其他模块不要重复拼目录。
- 目录名要过滤非法字符、处理简繁转换和末尾点；新增格式必须兼容旧目录。
- 枚举序列化名称是前端协议的一部分，改名要同步前端与测试。
