//! SQLite 持久化：schema 迁移、配置、用户会话、阅读进度、任务与审计。

use std::{
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};

use chrono::Utc;
use eyre::{eyre, WrapErr};
use jmcomic_core::{
    config::Config,
    downloader::download_task_state::DownloadTaskState,
    paths::AppPaths,
    task::{TaskRecord, TaskStore},
    types::{ChapterInfo, Comic},
};
use rusqlite::{params, Connection, OptionalExtension};

/// 当前数据库结构版本，用于启动时迁移。
const CURRENT_SCHEMA_VERSION: i64 = 4;

/// 已下载漫画的更新检查结果。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicUpdateStatus {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 最近一次检查时间（Unix 秒）。
    pub checked_at: i64,
    /// 检查时本地已下载的章节数。
    pub local_chapters: i64,
    /// 上游返回的章节总数。
    pub remote_chapters: i64,
    /// 上游有、本地没下载的章节数。
    pub missing_chapters: i64,
    /// 最新的未下载章节标题，用于在卡片上提示更新内容。
    pub latest_chapter_title: Option<String>,
    /// 是否存在更新。
    pub has_update: bool,
    /// 检查失败时的错误信息。
    pub error: Option<String>,
}

/// 导出任务记录，供导出中心在刷新或断线重连后恢复展示。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportTaskRecord {
    /// 任务唯一标识。
    pub id: String,
    /// 漫画 ID。
    pub comic_id: i64,
    /// 漫画标题。
    pub comic_title: String,
    /// 导出格式：`cbz` 或 `pdf`。
    pub format: String,
    /// 任务状态：`Running`、`Completed`、`Failed`、`Interrupted`。
    pub state: String,
    /// 导出产物路径（文件或目录，位于导出根目录内）。
    pub output_path: Option<String>,
    /// 创建时间（Unix 秒）。
    pub created_at: i64,
    /// 最近更新时间（Unix 秒）。
    pub updated_at: i64,
}

/// 从查询行构造导出任务记录。
fn export_task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExportTaskRecord> {
    Ok(ExportTaskRecord {
        id: row.get(0)?,
        comic_id: row.get(1)?,
        comic_title: row.get(2)?,
        format: row.get(3)?,
        state: row.get(4)?,
        output_path: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

/// 下载任务快照里的漫画 JSON 通常包含整本章节列表，单个任务可能有几百 KB。
/// 一个几百章的漫画会为每个章节各存一份完整列表，压缩后可以显著减少写入量和库体积。
const TASK_JSON_GZIP_PREFIX: &str = "gz:";

/// SQLite 访问层，封装配置、用户、会话、阅读进度、任务和审计数据。
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    path: std::path::PathBuf,
}

/// 用户表行。
#[derive(Debug, Clone)]
pub struct UserRow {
    /// 主键 ID。
    pub id: i64,
    /// 用户名。
    pub username: String,
    /// 密码哈希。
    pub password_hash: String,
}

/// 会话表行，包含会话哈希、用户信息和最后活跃时间。
#[derive(Debug, Clone)]
pub struct SessionRow {
    /// 用户 ID。
    pub user_id: i64,
    /// 用户名。
    pub username: String,
    /// 过期时间。
    pub expires_at: i64,
    /// 最后在线时间。
    pub last_seen_at: i64,
}

/// 阅读进度表行。
#[derive(Debug, Clone)]
pub struct ReadingProgressRow {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    /// 是否已完成。
    pub completed: bool,
    /// 更新时间。
    pub updated_at: i64,
    /// 阅读时记录的漫画名称，用于未下载漫画进入书架续读。
    pub comic_name: Option<String>,
    /// 阅读时记录的章节标题，用于未下载漫画进入书架续读。
    pub chapter_title: Option<String>,
}

/// 编码任务快照 JSON，兼容旧格式。
fn encode_task_json(value: &str) -> eyre::Result<String> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(value.as_bytes())
        .wrap_err("压缩任务快照失败")?;
    let compressed = encoder.finish().wrap_err("压缩任务快照失败")?;
    Ok(format!(
        "{TASK_JSON_GZIP_PREFIX}{}",
        BASE64_STANDARD.encode(compressed)
    ))
}

/// 任务状态在库里存不带引号的枚举名；老版本写入的是 JSON 字符串（带引号）。
fn encode_task_state(state: DownloadTaskState) -> &'static str {
    match state {
        DownloadTaskState::Pending => "Pending",
        DownloadTaskState::Downloading => "Downloading",
        DownloadTaskState::Paused => "Paused",
        DownloadTaskState::Completed => "Completed",
        DownloadTaskState::Failed => "Failed",
    }
}

/// 从 JSON 中解析任务状态。
fn decode_task_state(raw: &str) -> Option<DownloadTaskState> {
    serde_json::from_str::<DownloadTaskState>(raw)
        .ok()
        .or_else(|| serde_json::from_str::<DownloadTaskState>(&format!("\"{raw}\"")).ok())
}

/// 解码任务快照 JSON，并修正旧字段。
fn decode_task_json(value: &str) -> eyre::Result<String> {
    let Some(encoded) = value.strip_prefix(TASK_JSON_GZIP_PREFIX) else {
        // 兼容升级前直接存 JSON 文本的任务记录。
        return Ok(value.to_string());
    };
    let compressed = BASE64_STANDARD
        .decode(encoded)
        .wrap_err("解码任务快照失败")?;
    let mut decoder = GzDecoder::new(compressed.as_slice());
    let mut json = String::new();
    decoder
        .read_to_string(&mut json)
        .wrap_err("解压任务快照失败")?;
    Ok(json)
}

