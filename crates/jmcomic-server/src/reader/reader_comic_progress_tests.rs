
use super::*;
use crate::auth::CurrentUser;
use crate::test_support::TestServer;
use axum::{extract::Query, http::StatusCode, Extension};

/// 新接口按漫画返回全部章节进度，并拒绝非法漫画 ID。
#[tokio::test]
async fn 批量阅读进度接口校验参数并返回全部章节() {
    let server = TestServer::new();
    let user = CurrentUser {
        id: 1,
        username: "admin".to_string(),
    };
    server
        .db
        .save_reading_progress_with_meta(1, 9, 20, 2, 8, false, Some("漫画9"), Some("第1话"))
        .unwrap();
    server
        .db
        .save_reading_progress_with_meta(1, 9, 21, 8, 8, true, Some("漫画9"), Some("第2话"))
        .unwrap();
    let Json(rows) = get_comic_progress(
        State(server.state.clone()),
        Extension(user.clone()),
        Query(ComicProgressQuery { comic_id: 9 }),
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].chapter_id, 20);
    assert_eq!(rows[0].page, 2);
    assert_eq!(rows[0].page_count, 8);
    assert_eq!(rows[1].chapter_id, 21);
    assert!(rows[1].completed);

    let empty = get_comic_progress(
        State(server.state.clone()),
        Extension(user.clone()),
        Query(ComicProgressQuery { comic_id: 10 }),
    )
    .await
    .unwrap();
    assert!(empty.0.is_empty());

    let err = get_comic_progress(
        State(server.state.clone()),
        Extension(user),
        Query(ComicProgressQuery { comic_id: 0 }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);
}
