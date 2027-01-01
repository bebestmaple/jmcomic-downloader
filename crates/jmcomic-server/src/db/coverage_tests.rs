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

#[tokio::test]
async fn 数据库阻塞包装可执行查询并转发后台任务错误() {
    let (_dir, db) = open_db();
    let count = db
        .run_blocking(|db| db.count_users())
        .await
        .expect("后台统计用户成功");
    assert_eq!(count, 0);

    let error = db
        .run_blocking(|_| -> eyre::Result<()> { Err(eyre::eyre!("模拟数据库失败")) })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("模拟数据库失败"));
}

#[tokio::test]
async fn 数据库阻塞包装捕获后台任务崩溃() {
    let (_dir, db) = open_db();
    let error = db
        .run_blocking(|_| -> eyre::Result<()> { panic!("模拟后台数据库崩溃") })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("数据库后台任务失败"));
}