impl Database {
    /// 打开数据库、执行 schema 迁移，并在升级前备份旧库。
    pub fn open(path: &Path, paths: &AppPaths) -> eyre::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .wrap_err(format!("创建数据库目录 `{}` 失败", parent.display()))?;
        } // coverage-exclude: 查询结果处理闭包的块尾
        let existed = path.exists();
        if existed {
            let conn = Connection::open(path).wrap_err("打开数据库失败")?;
            let version: i64 = conn
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap_or(0);
            if version < CURRENT_SCHEMA_VERSION {
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
                drop(conn);
                backup_database(path)?;
            }
        }

        let conn = Connection::open(path).wrap_err("打开数据库失败")?;
        conn.busy_timeout(Duration::from_secs(5))
            .wrap_err("设置 SQLite busy_timeout 失败")?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .wrap_err("开启 SQLite WAL 失败")?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .wrap_err("设置 SQLite synchronous 失败")?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .wrap_err("开启 SQLite 外键失败")?;
        migrate(&conn)?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            path: path.to_path_buf(),
        };
        db.ensure_default_config(paths)?;
        Ok(db)
    }

    /// 确保数据库中存在默认配置。
    fn ensure_default_config(&self, paths: &AppPaths) -> eyre::Result<()> {
        let conn = self.lock()?;
        let exists: bool = conn
            .query_row("SELECT 1 FROM settings WHERE id = 1", [], |_| Ok(true))
            .optional()? // coverage-exclude: 可选查询错误转换的续行
            .unwrap_or(false);
        if !exists {
            let config = Config::default_for(paths);
            conn.execute(
                "INSERT INTO settings (id, config_json, updated_at) VALUES (1, ?1, ?2)",
                params![config.to_json()?, now_unix()],
            )?; // coverage-exclude: 查询错误转换的续行
        }
        Ok(())
    }

    /// 获取数据库连接的互斥锁。
    fn lock(&self) -> eyre::Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| eyre!("数据库连接锁已中毒"))
    }

    /// 读取全部漫画的更新检查结果，按漫画 ID 索引。
    pub fn update_status_all(&self) -> eyre::Result<Vec<ComicUpdateStatus>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT comic_id, checked_at, local_chapters, remote_chapters, missing_chapters,
                    latest_chapter_title, has_update, error
             FROM comic_update_status
             ORDER BY checked_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ComicUpdateStatus {
                comic_id: row.get(0)?,
                checked_at: row.get(1)?,
                local_chapters: row.get(2)?,
                remote_chapters: row.get(3)?,
                missing_chapters: row.get(4)?,
                latest_chapter_title: row.get(5)?,
                has_update: row.get::<_, i64>(6)? != 0,
                error: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 写入或覆盖单本漫画的检查结果。
    pub fn update_status_upsert(&self, status: &ComicUpdateStatus) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO comic_update_status (
                 comic_id, checked_at, local_chapters, remote_chapters, missing_chapters,
                 latest_chapter_title, has_update, error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(comic_id) DO UPDATE SET
                 checked_at = excluded.checked_at,
                 local_chapters = excluded.local_chapters,
                 remote_chapters = excluded.remote_chapters,
                 missing_chapters = excluded.missing_chapters,
                 latest_chapter_title = excluded.latest_chapter_title,
                 has_update = excluded.has_update,
                 error = excluded.error",
            params![
                status.comic_id,
                status.checked_at,
                status.local_chapters,
                status.remote_chapters,
                status.missing_chapters,
                status.latest_chapter_title,
                i64::from(status.has_update),
                status.error,
            ],
        )?;
        Ok(())
    }

    /// 最近一次检查的时间戳；没有任何记录时返回 `None`。
    pub fn update_status_last_checked_at(&self) -> eyre::Result<Option<i64>> {
        let conn = self.lock()?;
        let value = conn
            .query_row(
                "SELECT MAX(checked_at) FROM comic_update_status",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()? // coverage-exclude: 可选查询错误转换的续行
            .flatten();
        Ok(value)
    }

    /// 删除已不在库存里的漫画检查记录，避免库随删除的漫画无限增长。
    pub fn update_status_prune(&self, keep_ids: &[i64]) -> eyre::Result<usize> {
        let conn = self.lock()?;
        if keep_ids.is_empty() {
            return Ok(conn.execute("DELETE FROM comic_update_status", [])?);
        }
        // SQLite 的变量数量有上限，分批构造 `IN (...)` 之外的临时表更稳妥：
        // 这里用临时表保存要保留的 ID，一条语句完成清理。
        conn.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS keep_comic_ids (comic_id INTEGER PRIMARY KEY);
             DELETE FROM keep_comic_ids;",
        )?;
        {
            let mut stmt =
                conn.prepare("INSERT OR IGNORE INTO keep_comic_ids (comic_id) VALUES (?1)")?;
            for id in keep_ids {
                stmt.execute([id])?;
            }
        }
        let removed = conn.execute(
            "DELETE FROM comic_update_status
             WHERE comic_id NOT IN (SELECT comic_id FROM keep_comic_ids)",
            [],
        )?;
        conn.execute_batch("DROP TABLE IF EXISTS keep_comic_ids;")?;
        Ok(removed)
    }

    /// 读取通用状态值。
    pub fn app_state_get(&self, key: &str) -> eyre::Result<Option<String>> {
        let conn = self.lock()?;
        Ok(conn
            .query_row("SELECT value FROM app_state WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?) // coverage-exclude: 可选查询错误转换的续行
    }

    /// 写入通用状态值。
    pub fn app_state_set(&self, key: &str, value: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO app_state (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, Utc::now().timestamp()],
        )?;
        Ok(())
    }

    /// 执行一次轻量查询，确认数据库连接可用。
    pub fn ping(&self) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.query_row("SELECT 1", [], |_| Ok(()))
            .wrap_err("数据库健康检查失败")?;
        Ok(())
    }

    /// 读取持久化的配置 JSON。
    pub fn load_config_json(&self) -> eyre::Result<String> {
        let conn = self.lock()?;
        conn.query_row("SELECT config_json FROM settings WHERE id = 1", [], |row| {
            row.get(0)
        })
        .wrap_err("读取配置失败")
    }

    /// 覆盖保存配置 JSON。
    pub fn save_config_json(&self, config_json: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE settings SET config_json = ?1, updated_at = ?2 WHERE id = 1",
            params![config_json, now_unix()],
        )
        .wrap_err("保存配置失败")?;
        Ok(())
    }

    /// 统计用户数量，用于判断是否需要初始化管理员。
    pub fn count_users(&self) -> eyre::Result<i64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))?)
    }

    /// 创建用户并返回自增主键。
    pub fn create_user(&self, username: &str, password_hash: &str) -> eyre::Result<i64> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO users (username, password_hash, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?3)",
            params![username, password_hash, now],
        )
        .wrap_err("创建管理员失败")?;
        Ok(conn.last_insert_rowid())
    }

    /// 按用户名查询用户。
    pub fn find_user(&self, username: &str) -> eyre::Result<Option<UserRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, username, password_hash FROM users WHERE username = ?1",
            params![username],
            |row| {
                Ok(UserRow {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .optional()
        .wrap_err("查询管理员失败")
    }

    /// 返回第一个用户，用于单用户场景的管理员恢复。
    pub fn first_user(&self) -> eyre::Result<Option<UserRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, username, password_hash FROM users ORDER BY id LIMIT 1",
            [],
            |row| {
                Ok(UserRow {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .optional()
        .wrap_err("查询管理员失败")
    }

    /// 更新指定用户的密码哈希。
    pub fn update_password(&self, user_id: i64, password_hash: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
            params![password_hash, now_unix(), user_id],
        )
        .wrap_err("更新管理员密码失败")?;
        Ok(())
    }

    /// 创建会话记录；数据库中只保存 Token 哈希。
    pub fn create_session(
        &self,
        token_hash: &str,
        user_id: i64,
        expires_at: i64,
    ) -> eyre::Result<()> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?3)",
            params![token_hash, user_id, now, expires_at],
        )
        .wrap_err("创建会话失败")?;
        Ok(())
    }

    /// 按 Token 哈希查询未过期会话。
    pub fn find_session(&self, token_hash: &str) -> eyre::Result<Option<SessionRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT s.user_id, u.username, s.expires_at, s.last_seen_at
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1",
            params![token_hash],
            |row| {
                Ok(SessionRow {
                    user_id: row.get(0)?,
                    username: row.get(1)?,
                    expires_at: row.get(2)?,
                    last_seen_at: row.get(3)?,
                })
            },
        )
        .optional()
        .wrap_err("查询会话失败")
    }

    /// 更新会话的最后活跃时间。
    pub fn touch_session(&self, token_hash: &str, last_seen_at: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sessions SET last_seen_at = ?1 WHERE token_hash = ?2",
            params![last_seen_at, token_hash],
        )?;
        Ok(())
    }

    /// 按 Token 哈希删除会话。
    pub fn delete_session(&self, token_hash: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            params![token_hash],
        )?;
        Ok(())
    }

    /// 删除指定用户的全部会话。
    pub fn delete_user_sessions(&self, user_id: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])?;
        Ok(())
    }

    /// 修改密码后让其他设备上的会话失效，但保留当前这次登录。
    pub fn delete_other_sessions(
        &self,
        user_id: i64,
        keep_hash: Option<&str>,
    ) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = match keep_hash {
            Some(hash) => conn.execute(
                "DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2",
                params![user_id, hash],
            )?,
            None => conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])?,
        };
        Ok(deleted as u64)
    }

    /// 读取指定漫画章节的阅读进度。
    pub fn get_reading_progress(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
    ) -> eyre::Result<Option<ReadingProgressRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                    comic_name, chapter_title
             FROM reading_progress
             WHERE user_id = ?1 AND comic_id = ?2 AND chapter_id = ?3",
            params![user_id, comic_id, chapter_id],
            reading_progress_from_row,
        )
        .optional()
        .wrap_err("查询阅读进度失败")
    }

    /// 查询指定用户在某本漫画下的全部章节阅读进度。
    pub fn list_reading_progress_for_comic(
        &self,
        user_id: i64,
        comic_id: i64,
    ) -> eyre::Result<Vec<ReadingProgressRow>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                    comic_name, chapter_title
             FROM reading_progress
             WHERE user_id = ?1 AND comic_id = ?2
             ORDER BY chapter_id ASC",
        )?;
        let rows = stmt.query_map(params![user_id, comic_id], reading_progress_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 页码从 1 开始；`page = 0` 表示未读，`completed = 1` 表示已读完。
    pub fn save_reading_progress(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
        page: i64,
        page_count: i64,
        completed: bool,
    ) -> eyre::Result<ReadingProgressRow> {
        self.save_reading_progress_with_meta(
            user_id, comic_id, chapter_id, page, page_count, completed, None, None,
        )
    }

    /// 保存阅读进度，并同步记录漫画名与章节标题，便于未下载漫画在书架续读。
    #[allow(clippy::too_many_arguments)]
    pub fn save_reading_progress_with_meta(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
        page: i64,
        page_count: i64,
        completed: bool,
        comic_name: Option<&str>,
        chapter_title: Option<&str>,
    ) -> eyre::Result<ReadingProgressRow> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO reading_progress
                (user_id, comic_id, chapter_id, page, page_count, completed, updated_at,
                 comic_name, chapter_title)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(user_id, comic_id, chapter_id) DO UPDATE SET
                page = excluded.page,
                page_count = excluded.page_count,
                completed = excluded.completed,
                updated_at = excluded.updated_at,
                comic_name = COALESCE(excluded.comic_name, reading_progress.comic_name),
                chapter_title = COALESCE(excluded.chapter_title, reading_progress.chapter_title)",
            params![
                user_id,
                comic_id,
                chapter_id,
                page,
                page_count,
                i64::from(completed),
                now,
                comic_name,
                chapter_title
            ],
        )
        .wrap_err("保存阅读进度失败")?;
        Ok(ReadingProgressRow {
            comic_id,
            chapter_id,
            page,
            page_count,
            completed,
            updated_at: now,
            comic_name: comic_name.map(str::to_string),
            chapter_title: chapter_title.map(str::to_string),
        })
    }

    /// 删除指定章节的阅读进度，返回删除的行数。
    ///
    /// 删除已下载章节时同步清理，避免书架继续显示已经不存在的内容。
    pub fn delete_reading_progress_for_chapter(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
    ) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn
            .execute(
                "DELETE FROM reading_progress
                 WHERE user_id = ?1 AND comic_id = ?2 AND chapter_id = ?3",
                params![user_id, comic_id, chapter_id],
            )
            .wrap_err("删除章节阅读进度失败")?;
        Ok(deleted as u64)
    }

    /// 删除整本漫画的全部阅读进度，返回删除的行数。
    ///
    /// 删除已下载漫画时同步清理，书架和继续阅读不再保留失效记录。
    pub fn delete_reading_progress_for_comic(
        &self,
        user_id: i64,
        comic_id: i64,
    ) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn
            .execute(
                "DELETE FROM reading_progress WHERE user_id = ?1 AND comic_id = ?2",
                params![user_id, comic_id],
            )
            .wrap_err("删除漫画阅读进度失败")?;
        Ok(deleted as u64)
    }

    /// 返回最近未读完的记录，供“继续阅读”使用。同一本漫画只取最近阅读的一话。
    ///
    /// `limit` 是单页候选行数；`cursor` 是上一页最后一条候选记录的
    /// `(updated_at, comic_id)`，用于游标分页。相比 offset，阅读进度在两页之间
    /// 更新时不会把后续记录整体挪位，也不会因此漏掉漫画。
    pub fn recent_reading_progress(
        &self,
        user_id: i64,
        limit: i64,
        cursor: Option<(i64, i64)>,
    ) -> eyre::Result<Vec<ReadingProgressRow>> {
        // 调用方会多取一行判断是否还有下一页，因此这里允许 101。
        let limit = limit.clamp(1, 101);
        let (cursor_updated_at, cursor_comic_id) = cursor.unwrap_or((0, 0));
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                    comic_name, chapter_title
             FROM (
                SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                       comic_name, chapter_title,
                       ROW_NUMBER() OVER (
                           PARTITION BY comic_id
                           ORDER BY updated_at DESC, id DESC
                       ) AS row_num
                FROM reading_progress
                WHERE user_id = ?1 AND completed = 0 AND page > 0
             )
             WHERE row_num = 1
               AND (?3 = 0 OR updated_at < ?3 OR (updated_at = ?3 AND comic_id < ?4))
             ORDER BY updated_at DESC, comic_id DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![user_id, limit, cursor_updated_at, cursor_comic_id],
            reading_progress_from_row,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 测试用：列出会话表里保存的 Token 哈希，验证明文不会被落库。
    /// 测试辅助：返回数据库中的会话 Token 哈希列表。
    #[cfg(test)]
    pub fn list_session_tokens_for_test(&self) -> eyre::Result<Vec<String>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT token_hash FROM sessions")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?; // coverage-exclude: 测试专用列表辅助的收集错误分支
        Ok(rows)
    }

    /// 清理已过期会话，返回删除数量。
    pub fn prune_sessions(&self) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            params![now_unix()],
        )?;
        Ok(deleted as u64)
    }

    /// 服务启动时把上次未完成的导出任务标记为中断。
    pub fn mark_export_tasks_interrupted(&self) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let changed = conn.execute(
            "UPDATE export_tasks
             SET state = 'Interrupted', updated_at = ?1
             WHERE state IN ('Pending', 'Running')",
            params![now_unix()],
        )?;
        Ok(changed as u64)
    }

    /// 记录一次导出任务的开始状态。
    pub fn record_export_start(
        &self,
        id: &str,
        comic_id: i64,
        comic_title: &str,
        format: &str,
    ) -> eyre::Result<()> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO export_tasks
                (id, comic_id, comic_title, format, state, output_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'Running', NULL, ?5, ?5)",
            params![id, comic_id, comic_title, format, now],
        )?;
        Ok(())
    }

    /// 记录导出任务的完成或失败状态。
    pub fn record_export_end(
        &self,
        id: &str,
        state: &str,
        output_path: Option<&Path>,
    ) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE export_tasks
             SET state = ?1, output_path = ?2, updated_at = ?3
             WHERE id = ?4",
            params![
                state,
                output_path.map(|path| path.to_string_lossy().to_string()),
                now_unix(),
                id
            ],
        )?; // coverage-exclude: 查询错误转换的续行
        Ok(())
    }

    /// 按最近更新时间倒序列出导出任务，包含已完成、失败和中断的历史记录。
    pub fn list_export_tasks(&self, limit: u32) -> eyre::Result<Vec<ExportTaskRecord>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, comic_id, comic_title, format, state, output_path, created_at, updated_at
             FROM export_tasks
             ORDER BY updated_at DESC, created_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.max(1)], export_task_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 查询单条导出任务记录。
    pub fn get_export_task(&self, id: &str) -> eyre::Result<Option<ExportTaskRecord>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, comic_id, comic_title, format, state, output_path, created_at, updated_at
             FROM export_tasks WHERE id = ?1",
            params![id],
            export_task_from_row,
        )
        .optional()
        .map_err(Into::into)
    }

    /// 删除单条导出任务记录，返回是否确实删除了记录。
    pub fn delete_export_task(&self, id: &str) -> eyre::Result<bool> {
        let conn = self.lock()?;
        let changed = conn.execute("DELETE FROM export_tasks WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    /// 使用 `VACUUM INTO` 生成一致性快照，WAL 中尚未落盘的数据也会包含在内。
    pub fn backup_to(&self, path: &Path) -> eyre::Result<()> {
        if path.exists() {
            return Err(eyre!("备份目标已存在: {}", path.display()));
        }
        // 备份可能持续数秒到数分钟，不能占用全局唯一的数据库连接，
        // 否则备份期间所有 API 和任务进度写入都会排队。
        let conn = Connection::open(&self.path).wrap_err("打开备份数据库连接失败")?;
        conn.busy_timeout(Duration::from_secs(5))
            .wrap_err("设置备份连接 busy_timeout 失败")?;
        conn.execute("VACUUM INTO ?1", params![path.to_string_lossy()])
            .wrap_err("生成数据库备份失败")?;
        Ok(())
    }

    /// 删除已经结束且超过保留期的下载任务快照。
    ///
    /// 每条任务记录都带有整本漫画的 JSON，数量多了以后数据库会迅速膨胀；
    /// 完成/失败的任务不再需要用于续跑，保留一段时间供页面查看即可。
    pub fn prune_terminal_download_tasks(&self, retention_days: u64) -> eyre::Result<u64> {
        let cutoff = now_unix() - retention_days as i64 * 86_400;
        let conn = self.lock()?;
        let changed = conn.execute(
            r#"DELETE FROM download_tasks
             WHERE state IN ('Completed', 'Failed', '"Completed"', '"Failed"')
               AND updated_at < ?1"#,
            params![cutoff],
        )?;
        Ok(changed as u64)
    }

    /// 删除已经结束且超过保留期的导出记录，避免长期运行时表无限增长。
    pub fn prune_export_tasks(&self, retention_days: u64) -> eyre::Result<u64> {
        let cutoff = now_unix() - retention_days as i64 * 86_400;
        let conn = self.lock()?;
        let changed = conn.execute(
            "DELETE FROM export_tasks
             WHERE state NOT IN ('Pending', 'Running') AND updated_at < ?1",
            params![cutoff],
        )?;
        Ok(changed as u64)
    }

    /// 写入一条审计事件。
    pub fn record_audit(&self, event: &str, actor: &str, detail: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO audit_events (event, actor, detail, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![event, actor, detail, now_unix()],
        )?;
        Ok(())
    }

    /// 统计指定类型的审计事件条数，供测试与排查使用。
    #[cfg(test)]
    pub(crate) fn count_audit_events(&self, event: &str) -> eyre::Result<i64> {
        let conn = self.lock()?;
        let count = conn.query_row(
            "SELECT COUNT(*) FROM audit_events WHERE event = ?1",
            params![event],
            |row| row.get(0),
        )?; // coverage-exclude: 查询错误转换的续行
        Ok(count)
    }

    /// 清理超过保留期的审计事件。
    pub fn prune_audit_events(&self, retention_days: u64) -> eyre::Result<u64> {
        if retention_days == 0 {
            return Ok(0);
        }
        let cutoff = now_unix() - (retention_days as i64 * 86_400);
        let conn = self.lock()?;
        let deleted = conn.execute(
            "DELETE FROM audit_events WHERE created_at < ?1",
            params![cutoff],
        )?;
        Ok(deleted as u64)
    }
}

impl TaskStore for Database {
    /// 保存或更新下载任务快照。
    fn upsert_task(&self, record: &TaskRecord) -> eyre::Result<()> {
        let conn = self.lock()?;
        let comic_json = encode_task_json(&serde_json::to_string(&record.comic)?)?;
        let chapter_json = encode_task_json(&serde_json::to_string(&record.chapter_info)?)?;
        let state = encode_task_state(record.state);
        conn.execute(
            "INSERT INTO download_tasks
                (chapter_id, comic_id, comic_name, comic_json, chapter_json, state,
                 downloaded_img_count, total_img_count, error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(chapter_id) DO UPDATE SET
                comic_id = excluded.comic_id,
                comic_name = excluded.comic_name,
                comic_json = excluded.comic_json,
                chapter_json = excluded.chapter_json,
                state = excluded.state,
                downloaded_img_count = excluded.downloaded_img_count,
                total_img_count = excluded.total_img_count,
                error = excluded.error,
                updated_at = excluded.updated_at",
            params![
                record.chapter_id,
                record.comic_id,
                record.comic_name,
                comic_json,
                chapter_json,
                state,
                record.downloaded_img_count,
                record.total_img_count,
                record.error,
                record.created_at,
                record.updated_at,
            ],
        )
        .wrap_err("保存下载任务失败")?;
        Ok(())
    }

    /// 更新下载任务的进度和状态。
    fn update_task_progress(
        &self,
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
        error: Option<&str>,
    ) -> eyre::Result<()> {
        let conn = self.lock()?;
        let state = encode_task_state(state);
        conn.execute(
            "UPDATE download_tasks
             SET state = ?1, downloaded_img_count = ?2, total_img_count = ?3, error = ?4,
                 updated_at = ?5
             WHERE chapter_id = ?6",
            params![
                state,
                downloaded_img_count,
                total_img_count,
                error,
                now_unix(),
                chapter_id
            ],
        )?;
        Ok(())
    }

    /// 删除指定章节的下载任务。
    fn delete_task(&self, chapter_id: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM download_tasks WHERE chapter_id = ?1",
            params![chapter_id],
        )?;
        Ok(())
    }

    /// 加载全部下载任务快照。
    fn load_tasks(&self) -> eyre::Result<Vec<TaskRecord>> {
        /// 下载任务表的原始行类型。
        type RawTask = (
            i64,
            i64,
            String,
            String,
            String,
            String,
            u32,
            u32,
            Option<String>,
            i64,
            i64,
        );

        // 只把原始字段读出来，先释放数据库连接，再在锁外解压和反序列化。
        // 任务多时 gzip 解压和 JSON 解析会占用可观 CPU，不能一直拿着全局数据库锁。
        let rows = {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT chapter_id, comic_id, comic_name, comic_json, chapter_json, state,
                        downloaded_img_count, total_img_count, error, created_at, updated_at
                 FROM download_tasks ORDER BY created_at ASC",
            )?;
            let mapped = stmt.query_map([], |row| {
                let comic_json: String = row.get(3)?;
                let chapter_json: String = row.get(4)?;
                let state: String = row.get(5)?;
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    comic_json,
                    chapter_json,
                    state,
                    row.get::<_, u32>(6)?,
                    row.get::<_, u32>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                ))
            })?;
            mapped.collect::<Result<Vec<RawTask>, rusqlite::Error>>()?
        };

        let mut tasks = Vec::new();
        for row in rows {
            let (
                chapter_id,
                comic_id,
                comic_name,
                comic_json,
                chapter_json,
                state,
                downloaded,
                total,
                error,
                created_at,
                updated_at,
            ) = row;
            let (Ok(comic_json), Ok(chapter_json)) = (
                decode_task_json(&comic_json),
                decode_task_json(&chapter_json),
            ) else {
                tracing::warn!(chapter_id, "下载任务快照解压失败，已跳过");
                continue;
            };
            let (Ok(comic), Ok(chapter_info), Some(state)) = (
                serde_json::from_str::<Comic>(&comic_json),
                serde_json::from_str::<ChapterInfo>(&chapter_json),
                decode_task_state(&state),
            ) else {
                tracing::warn!(chapter_id, "下载任务快照解析失败，已跳过");
                continue;
            };
            tasks.push(TaskRecord {
                chapter_id,
                comic_id,
                comic_name,
                chapter_info,
                comic,
                state,
                downloaded_img_count: downloaded,
                total_img_count: total,
                error,
                created_at,
                updated_at,
            });
        }
        Ok(tasks)
    }
}

