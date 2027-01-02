use super::backups::resolve_stored_backup_path;
use super::*;
use crate::auth::CurrentUser;
use crate::backup;
use crate::backup::{AUTO_BACKUP_PREFIX, PRE_RESTORE_PREFIX};
use crate::test_support::{seed_comic_for_routes, TestServer};
use axum::body::to_bytes;
use axum::extract::{Extension, Path as AxumPath, State};

fn admin() -> CurrentUser {
    CurrentUser {
        id: 1,
        username: "admin".to_string(),
    }
}

/// 导出产物路径按 CBZ、PDF 合并、纯章节和跳过模式分别计算。
#[test]
fn 导出产物路径覆盖格式与合并配置() {
    let server = TestServer::new();
    let comic = seed_comic_for_routes(&server, 601);
    let export_dir = server.paths.export_dir.canonicalize().unwrap();
    let comic_dir_name = comic.get_comic_download_dir_name().unwrap();
    let cbz = export_output_path(&server.app, &comic, "cbz", false).unwrap();
    assert_eq!(cbz, export_dir.join(&comic_dir_name).join("cbz"));
    let pdf_chapters = export_output_path(&server.app, &comic, "pdf", true).unwrap();
    assert_eq!(pdf_chapters, export_dir.join(&comic_dir_name).join("pdf"));
    let pdf_merged = export_output_path(&server.app, &comic, "pdf", false).unwrap();
    assert_eq!(
        pdf_merged,
        export_dir
            .join(&comic_dir_name)
            .join(format!("{comic_dir_name}.pdf"))
    );
    server.app.config_ref().write().export_skip_mode = ExportSkipMode::SkipExported;
    let pdf_skip = export_output_path(&server.app, &comic, "pdf", false).unwrap();
    assert_eq!(pdf_skip, export_dir.join(&comic_dir_name).join("pdf"));
    assert!(export_output_path(&server.app, &comic, "zip", false).is_none());
    let mut no_dir = comic.clone();
    no_dir.comic_download_dir = None;
    assert!(export_output_path(&server.app, &no_dir, "cbz", false).is_none());
    assert!(export_output_path(&server.app, &no_dir, "pdf", false).is_none());
}

