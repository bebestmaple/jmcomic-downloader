# responses/

JM 上游接口的原始响应 DTO，只做 JSON 结构与 Rust 类型之间的映射。

## 文件对应关系

- `search_resp.rs`：搜索与重定向响应。
- `get_comic_resp_data.rs`：漫画详情、相关推荐。
- `get_chapter_resp_data.rs`：章节详情与图片列表。
- `get_favorite_resp_data.rs`：收藏夹与收藏漫画。
- `get_weekly_resp_data.rs` / `get_weekly_info_resp_data.rs`：每周必看列表与分类元信息。
- `get_user_profile_resp_data.rs`：JM 用户资料。
- `promote_resp.rs`：首页推荐位。
- `toggle_favorite_resp_data.rs`：收藏切换结果。

## 约定

- 字段名以 JM 实际返回为准，使用 `serde(rename = ...)` / `rename_all` 适配，不要凭直觉改名。
- 上游字段经常缺失或类型不稳定，可选字段用 `Option` 并提供默认值。
- 这里不放业务判断、不读配置、不访问文件系统；转换逻辑放到 `../types/` 的 `from_resp_data`。
- 改动 DTO 后要跑对应模块测试，并检查前端 `src/bindings.ts` 是否需要同步。