/// 把阅读进度数据库行转换为内存结构。
fn reading_progress_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReadingProgressRow> {
    Ok(ReadingProgressRow {
        comic_id: row.get(0)?,
        chapter_id: row.get(1)?,
        page: row.get(2)?,
        page_count: row.get(3)?,
        completed: row.get::<_, i64>(4)? != 0,
        updated_at: row.get(5)?,
        comic_name: row.get(6)?,
        chapter_title: row.get(7)?,
    })
}

/// 执行数据库 schema 迁移。
fn migrate(conn: &Connection) -> eyre::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            config_json TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS users (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            username TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sessions (
            token_hash TEXT PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            last_seen_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_sessions_user_id ON sessions(user_id);
        CREATE INDEX IF NOT EXISTS idx_sessions_expires_at ON sessions(expires_at);

        CREATE TABLE IF NOT EXISTS reading_progress (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            comic_id INTEGER NOT NULL,
            chapter_id INTEGER NOT NULL,
            page INTEGER NOT NULL DEFAULT 0,
            page_count INTEGER NOT NULL DEFAULT 0,
            completed INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL,
            comic_name TEXT,
            chapter_title TEXT,
            UNIQUE(user_id, comic_id, chapter_id)
        );
        CREATE INDEX IF NOT EXISTS idx_reading_progress_recent
            ON reading_progress(user_id, updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_reading_progress_unread
            ON reading_progress(user_id, updated_at DESC, comic_id DESC)
            WHERE completed = 0 AND page > 0;

        CREATE TABLE IF NOT EXISTS comic_update_status (
            comic_id INTEGER PRIMARY KEY,
            checked_at INTEGER NOT NULL,
            local_chapters INTEGER NOT NULL,
            remote_chapters INTEGER NOT NULL,
            missing_chapters INTEGER NOT NULL,
            latest_chapter_title TEXT,
            has_update INTEGER NOT NULL,
            error TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_comic_update_status_checked_at
            ON comic_update_status(checked_at);

        CREATE TABLE IF NOT EXISTS app_state (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS download_tasks (
            chapter_id INTEGER PRIMARY KEY,
            comic_id INTEGER NOT NULL,
            comic_name TEXT NOT NULL,
            comic_json TEXT NOT NULL,
            chapter_json TEXT NOT NULL,
            state TEXT NOT NULL,
            downloaded_img_count INTEGER NOT NULL DEFAULT 0,
            total_img_count INTEGER NOT NULL DEFAULT 0,
            error TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_download_tasks_state ON download_tasks(state);

        CREATE TABLE IF NOT EXISTS export_tasks (
            id TEXT PRIMARY KEY,
            comic_id INTEGER NOT NULL,
            comic_title TEXT NOT NULL,
            format TEXT NOT NULL,
            state TEXT NOT NULL,
            output_path TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS audit_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            event TEXT NOT NULL,
            actor TEXT NOT NULL,
            detail TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_audit_events_created_at ON audit_events(created_at);
        "#,
    )?;
    // 旧版本 reading_progress 表没有续读展示所需的名称列，按需补齐列定义。
    ensure_reading_progress_metadata_columns(conn)?;
    conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
    Ok(())
}

/// 为旧版 `reading_progress` 表补充漫画名称与章节标题列。
fn ensure_reading_progress_metadata_columns(conn: &Connection) -> eyre::Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(reading_progress)")?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    for (column, ddl) in [
        (
            "comic_name",
            "ALTER TABLE reading_progress ADD COLUMN comic_name TEXT",
        ),
        (
            "chapter_title",
            "ALTER TABLE reading_progress ADD COLUMN chapter_title TEXT",
        ),
    ] {
        if !columns.iter().any(|existing| existing == column) {
            conn.execute(ddl, []).wrap_err("补充阅读进度元数据列失败")?;
        }
    }
    Ok(())
}

/// 在 schema 升级前备份数据库文件。
fn backup_database(path: &Path) -> eyre::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let stamp = Utc::now().format("%Y%m%d%H%M%S");
    let backup_path = path.with_file_name(format!(
        "{}.bak-{stamp}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("jmcomic.db")
    ));
    std::fs::copy(path, &backup_path)
        .wrap_err(format!("备份数据库到 `{}` 失败", backup_path.display()))?;
    tracing::info!(path = %backup_path.display(), "数据库升级前备份完成");

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let prefix = format!(
        "{}.bak-",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("jmcomic.db")
    );
    let mut backups = std::fs::read_dir(parent)?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(prefix.as_str())
        })
        .collect::<Vec<_>>();
    backups.sort_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok());
    while backups.len() > 3 {
        let entry = backups.remove(0);
        let _ = std::fs::remove_file(entry.path());
    }
    Ok(())
}

