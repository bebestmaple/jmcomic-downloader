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