/// 导出历史列表与删除覆盖运行中冲突、目录/文件产物、越界路径和缺失记录。
#[tokio::test]
async fn 导出历史列表与删除覆盖主要分支() {
    let server = TestServer::new();
    std::fs::create_dir_all(&server.paths.export_dir).unwrap();
    let root = server.paths.export_dir.clone();
    let dir_target = root.join("comicA/cbz");
    std::fs::create_dir_all(&dir_target).unwrap();
    std::fs::write(dir_target.join("1.cbz"), b"zip").unwrap();
    let file_target = root.join("comicB.pdf");
    std::fs::write(&file_target, b"pdf").unwrap();
    let outside = server.paths.data_dir.join("outside.txt");
    std::fs::create_dir_all(&server.paths.data_dir).unwrap();
    std::fs::write(&outside, b"outside").unwrap();

    server
        .db
        .record_export_start("exp-run", 1, "进行中", "cbz")
        .unwrap();
    server
        .db
        .record_export_start("exp-dir", 2, "目录产物", "cbz")
        .unwrap();
    server
        .db
        .record_export_end("exp-dir", "Completed", Some(dir_target.as_path()))
        .unwrap();
    server
        .db
        .record_export_start("exp-file", 3, "文件产物", "pdf")
        .unwrap();
    server
        .db
        .record_export_end("exp-file", "Completed", Some(file_target.as_path()))
        .unwrap();
    server
        .db
        .record_export_start("exp-missing", 4, "产物已清理", "pdf")
        .unwrap();
    server
        .db
        .record_export_end(
            "exp-missing",
            "Failed",
            Some(root.join("gone.pdf").as_path()),
        )
        .unwrap();
    server
        .db
        .record_export_start("exp-outside", 5, "越界", "pdf")
        .unwrap();
    server
        .db
        .record_export_end("exp-outside", "Completed", Some(outside.as_path()))
        .unwrap();

    let Json(list) = list_exports(State(server.state.clone())).await.unwrap();
    assert_eq!(list.len(), 5);
    assert!(list.iter().any(|item| item.id == "exp-outside"));

    let running = delete_export(
        State(server.state.clone()),
        Extension(admin()),
        AxumPath("exp-run".to_string()),
    )
    .await
    .unwrap_err();
    assert_eq!(running.status, StatusCode::CONFLICT);
    assert_eq!(running.code, "export_in_progress");

    let missing = delete_export(
        State(server.state.clone()),
        Extension(admin()),
        AxumPath("not-exist".to_string()),
    )
    .await
    .unwrap_err();
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let forbidden = delete_export(
        State(server.state.clone()),
        Extension(admin()),
        AxumPath("exp-outside".to_string()),
    )
    .await
    .unwrap_err();
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

    assert_eq!(
        delete_export(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath("exp-dir".to_string()),
        )
        .await
        .unwrap(),
        StatusCode::NO_CONTENT
    );
    assert!(!dir_target.exists());
    assert_eq!(
        delete_export(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath("exp-file".to_string()),
        )
        .await
        .unwrap(),
        StatusCode::NO_CONTENT
    );
    assert!(!file_target.exists());
    assert_eq!(
        delete_export(
            State(server.state.clone()),
            Extension(admin()),
            AxumPath("exp-missing".to_string()),
        )
        .await
        .unwrap(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(server.db.count_audit_events("export_deleted").unwrap(), 3);
}

/// 备份目录列表、文件名校验、下载与审计覆盖主要分支。
#[tokio::test]
async fn 备份目录列表与下载覆盖校验与缺失分支() {
    let server = TestServer::new();
    // 目录不存在时返回空列表。
    let Json(empty) = list_stored_backups(State(server.state.clone()))
        .await
        .unwrap();
    assert!(empty.is_empty());

    let dir = backup::backups_dir(&server.paths);
    std::fs::create_dir_all(dir.join("subdir")).unwrap();
    let auto_name = format!("{AUTO_BACKUP_PREFIX}20260101-000000-000.zip");
    let pre_name = format!("{PRE_RESTORE_PREFIX}20260102-000000-000.zip");
    std::fs::write(dir.join(&auto_name), b"auto").unwrap();
    std::fs::write(dir.join(&pre_name), b"pre").unwrap();
    std::fs::write(dir.join("other.zip"), b"other").unwrap();
    std::fs::write(dir.join("auto-backup-notzip.txt"), b"txt").unwrap();

    let Json(list) = list_stored_backups(State(server.state.clone()))
        .await
        .unwrap();
    assert_eq!(list.len(), 2);
    assert!(list
        .iter()
        .any(|item| item.name == auto_name && item.kind == "auto"));
    assert!(list
        .iter()
        .any(|item| item.name == pre_name && item.kind == "preRestore"));

    for invalid in [
        "other.zip",
        "auto-backup-a.txt",
        "../auto-backup-a.zip",
        "auto-backup-a/b.zip",
        "auto-backup-a\\b.zip",
    ] {
        let err = resolve_stored_backup_path(&server.state, invalid).unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_REQUEST, "{invalid}");
    }
    let missing = resolve_stored_backup_path(&server.state, "auto-backup-missing.zip").unwrap_err();
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let subdir = resolve_stored_backup_path(&server.state, "auto-backup-subdir.zip").unwrap_err();
    assert_eq!(subdir.status, StatusCode::NOT_FOUND);
    // 同名目录虽然能解析路径，但不是普通文件，同样按不存在处理。
    std::fs::create_dir_all(dir.join("auto-backup-dir.zip")).unwrap();
    let dir_as_file = resolve_stored_backup_path(&server.state, "auto-backup-dir.zip").unwrap_err();
    assert_eq!(dir_as_file.status, StatusCode::NOT_FOUND);

    let response = download_stored_backup(
        State(server.state.clone()),
        Extension(admin()),
        AxumPath(auto_name.clone()),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"auto");
    assert_eq!(
        server
            .db
            .count_audit_events("stored_backup_download")
            .unwrap(),
        1
    );

    // 备份目录不存在时下载返回 404。
    let empty_dir_server = TestServer::new();
    let missing_dir = download_stored_backup(
        State(empty_dir_server.state.clone()),
        Extension(admin()),
        AxumPath(auto_name),
    )
    .await
    .unwrap_err();
    assert_eq!(missing_dir.status, StatusCode::NOT_FOUND);
    let _ = std::fs::remove_file(dir.join("subdir"));
}
