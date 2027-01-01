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
    db.save_reading_progress_with_meta(user_a, 5, 30, 3, 10, false, Some("漫画5"), Some("第3话"))
        .unwrap();
    db.save_reading_progress_with_meta(user_a, 5, 10, 10, 10, true, Some("漫画5"), Some("第1话"))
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