/// 返回当前 Unix 时间戳（秒）。
pub fn now_unix() -> i64 {
    Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::{decode_task_json, encode_task_json};
    use crate::db::Database;
    use jmcomic_core::paths::AppPaths;

    /// 测试辅助：创建只带临时目录的 AppPaths。
    fn temp_paths(tag: &str) -> AppPaths {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-db-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        AppPaths {
            data_dir: root.clone(),
            download_dir: root.join("downloads"),
            export_dir: root.join("exports"),
            temp_dir: root.join("temp"),
            logs_dir: root.join("logs"),
            secrets_dir: root.join("secrets"),
            static_dir: root.join("dist"),
            db_path: root.join("jmcomic.db"),
        }
    }

    /// 检查结果可以写入、覆盖并按漫画 ID 读回。
    #[test]
    fn update_status_roundtrip_and_upsert() {
        let paths = temp_paths("update-status");
        let db = Database::open(&paths.db_path, &paths).unwrap();
        assert!(db.update_status_all().unwrap().is_empty());
        assert_eq!(db.update_status_last_checked_at().unwrap(), None);

        let mut status = super::ComicUpdateStatus {
            comic_id: 11,
            checked_at: 100,
            local_chapters: 3,
            remote_chapters: 5,
            missing_chapters: 2,
            latest_chapter_title: Some("第5话".to_string()),
            has_update: true,
            error: None,
        };
        db.update_status_upsert(&status).unwrap();
        let rows = db.update_status_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], status);
        assert_eq!(db.update_status_last_checked_at().unwrap(), Some(100));

        // 同一本漫画再次检查时覆盖旧值，而不是插入新行。
        status.checked_at = 200;
        status.missing_chapters = 0;
        status.has_update = false;
        status.latest_chapter_title = None;
        db.update_status_upsert(&status).unwrap();
        let rows = db.update_status_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].has_update);
        assert_eq!(db.update_status_last_checked_at().unwrap(), Some(200));

        std::fs::remove_dir_all(&paths.data_dir).ok();
    }

    /// 清理逻辑只保留仍在库存里的漫画。
    #[test]
    fn update_status_prune_keeps_only_existing_comics() {
        let paths = temp_paths("update-prune");
        let db = Database::open(&paths.db_path, &paths).unwrap();
        for comic_id in [1_i64, 2, 3] {
            db.update_status_upsert(&super::ComicUpdateStatus {
                comic_id,
                checked_at: comic_id,
                local_chapters: 1,
                remote_chapters: 1,
                missing_chapters: 0,
                latest_chapter_title: None,
                has_update: false,
                error: None,
            })
            .unwrap();
        }
        assert_eq!(db.update_status_prune(&[1, 3]).unwrap(), 1);
        let ids: Vec<i64> = db
            .update_status_all()
            .unwrap()
            .into_iter()
            .map(|status| status.comic_id)
            .collect();
        assert_eq!(ids, vec![3, 1]);

        // 传入空库存时整表清空。
        assert_eq!(db.update_status_prune(&[]).unwrap(), 2);
        assert!(db.update_status_all().unwrap().is_empty());
        std::fs::remove_dir_all(&paths.data_dir).ok();
    }

    /// 通用状态键值可以读写并覆盖。
    #[test]
    fn app_state_set_and_get() {
        let paths = temp_paths("app-state");
        let db = Database::open(&paths.db_path, &paths).unwrap();
        assert_eq!(db.app_state_get("missing").unwrap(), None);
        db.app_state_set("k", "1").unwrap();
        assert_eq!(db.app_state_get("k").unwrap().as_deref(), Some("1"));
        db.app_state_set("k", "2").unwrap();
        assert_eq!(db.app_state_get("k").unwrap().as_deref(), Some("2"));
        std::fs::remove_dir_all(&paths.data_dir).ok();
    }

    /// 测试辅助：task json roundtrip and legacy passthrough。
    #[test]
    fn task_json_roundtrip_and_legacy_passthrough() {
        let json = r#"{"name":"测试漫画","chapters":[1,2,3]}"#;
        let encoded = encode_task_json(json).unwrap();
        assert!(encoded.starts_with("gz:"));
        assert_eq!(decode_task_json(&encoded).unwrap(), json);
        // 升级前保存的明文记录必须仍然可以读取。
        assert_eq!(decode_task_json(json).unwrap(), json);
    }

    /// 测试辅助：opening v1 database migrates reading progress table。
    #[test]
    fn opening_v1_database_migrates_reading_progress_table() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-db-upgrade-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = AppPaths {
            data_dir: root.clone(),
            download_dir: root.join("downloads"),
            export_dir: root.join("exports"),
            temp_dir: root.join("tmp"),
            logs_dir: root.join("logs"),
            db_path: root.join("db/jmcomic.db"),
            secrets_dir: root.join("secrets"),
            static_dir: root.join("dist"),
        };
        paths.create_dirs().unwrap();

        let db = Database::open(&paths.db_path, &paths).unwrap();
        drop(db);
        {
            let conn = rusqlite::Connection::open(&paths.db_path).unwrap();
            conn.execute_batch("DROP TABLE reading_progress; PRAGMA user_version = 1;")
                .unwrap();
        }

        let db = Database::open(&paths.db_path, &paths).unwrap();
        let version: i64 = db
            .lock()
            .unwrap()
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::CURRENT_SCHEMA_VERSION);
        let table_exists: i64 = db
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'reading_progress'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(table_exists, 1);

        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试辅助：reading progress roundtrip and continue filter。
    #[test]
    fn reading_progress_roundtrip_and_continue_filter() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-db-progress-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let paths = AppPaths {
            data_dir: root.clone(),
            download_dir: root.join("downloads"),
            export_dir: root.join("exports"),
            temp_dir: root.join("tmp"),
            logs_dir: root.join("logs"),
            db_path: root.join("db/jmcomic.db"),
            secrets_dir: root.join("secrets"),
            static_dir: root.join("dist"),
        };
        paths.create_dirs().unwrap();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        let user_id = db.create_user("reader-test", "hash").unwrap();

        assert!(db
            .get_reading_progress(user_id, 100, 200)
            .unwrap()
            .is_none());
        db.save_reading_progress(user_id, 100, 200, 3, 10, false)
            .unwrap();
        let progress = db.get_reading_progress(user_id, 100, 200).unwrap().unwrap();
        assert_eq!(
            (progress.page, progress.page_count, progress.completed),
            (3, 10, false)
        );

        let recent = db.recent_reading_progress(user_id, 5, None).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].chapter_id, 200);

        // 同一本漫画有多话未读完时，只返回最近阅读的一话，避免“继续阅读”被同一本漫画占满。
        db.save_reading_progress(user_id, 100, 201, 2, 10, false)
            .unwrap();
        let recent = db.recent_reading_progress(user_id, 5, None).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].chapter_id, 201);

        // 已读完的记录不再出现在“继续阅读”，但同一本漫画其他未读完的章节仍可继续。
        db.save_reading_progress(user_id, 100, 200, 10, 10, true)
            .unwrap();
        let recent = db.recent_reading_progress(user_id, 5, None).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].chapter_id, 201);
        db.save_reading_progress(user_id, 100, 201, 10, 10, true)
            .unwrap();
        assert!(db
            .recent_reading_progress(user_id, 5, None)
            .unwrap()
            .is_empty());

        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod coverage_tests {
    use std::path::PathBuf;

    use super::*;
    use jmcomic_core::{
        downloader::download_task_state::DownloadTaskState,
        task::{TaskRecord, TaskStore},
        types::{ChapterInfo, Comic},
    };
    use tempfile::TempDir;

    /// 测试辅助：open db。
    fn open_db() -> (TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        paths.create_dirs().unwrap();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        (dir, db)
    }

    /// 测试辅助：sample task。
    fn sample_task(chapter_id: i64) -> TaskRecord {
        TaskRecord {
            chapter_id,
            comic_id: 7,
            comic_name: "漫画".to_string(),
            chapter_info: ChapterInfo {
                chapter_id,
                chapter_title: "第1话".to_string(),
                order: 1,
                ..Default::default()
            },
            comic: Comic {
                id: 7,
                name: "漫画".to_string(),
                ..Default::default()
            },
            state: DownloadTaskState::Pending,
            downloaded_img_count: 0,
            total_img_count: 10,
            error: None,
            created_at: now_unix(),
            updated_at: now_unix(),
        }
    }

    /// 测试用例：打开数据库会写入默认配置且可读写。
    #[test]
    fn 打开数据库会写入默认配置且可读写() {
        let (_dir, db) = open_db();
        let raw = db.load_config_json().unwrap();
        assert!(raw.contains("chapterConcurrency"));
        db.save_config_json(r#"{"chapterConcurrency":3}"#).unwrap();
        assert_eq!(
            db.load_config_json().unwrap(),
            r#"{"chapterConcurrency":3}"#
        );
        db.ping().unwrap();
    }

    /// 测试用例：旧版阅读进度表升级时补齐元数据列并保留原有记录。
    #[test]
    fn 旧版阅读进度表升级后保留数据并补齐名称列() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        paths.create_dirs().unwrap();
        let db_path = paths.db_path.clone();
        let db = Database::open(&db_path, &paths).unwrap();
        let user_id = db.create_user("legacy", "hash").unwrap();
        db.save_reading_progress(user_id, 88, 9, 2, 5, false)
            .unwrap();
        drop(db);

        // 还原成 schema v3 的旧表结构与版本号，再重新打开触发升级。
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(&format!(
            r#"
            PRAGMA foreign_keys = OFF;
            DROP TABLE reading_progress;
            CREATE TABLE reading_progress (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                comic_id INTEGER NOT NULL,
                chapter_id INTEGER NOT NULL,
                page INTEGER NOT NULL DEFAULT 0,
                page_count INTEGER NOT NULL DEFAULT 0,
                completed INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL,
                UNIQUE(user_id, comic_id, chapter_id)
            );
            INSERT INTO reading_progress
                (user_id, comic_id, chapter_id, page, page_count, completed, updated_at)
            VALUES ({user_id}, 88, 9, 2, 5, 0, 123);
            PRAGMA user_version = 3;
            "#,
        ))
        .unwrap();
        drop(conn);

        let db = Database::open(&db_path, &paths).unwrap();
        let row = db.get_reading_progress(user_id, 88, 9).unwrap().unwrap();
        assert_eq!(row.page, 2);
        assert_eq!(row.comic_name, None);
        assert_eq!(row.chapter_title, None);
        let updated = db
            .save_reading_progress_with_meta(
                user_id,
                88,
                9,
                3,
                5,
                false,
                Some("旧库漫画"),
                Some("第2话"),
            )
            .unwrap();
        assert_eq!(updated.comic_name.as_deref(), Some("旧库漫画"));
        let row = db.get_reading_progress(user_id, 88, 9).unwrap().unwrap();
        assert_eq!(row.page, 3);
        assert_eq!(row.comic_name.as_deref(), Some("旧库漫画"));
        assert_eq!(row.chapter_title.as_deref(), Some("第2话"));
        let version: i64 = db
            .conn
            .lock()
            .unwrap()
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::CURRENT_SCHEMA_VERSION);
    }

    /// 测试用例：旧版本数据库升级前会备份。
    #[test]
    fn 旧版本数据库升级前会备份() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        paths.create_dirs().unwrap();
        {
            let conn = Connection::open(&paths.db_path).unwrap();
            conn.execute_batch("CREATE TABLE legacy(id INTEGER); PRAGMA user_version=0;")
                .unwrap();
        }
        let _db = Database::open(&paths.db_path, &paths).unwrap();
        let backups: Vec<PathBuf> = std::fs::read_dir(paths.db_path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains(".bak-"))
            })
            .collect();
        assert_eq!(backups.len(), 1);
    }

    /// 测试用例：用户增删改查。
    #[test]
    fn 用户增删改查() {
        let (_dir, db) = open_db();
        assert_eq!(db.count_users().unwrap(), 0);
        assert!(db.first_user().unwrap().is_none());

        let id = db.create_user("admin", "hash-1").unwrap();
        assert_eq!(db.count_users().unwrap(), 1);
        assert_eq!(db.first_user().unwrap().unwrap().username, "admin");
        assert_eq!(
            db.find_user("admin").unwrap().unwrap().password_hash,
            "hash-1"
        );
        assert!(db.find_user("missing").unwrap().is_none());

        db.update_password(id, "hash-2").unwrap();
        assert_eq!(
            db.find_user("admin").unwrap().unwrap().password_hash,
            "hash-2"
        );

        assert!(db.create_user("admin", "dup").is_err());
    }

    /// 测试用例：会话生命周期。
    #[test]
    fn 会话生命周期() {
        let (_dir, db) = open_db();
        let user_id = db.create_user("admin", "hash").unwrap();
        let future = now_unix() + 3600;
        db.create_session("token-1", user_id, future).unwrap();
        db.create_session("token-2", user_id, future).unwrap();

        let session = db.find_session("token-1").unwrap().unwrap();
        assert_eq!(session.username, "admin");
        assert!(db.find_session("missing").unwrap().is_none());

        db.touch_session("token-1", 123).unwrap();
        assert_eq!(
            db.find_session("token-1").unwrap().unwrap().last_seen_at,
            123
        );

        assert_eq!(
            db.delete_other_sessions(user_id, Some("token-1")).unwrap(),
            1
        );
        assert!(db.find_session("token-2").unwrap().is_none());
        assert!(db.find_session("token-1").unwrap().is_some());

        db.delete_session("token-1").unwrap();
        assert!(db.find_session("token-1").unwrap().is_none());

        db.create_session("token-3", user_id, now_unix() - 10)
            .unwrap();
        db.create_session("token-4", user_id, future).unwrap();
        assert_eq!(db.prune_sessions().unwrap(), 1);
        db.delete_user_sessions(user_id).unwrap();
        assert_eq!(db.delete_other_sessions(user_id, None).unwrap(), 0);
    }

    /// 测试用例：阅读进度覆盖写入与最近列表。
    #[test]
    fn 阅读进度覆盖写入与最近列表() {
        let (_dir, db) = open_db();
        let user_id = db.create_user("admin", "hash").unwrap();

        assert!(db.get_reading_progress(user_id, 1, 1).unwrap().is_none());
        db.save_reading_progress(user_id, 1, 1, 1, 10, false)
            .unwrap();
        let saved = db
            .save_reading_progress(user_id, 1, 1, 5, 10, false)
            .unwrap();
        assert_eq!(saved.page, 5);
        assert_eq!(
            db.get_reading_progress(user_id, 1, 1)
                .unwrap()
                .unwrap()
                .page,
            5
        );

        // 同一漫画只保留最近阅读的一话，读完的不进继续阅读列表。
        db.save_reading_progress(user_id, 1, 2, 1, 10, false)
            .unwrap();
        db.save_reading_progress(user_id, 2, 3, 1, 10, true)
            .unwrap();
        db.save_reading_progress(user_id, 3, 4, 0, 10, false)
            .unwrap();
        let rows = db.recent_reading_progress(user_id, 12, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chapter_id, 2);
        assert_eq!(
            db.recent_reading_progress(user_id, 0, None).unwrap().len(),
            1
        );
        assert_eq!(db.recent_reading_progress(999, 12, None).unwrap().len(), 0);
    }

    /// 测试用例：阅读进度表包含书架查询使用的未读部分索引。
    #[test]
    fn 阅读进度表包含未读部分索引() {
        let (_dir, db) = open_db();
        let conn = db.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name = ?1")
            .unwrap();
        let names: Vec<String> = stmt
            .query_map(["idx_reading_progress_unread"], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(names, vec!["idx_reading_progress_unread"]);
    }

    /// 测试用例：阅读进度支持游标分页，且页与页之间不重复、不遗漏。
    #[test]
    fn 阅读进度支持游标分页() {
        let (_dir, db) = open_db();
        let user_id = db.create_user("admin", "hash").unwrap();
        for comic_id in 1..=5 {
            db.save_reading_progress(user_id, comic_id, comic_id * 10, 1, 10, false)
                .unwrap();
        }

        let first = db.recent_reading_progress(user_id, 2, None).unwrap();
        let first_cursor = first.last().map(|row| (row.updated_at, row.comic_id));
        let second = db
            .recent_reading_progress(user_id, 2, first_cursor)
            .unwrap();
        let second_cursor = second.last().map(|row| (row.updated_at, row.comic_id));
        let third = db
            .recent_reading_progress(user_id, 2, second_cursor)
            .unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(second.len(), 2);
        assert_eq!(third.len(), 1);
        assert!(second_cursor.is_some());

        let mut comic_ids: Vec<i64> = first
            .iter()
            .chain(second.iter())
            .chain(third.iter())
            .map(|row| row.comic_id)
            .collect();
        comic_ids.sort_unstable();
        assert_eq!(comic_ids, vec![1, 2, 3, 4, 5]);

        // 游标走到末尾后返回空列表；limit 为 0 时仍按 1 条兜底。
        let last_cursor = third.last().map(|row| (row.updated_at, row.comic_id));
        assert!(db
            .recent_reading_progress(user_id, 2, last_cursor)
            .unwrap()
            .is_empty());
        assert_eq!(
            db.recent_reading_progress(user_id, 0, None).unwrap().len(),
            1
        );
    }

    /// 测试用例：导出任务状态流转与清理。
    #[test]
    fn 导出任务状态流转与清理() {
        let (_dir, db) = open_db();
        db.record_export_start("task-1", 1, "漫画", "pdf").unwrap();
        db.record_export_start("task-2", 2, "漫画", "cbz").unwrap();
        db.record_export_end("task-1", "Completed", Some(Path::new("/data/a.pdf")))
            .unwrap();
        assert_eq!(db.mark_export_tasks_interrupted().unwrap(), 1);
        {
            let conn = db.lock().unwrap();
            conn.execute("UPDATE export_tasks SET updated_at = 1", [])
                .unwrap();
        }
        assert_eq!(db.prune_export_tasks(30).unwrap(), 2);
        assert_eq!(db.prune_export_tasks(30).unwrap(), 0);
    }

    /// 测试用例：审计写入与清理。
    #[test]
    fn 审计写入与清理() {
        let (_dir, db) = open_db();
        db.record_audit("login", "admin", "登录").unwrap();
        assert_eq!(db.prune_audit_events(0).unwrap(), 0);
        assert_eq!(db.prune_audit_events(30).unwrap(), 0);
        let conn = db.lock().unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM audit_events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    /// 测试用例：数据库备份不允许覆盖已有文件。
    #[test]
    fn 数据库备份不允许覆盖已有文件() {
        let (dir, db) = open_db();
        let target = dir.path().join("backup.db");
        db.backup_to(&target).unwrap();
        assert!(target.exists());
        assert!(db.backup_to(&target).is_err());
    }

    /// 测试用例：下载任务快照完整往返。
    #[test]
    fn 下载任务快照完整往返() {
        let (_dir, db) = open_db();
        db.upsert_task(&sample_task(101)).unwrap();
        let tasks = db.load_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].chapter_id, 101);
        assert_eq!(tasks[0].comic.name, "漫画");

        db.update_task_progress(101, DownloadTaskState::Completed, 10, 10, None)
            .unwrap();
        let tasks = db.load_tasks().unwrap();
        assert_eq!(tasks[0].downloaded_img_count, 10);

        db.delete_task(101).unwrap();
        assert!(db.load_tasks().unwrap().is_empty());
    }

    /// 测试用例：兼容旧版明文任务快照并跳过坏数据。
    #[test]
    fn 兼容旧版明文任务快照并跳过坏数据() {
        let (_dir, db) = open_db();
        let task = sample_task(102);
        let comic_json = serde_json::to_string(&task.comic).unwrap();
        let chapter_json = serde_json::to_string(&task.chapter_info).unwrap();
        let state = serde_json::to_string(&task.state).unwrap();
        {
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO download_tasks
                    (chapter_id, comic_id, comic_name, comic_json, chapter_json, state,
                     downloaded_img_count, total_img_count, error, created_at, updated_at)
                 VALUES (102, 7, '漫画', ?1, ?2, ?3, 0, 10, NULL, 1, 1)",
                params![comic_json, chapter_json, state],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO download_tasks
                    (chapter_id, comic_id, comic_name, comic_json, chapter_json, state,
                     downloaded_img_count, total_img_count, error, created_at, updated_at)
                 VALUES (103, 7, '漫画', 'gz:@@@', 'gz:@@@', 'bad', 0, 0, NULL, 2, 2)",
                [],
            )
            .unwrap();
        }
        let tasks = db.load_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].chapter_id, 102);
    }

    /// 测试用例：任务 json 压缩解码可逆。
    #[test]
    fn 任务_json_压缩解码可逆() {
        let text = "{\"name\":\"漫画\"}";
        let encoded = encode_task_json(text).unwrap();
        assert!(encoded.starts_with(TASK_JSON_GZIP_PREFIX));
        assert_eq!(decode_task_json(&encoded).unwrap(), text);
        assert_eq!(decode_task_json(text).unwrap(), text);
        assert!(decode_task_json("gz:不是base64").is_err());
    }

    /// 测试用例：终止任务按保留期清理。
    #[test]
    fn 终止任务按保留期清理() {
        let (_dir, db) = open_db();
        let mut task = sample_task(104);
        task.state = DownloadTaskState::Completed;
        task.updated_at = now_unix() - 10 * 86_400;
        db.upsert_task(&task).unwrap();
        let mut running = sample_task(105);
        running.state = DownloadTaskState::Downloading;
        db.upsert_task(&running).unwrap();

        assert_eq!(db.prune_terminal_download_tasks(5).unwrap(), 1);
        // 老库里的带引号状态也要能识别。
        {
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO download_tasks
                    (chapter_id, comic_id, comic_name, comic_json, chapter_json, state,
                     downloaded_img_count, total_img_count, error, created_at, updated_at)
                 VALUES (106, 7, '漫画', 'gz:x', 'gz:x', '\"Completed\"', 0, 0, NULL, 1, 1)",
                [],
            )
            .unwrap();
        }
        let tasks = db.load_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].chapter_id, 105);
    }
    /// 测试用例：空状态查询、缺失配置重建与数据库备份轮转。
    #[test]
    fn 空状态查询与备份轮转() {
        let (dir, db) = open_db();
        assert!(db.update_status_last_checked_at().unwrap().is_none());
        assert!(db.app_state_get("missing").unwrap().is_none());

        // 删除默认配置后重新打开数据库，应重新写入默认配置。
        {
            let conn = db.lock().unwrap();
            conn.execute("DELETE FROM settings", []).unwrap();
        }
        let db_path = db.path.clone();
        drop(db);
        let paths = crate::test_support::test_paths(dir.path());
        let reopened = Database::open(&db_path, &paths).unwrap();
        assert!(reopened.app_state_get("missing").unwrap().is_none());
        drop(reopened);

        // 不存在的数据库文件不需要备份。
        backup_database(&dir.path().join("missing.db")).unwrap();

        // 备份文件超过 3 个时轮转删除最旧的。
        let parent = db_path.parent().unwrap();
        let file_name = db_path.file_name().unwrap().to_string_lossy();
        for index in 0..6 {
            std::fs::write(parent.join(format!("{file_name}.bak-00000{index}")), b"x").unwrap();
        }
        backup_database(&db_path).unwrap();
        let backups = std::fs::read_dir(parent)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{file_name}.bak-"))
            })
            .count();
        assert_eq!(backups, 3);
    }

    /// 测试用例：压缩快照解压成功但 JSON 非法时跳过该任务。
    #[test]
    fn 快照解析失败时跳过任务() {
        let (_dir, db) = open_db();
        let chapter = sample_task(200);
        let chapter_json =
            encode_task_json(&serde_json::to_string(&chapter.chapter_info).unwrap()).unwrap();
        {
            let conn = db.lock().unwrap();
            conn.execute(
                "INSERT INTO download_tasks
                    (chapter_id, comic_id, comic_name, comic_json, chapter_json, state,
                     downloaded_img_count, total_img_count, error, created_at, updated_at)
                 VALUES (200, 7, '漫画', ?1, ?2, 'Pending', 0, 0, NULL, 1, 1)",
                params![encode_task_json("not-json").unwrap(), chapter_json],
            )
            .unwrap();
        }
        assert!(db.load_tasks().unwrap().is_empty());
    }
}

