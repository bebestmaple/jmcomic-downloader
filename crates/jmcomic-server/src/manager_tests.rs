//! 下载任务恢复与批量替换的补充测试。

use jmcomic_core::{
    downloader::download_task_state::DownloadTaskState,
    task::{TaskRecord, TaskStore},
    test_support::comic_json,
    types::Comic,
};

use crate::test_support::MockServer;

/// 构造指定章节与状态的持久化快照。
fn record(app: &jmcomic_core::app::AppHandle, chapter_id: i64, state: DownloadTaskState) -> TaskRecord {
    let mut comic: Comic =
        serde_json::from_str(&comic_json(900 + chapter_id, "恢复测试", &[chapter_id]))
            .expect("构造漫画");
    comic
        .ensure_download_dir_fields(app)
        .expect("写入下载目录字段");
    let chapter_info = comic
        .chapter_infos
        .iter()
        .find(|chapter| chapter.chapter_id == chapter_id)
        .cloned()
        .expect("章节存在");
    TaskRecord {
        chapter_id,
        comic_id: comic.id,
        comic_name: comic.name.clone(),
        chapter_info,
        comic,
        state,
        downloaded_img_count: 0,
        total_img_count: 0,
        error: None,
        created_at: 0,
        updated_at: 0,
    }
}

/// 恢复任务要覆盖所有状态、重复章节和无效章节。
#[tokio::test]
async fn restore_tasks_handles_every_state_and_invalid_records() {
    let server = MockServer::new();
    let app = server.app.clone();
    let mut records = Vec::new();
    for (chapter_id, state) in [
        (1, DownloadTaskState::Pending),
        (2, DownloadTaskState::Downloading),
        (3, DownloadTaskState::Paused),
        (4, DownloadTaskState::Failed),
        (5, DownloadTaskState::Completed),
    ] {
        records.push(record(&app, chapter_id, state));
    }
    // 重复章节在恢复时跳过；不存在于漫画里的章节无法创建任务，也要跳过。
    records.push(records[0].clone());
    let mut invalid = record(&app, 6, DownloadTaskState::Paused);
    invalid.chapter_id = 999;
    records.push(invalid);

    for item in &records {
        server.db.upsert_task(item).expect("写入任务快照");
    }
    let restored = app
        .download_manager_ref()
        .restore_tasks()
        .expect("恢复任务");
    // Pending、Downloading、Paused、Failed 各恢复一个；Completed、重复与无效记录被跳过。
    assert_eq!(restored, 4);

    // 已存在的章节再次恢复不会重复登记。
    assert_eq!(
        app.download_manager_ref().restore_tasks().expect("再次恢复"),
        0
    );
}

/// 批量创建遇到已结束任务时应替换旧任务而不是永久跳过。
#[tokio::test]
async fn batch_create_replaces_finished_tasks() {
    let server = MockServer::new();
    let app = server.app.clone();
    let manager = app.download_manager_ref();
    let comic: Comic = serde_json::from_str(&comic_json(77, "替换测试", &[701])).expect("漫画");
    manager
        .create_download_tasks(comic.clone(), &[701])
        .expect("首次创建");

    // 等待任务结束，模拟用户重新下载已经成功过的章节。
    for _ in 0..600 {
        let done = manager
            .download_tasks
            .read()
            .get(&701)
            .is_none_or(|task| {
                matches!(
                    *task.state_sender.borrow(),
                    DownloadTaskState::Completed | DownloadTaskState::Failed
                )
            });
        if done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    manager
        .create_download_tasks(comic, &[701])
        .expect("替换已完成任务");
    assert!(manager.download_tasks.read().contains_key(&701));
}
