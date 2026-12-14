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

const CURRENT_SCHEMA_VERSION: i64 = 2;

/// 下载任务快照里的漫画 JSON 通常包含整本章节列表，单个任务可能有几百 KB。
/// 一个几百章的漫画会为每个章节各存一份完整列表，压缩后可以显著减少写入量和库体积。
const TASK_JSON_GZIP_PREFIX: &str = "gz:";

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    path: std::path::PathBuf,
}

#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
}

#[derive(Debug, Clone)]
pub struct SessionRow {
    pub user_id: i64,
    pub username: String,
    pub expires_at: i64,
    pub last_seen_at: i64,
}

#[derive(Debug, Clone)]
pub struct ReadingProgressRow {
    pub comic_id: i64,
    pub chapter_id: i64,
    pub page: i64,
    pub page_count: i64,
    pub completed: bool,
    pub updated_at: i64,
}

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
    pub fn open(path: &Path, paths: &AppPaths) -> eyre::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .wrap_err(format!("创建数据库目录 `{}` 失败", parent.display()))?;
        }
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

    fn ensure_default_config(&self, paths: &AppPaths) -> eyre::Result<()> {
        let conn = self.lock()?;
        let exists: bool = conn
            .query_row("SELECT 1 FROM settings WHERE id = 1", [], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !exists {
            let config = Config::default_for(paths);
            conn.execute(
                "INSERT INTO settings (id, config_json, updated_at) VALUES (1, ?1, ?2)",
                params![config.to_json()?, now_unix()],
            )?;
        }
        Ok(())
    }

    fn lock(&self) -> eyre::Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| eyre!("数据库连接锁已中毒"))
    }

    pub fn ping(&self) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.query_row("SELECT 1", [], |_| Ok(()))
            .wrap_err("数据库健康检查失败")?;
        Ok(())
    }

    pub fn load_config_json(&self) -> eyre::Result<String> {
        let conn = self.lock()?;
        conn.query_row("SELECT config_json FROM settings WHERE id = 1", [], |row| {
            row.get(0)
        })
        .wrap_err("读取配置失败")
    }

    pub fn save_config_json(&self, config_json: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE settings SET config_json = ?1, updated_at = ?2 WHERE id = 1",
            params![config_json, now_unix()],
        )
        .wrap_err("保存配置失败")?;
        Ok(())
    }

    pub fn count_users(&self) -> eyre::Result<i64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))?)
    }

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

    pub fn update_password(&self, user_id: i64, password_hash: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
            params![password_hash, now_unix(), user_id],
        )
        .wrap_err("更新管理员密码失败")?;
        Ok(())
    }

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

    pub fn touch_session(&self, token_hash: &str, last_seen_at: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sessions SET last_seen_at = ?1 WHERE token_hash = ?2",
            params![last_seen_at, token_hash],
        )?;
        Ok(())
    }

    pub fn delete_session(&self, token_hash: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            params![token_hash],
        )?;
        Ok(())
    }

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

    pub fn get_reading_progress(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
    ) -> eyre::Result<Option<ReadingProgressRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at
             FROM reading_progress
             WHERE user_id = ?1 AND comic_id = ?2 AND chapter_id = ?3",
            params![user_id, comic_id, chapter_id],
            reading_progress_from_row,
        )
        .optional()
        .wrap_err("查询阅读进度失败")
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
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO reading_progress
                (user_id, comic_id, chapter_id, page, page_count, completed, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(user_id, comic_id, chapter_id) DO UPDATE SET
                page = excluded.page,
                page_count = excluded.page_count,
                completed = excluded.completed,
                updated_at = excluded.updated_at",
            params![
                user_id,
                comic_id,
                chapter_id,
                page,
                page_count,
                i64::from(completed),
                now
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
        })
    }

    /// 返回最近未读完的记录，供“继续阅读”使用。同一本漫画只取最近阅读的一话。
    pub fn recent_reading_progress(
        &self,
        user_id: i64,
        limit: i64,
    ) -> eyre::Result<Vec<ReadingProgressRow>> {
        let limit = limit.clamp(1, 50);
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at
             FROM (
                SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                       ROW_NUMBER() OVER (
                           PARTITION BY comic_id
                           ORDER BY updated_at DESC, id DESC
                       ) AS row_num
                FROM reading_progress
                WHERE user_id = ?1 AND completed = 0 AND page > 0
             )
             WHERE row_num = 1
             ORDER BY updated_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![user_id, limit], reading_progress_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 测试用：列出会话表里保存的 Token 哈希，验证明文不会被落库。
    #[cfg(test)]
    pub fn list_session_tokens_for_test(&self) -> eyre::Result<Vec<String>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT token_hash FROM sessions")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn prune_sessions(&self) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            params![now_unix()],
        )?;
        Ok(deleted as u64)
    }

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
        )?;
        Ok(())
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
            "DELETE FROM download_tasks
             WHERE state IN ('Completed', 'Failed') AND updated_at < ?1",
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

    pub fn record_audit(&self, event: &str, actor: &str, detail: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO audit_events (event, actor, detail, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![event, actor, detail, now_unix()],
        )?;
        Ok(())
    }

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
    fn upsert_task(&self, record: &TaskRecord) -> eyre::Result<()> {
        let conn = self.lock()?;
        let comic_json = encode_task_json(&serde_json::to_string(&record.comic)?)?;
        let chapter_json = encode_task_json(&serde_json::to_string(&record.chapter_info)?)?;
        let state = serde_json::to_string(&record.state)?;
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

    fn update_task_progress(
        &self,
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
    ) -> eyre::Result<()> {
        let conn = self.lock()?;
        let state = serde_json::to_string(&state)?;
        conn.execute(
            "UPDATE download_tasks
             SET state = ?1, downloaded_img_count = ?2, total_img_count = ?3, updated_at = ?4
             WHERE chapter_id = ?5",
            params![
                state,
                downloaded_img_count,
                total_img_count,
                now_unix(),
                chapter_id
            ],
        )?;
        Ok(())
    }

    fn delete_task(&self, chapter_id: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM download_tasks WHERE chapter_id = ?1",
            params![chapter_id],
        )?;
        Ok(())
    }

    fn load_tasks(&self) -> eyre::Result<Vec<TaskRecord>> {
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
            let (Ok(comic), Ok(chapter_info), Ok(state)) = (
                serde_json::from_str::<Comic>(&comic_json),
                serde_json::from_str::<ChapterInfo>(&chapter_json),
                serde_json::from_str::<DownloadTaskState>(&state),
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

fn reading_progress_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReadingProgressRow> {
    Ok(ReadingProgressRow {
        comic_id: row.get(0)?,
        chapter_id: row.get(1)?,
        page: row.get(2)?,
        page_count: row.get(3)?,
        completed: row.get::<_, i64>(4)? != 0,
        updated_at: row.get(5)?,
    })
}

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
            UNIQUE(user_id, comic_id, chapter_id)
        );
        CREATE INDEX IF NOT EXISTS idx_reading_progress_recent
            ON reading_progress(user_id, updated_at DESC);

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
    conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
    Ok(())
}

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