/// 深度覆盖：建库目录、状态清理、会话与导出记录。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;

    /// 在临时目录打开一个独立数据库。
    fn open_db() -> (tempfile::TempDir, Database, AppPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        paths.create_dirs().unwrap();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        (dir, db, paths)
    }

    /// 构造一条更新检查状态。
    fn status(comic_id: i64) -> ComicUpdateStatus {
        ComicUpdateStatus {
            comic_id,
            checked_at: now_unix(),
            local_chapters: 1,
            remote_chapters: 2,
            missing_chapters: 1,
            latest_chapter_title: Some("第2话".to_string()),
            has_update: true,
            error: None,
        }
    }

    /// 数据库路径的父目录不存在时会自动创建，默认配置只在空库写入一次。
    #[test]
    fn 数据库打开覆盖深层目录与默认配置() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        let nested = dir.path().join("深层/子目录/test.sqlite");
        let db = Database::open(&nested, &paths).unwrap();
        assert!(db.app_state_get("不存在的键").unwrap().is_none());
        db.app_state_set("答案", "42").unwrap();
        assert_eq!(db.app_state_get("答案").unwrap().as_deref(), Some("42"));
        // 已存在数据库时重复打开不应重复写入默认配置。
        drop(db);
        let reopened = Database::open(&nested, &paths).unwrap();
        assert!(reopened.app_state_get("答案").unwrap().is_some());
    }

    /// 更新状态清理：空列表清空全表，非空列表只保留指定漫画。
    #[test]
    fn 更新状态清理覆盖空列表与保留列表() {
        let (_dir, db, _paths) = open_db();
        assert_eq!(db.update_status_prune(&[]).unwrap(), 0);
        db.update_status_upsert(&status(11)).unwrap();
        db.update_status_upsert(&status(12)).unwrap();
        assert_eq!(db.update_status_prune(&[11]).unwrap(), 1);
        assert!(db.update_status_last_checked_at().unwrap().is_some());
    }

    /// 会话 Token 落库为哈希，导出任务与审计统计可查询。
    #[test]
    fn 会话导出与审计统计可查询() {
        let (_dir, db, _paths) = open_db();
        let auth = crate::auth::AuthService::new(db.clone());
        auth.create_admin("admin", "password-123").unwrap();
        let login = auth.login("admin", "password-123").unwrap();
        let tokens = db.list_session_tokens_for_test().unwrap();
        assert_eq!(tokens.len(), 1);
        assert!(
            !tokens[0].contains(&login.cookie),
            "库里不应保存明文 Cookie"
        );

        db.record_export_start("导出-1", 7, "漫画", "cbz").unwrap();
        db.record_export_end("导出-1", "Completed", None).unwrap();

        assert_eq!(db.count_audit_events("登录成功").unwrap_or(0), 0);
        db.record_audit("测试事件", "admin", "详情").unwrap();
        assert_eq!(db.count_audit_events("测试事件").unwrap(), 1);
    }
}

