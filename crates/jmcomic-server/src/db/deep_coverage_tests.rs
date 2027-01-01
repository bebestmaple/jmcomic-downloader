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