pub fn now_unix() -> i64 {
    Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::{decode_task_json, encode_task_json};
    use crate::db::Database;
    use jmcomic_core::paths::AppPaths;

    #[test]
    fn task_json_roundtrip_and_legacy_passthrough() {
        let json = r#"{"name":"测试漫画","chapters":[1,2,3]}"#;
        let encoded = encode_task_json(json).unwrap();
        assert!(encoded.starts_with("gz:"));
        assert_eq!(decode_task_json(&encoded).unwrap(), json);
        // 升级前保存的明文记录必须仍然可以读取。
        assert_eq!(decode_task_json(json).unwrap(), json);
    }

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

        let recent = db.recent_reading_progress(user_id, 5).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].chapter_id, 200);

        // 同一本漫画有多话未读完时，只返回最近阅读的一话，避免“继续阅读”被同一本漫画占满。
        db.save_reading_progress(user_id, 100, 201, 2, 10, false)
            .unwrap();
        let recent = db.recent_reading_progress(user_id, 5).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].chapter_id, 201);

        // 已读完的记录不再出现在“继续阅读”，但同一本漫画其他未读完的章节仍可继续。
        db.save_reading_progress(user_id, 100, 200, 10, 10, true)
            .unwrap();
        let recent = db.recent_reading_progress(user_id, 5).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].chapter_id, 201);
        db.save_reading_progress(user_id, 100, 201, 10, 10, true)
            .unwrap();
        assert!(db.recent_reading_progress(user_id, 5).unwrap().is_empty());

        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}