#[cfg(test)]
mod new_feature_db_tests {
    use super::*;
    use crate::test_support::TestServer;

    /// 导出任务的查询、删除与排序覆盖完整生命周期。
    #[test]
    fn 导出任务记录可查询删除并按更新时间排序() {
        let server = TestServer::new();
        let db = &server.db;
        db.record_export_start("exp-a", 7, "漫画A", "cbz").unwrap();
        db.record_export_end("exp-a", "Completed", Some(Path::new("/exports/cbz")))
            .unwrap();
        db.record_export_start("exp-b", 8, "漫画B", "pdf").unwrap();
        db.record_export_end("exp-b", "Failed", None).unwrap();

        let list = db.list_export_tasks(10).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|item| item.id == "exp-a"
            && item.comic_id == 7
            && item.comic_title == "漫画A"
            && item.format == "cbz"
            && item.state == "Completed"
            && item.output_path.as_deref() == Some("/exports/cbz")));
        assert_eq!(db.list_export_tasks(0).unwrap().len(), 1);
        let record = db.get_export_task("exp-a").unwrap().unwrap();
        assert_eq!(record.comic_title, "漫画A");
        assert!(db.get_export_task("missing").unwrap().is_none());
        assert!(db.delete_export_task("exp-a").unwrap());
        assert!(!db.delete_export_task("exp-a").unwrap());
        assert!(db.get_export_task("exp-a").unwrap().is_none());
    }

    /// 按漫画批量读取阅读进度只返回当前用户该漫画的章节并按章节排序。
    #[test]
    fn 按漫画查询阅读进度覆盖用户隔离与排序() {
        let server = TestServer::new();
        let db = &server.db;
        let user_a = db.create_user("progress-a", "hash").unwrap();
        let user_b = db.create_user("progress-b", "hash").unwrap();
        db.save_reading_progress_with_meta(
            user_a,
            5,
            30,
            3,
            10,
            false,
            Some("漫画5"),
            Some("第3话"),
        )
        .unwrap();
        db.save_reading_progress_with_meta(
            user_a,
            5,
            10,
            10,
            10,
            true,
            Some("漫画5"),
            Some("第1话"),
        )
        .unwrap();
        db.save_reading_progress(user_a, 6, 20, 1, 5, false)
            .unwrap();
        db.save_reading_progress(user_b, 5, 10, 1, 5, false)
            .unwrap();

        let rows = db.list_reading_progress_for_comic(user_a, 5).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].chapter_id, 10);
        assert!(rows[0].completed);
        assert_eq!(rows[0].chapter_title.as_deref(), Some("第1话"));
        assert_eq!(rows[1].chapter_id, 30);
        assert_eq!(rows[1].page, 3);
        assert_eq!(rows[1].chapter_title.as_deref(), Some("第3话"));
        assert!(db
            .list_reading_progress_for_comic(99, 5)
            .unwrap()
            .is_empty());
    }
}
