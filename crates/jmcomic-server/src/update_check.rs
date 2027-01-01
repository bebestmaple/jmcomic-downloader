//! 已下载漫画的更新检查：按批次、带间隔地向上游核对章节，只标记不自动下载。
//!
//! 设计要点：
//! - 单飞：同一时间只允许一个检查任务，避免重复点击叠加请求。
//! - 冷却：两次检查之间至少间隔 `comic_update_check_cooldown_minutes`，防止连续点击。
//! - 轮转：单次最多检查 `comic_update_check_batch_size` 本，按最久未检查优先，
//!   大库存也能在多次检查中慢慢覆盖，而不是一次扫全库。
//! - 间隔：每本之间等待 `comic_update_check_delay_sec`，对上游站点的压力可控。

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use jmcomic_core::{
    events::{CheckDownloadedUpdatesEvent, Event},
    extensions::EyreReportToMessage,
    types::Comic,
};
use tracing::{info, warn};

use crate::{
    db::ComicUpdateStatus,
    error::AppError,
    routes::get_downloaded_comics_inner,
    state::{JobKind, ServerState},
};

/// 自动检查写入 `app_state` 的时间戳键名。
const AUTO_CHECK_STATE_KEY: &str = "comic_update_auto_checked_at";
/// 自动检查被跳过时写入审计的时间戳键名，用于避免每十分钟刷一条记录。
const AUTO_CHECK_AUDIT_KEY: &str = "comic_update_auto_skip_audited_at";
/// 跳过原因最多每 6 小时记一次审计。
const AUTO_CHECK_AUDIT_INTERVAL_SECS: i64 = 6 * 3600;

/// 单本漫画的检查结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateSummary {
    /// 上游章节总数。
    pub remote_chapters: i64,
    /// 本地已下载章节数。
    pub local_chapters: i64,
    /// 上游有、本地没有的章节数。
    pub missing_chapters: i64,
    /// 最新的未下载章节标题。
    pub latest_chapter_title: Option<String>,
}

/// 比较上游章节列表与本地已下载章节，得出更新结论。
///
/// 用章节 ID 而不是章节数量做比较：上游偶尔会重排或补章节，
/// 只看总数会把“删一章又加一章”误判成没有更新。
pub fn summarize(remote: &Comic, local: &Comic) -> UpdateSummary {
    let local_ids: HashSet<i64> = local
        .chapter_infos
        .iter()
        .filter(|chapter| chapter.is_downloaded == Some(true))
        .map(|chapter| chapter.chapter_id)
        .collect();
    let mut missing = 0_i64;
    let mut latest_chapter_title = None;
    for chapter in &remote.chapter_infos {
        if local_ids.contains(&chapter.chapter_id) {
            continue;
        }
        missing += 1;
        latest_chapter_title = Some(chapter.chapter_title.clone());
    }
    UpdateSummary {
        remote_chapters: remote.chapter_infos.len() as i64,
        local_chapters: local_ids.len() as i64,
        missing_chapters: missing,
        latest_chapter_title,
    }
}

/// 计算还需要冷却多少秒；返回 0 表示可以立即开始。
pub fn cooldown_remaining(last_checked_at: Option<i64>, cooldown_secs: i64, now: i64) -> i64 {
    if cooldown_secs <= 0 {
        return 0;
    }
    let Some(last) = last_checked_at else {
        return 0;
    };
    let elapsed = now.saturating_sub(last);
    (cooldown_secs - elapsed).max(0)
}

/// 选出本轮要检查的漫画：跳过未到间隔的，最久未检查的优先，总数量受批次限制。
///
/// 返回 `(待检查的漫画 ID, 因未到间隔跳过的数量)`。
pub fn select_candidates(
    downloaded: &[Comic],
    checked_at: &HashMap<i64, i64>,
    min_interval_secs: i64,
    now: i64,
    batch_size: usize,
) -> (Vec<i64>, i64) {
    let mut candidates: Vec<(i64, String, i64)> = Vec::new();
    let mut skipped = 0_i64;
    for comic in downloaded {
        match checked_at.get(&comic.id) {
            Some(last)
                if min_interval_secs > 0 && now.saturating_sub(*last) < min_interval_secs =>
            {
                skipped += 1;
            }
            Some(last) => candidates.push((comic.id, comic.name.clone(), *last)),
            None => candidates.push((comic.id, comic.name.clone(), 0)),
        }
    }
    // 从未检查过的记为 0，会排在最前面；同一时间戳时按漫画 ID 升序，保证结果稳定可测。
    candidates.sort_by_key(|(id, _, last)| (*last, *id));
    let limit = batch_size.max(1);
    let selected = candidates
        .into_iter()
        .take(limit)
        .map(|(id, _, _)| id)
        .collect();
    (selected, skipped)
}

/// 把检查结果转换成可写入数据库的结构。
pub fn build_status(
    comic_id: i64,
    checked_at: i64,
    summary: &UpdateSummary,
    error: Option<String>,
) -> ComicUpdateStatus {
    ComicUpdateStatus {
        comic_id,
        checked_at,
        local_chapters: summary.local_chapters,
        remote_chapters: summary.remote_chapters,
        missing_chapters: summary.missing_chapters,
        latest_chapter_title: summary.latest_chapter_title.clone(),
        has_update: summary.missing_chapters > 0,
        error,
    }
}

/// 手动触发一次检查；`force` 为真时忽略冷却和单本间隔。
pub async fn trigger_manual_check(state: &ServerState, force: bool) -> Result<(), AppError> {
    let Some(guard) = state.background.try_acquire(JobKind::CheckComicUpdates) else {
        return Err(AppError::new(
            axum::http::StatusCode::CONFLICT,
            "job_running",
            "检查更新任务正在运行，请等待完成",
        ));
    };

    // 与“更新库存”互斥：两者都逐本访问站点，同时跑等于把请求量翻倍。
    let Some(scan_guard) = state.background.try_acquire(JobKind::SiteScan) else {
        return Err(AppError::new(
            axum::http::StatusCode::CONFLICT,
            "job_running",
            "另一个库存任务正在运行（更新库存或检查更新），请稍后再试",
        ));
    };

    let (delay_sec, interval_sec, batch_size, cooldown_sec) = {
        let config = state.app.config_ref().read();
        (
            config.comic_update_check_delay_sec,
            config
                .comic_update_check_min_interval_hours
                .saturating_mul(3600),
            config.comic_update_check_batch_size,
            config
                .comic_update_check_cooldown_minutes
                .saturating_mul(60) as i64,
        )
    };

    let now = chrono::Utc::now().timestamp();
    if !force {
        let last = state
            .db
            .run_blocking(|db| db.update_status_last_checked_at())
            .await
            .unwrap_or(None);
        let remaining = cooldown_remaining(last, cooldown_sec, now);
        if remaining > 0 {
            return Err(AppError::new(
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                "check_cooldown",
                format!(
                    "刚刚检查过，请 {} 分钟后再试（可在设置里调整冷却时间）",
                    (remaining + 59) / 60
                ),
            ));
        }
    }

    let app = state.app.clone();
    let downloaded = tokio::task::spawn_blocking(move || get_downloaded_comics_inner(&app))
        .await
        .map_err(AppError::internal)?;

    let statuses = state
        .db
        .run_blocking(|db| db.update_status_all())
        .await
        .unwrap_or_default();
    let checked_at: HashMap<i64, i64> = statuses
        .iter()
        .map(|status| (status.comic_id, status.checked_at))
        .collect();
    let (selected_ids, skipped) = select_candidates(
        &downloaded,
        &checked_at,
        if force { 0 } else { interval_sec as i64 },
        now,
        batch_size,
    );

    // 库存里已经删掉的漫画不再保留检查记录，避免数据表只增不减。
    let keep_ids: Vec<i64> = downloaded.iter().map(|comic| comic.id).collect();
    if let Err(err) = state
        .db
        .run_blocking(move |db| db.update_status_prune(&keep_ids))
        .await
    {
        warn!(error = ?err, "清理过期更新记录失败"); // coverage-exclude: 清理过期记录的数据库错误防御日志
    }

    // 本地章节状态直接复用这次扫描的结果，避免为每本漫画再读一次元数据。
    let mut by_id: HashMap<i64, Comic> = downloaded
        .into_iter()
        .map(|comic| (comic.id, comic))
        .collect();
    let selected: Vec<Comic> = selected_ids
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect();

    let state = state.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let _scan_guard = scan_guard;
        run_check(state, selected, skipped, delay_sec).await;
    });
    Ok(())
}

/// 执行一轮检查：逐本请求上游、写入结果并推送事件。
async fn run_check(state: ServerState, selected: Vec<Comic>, skipped: i64, delay_sec: u64) {
    let total = selected.len() as i64;
    let _ = CheckDownloadedUpdatesEvent::Start { total }.emit(&state.app);
    let mut checked = 0_i64;
    let mut updated = 0_i64;
    let mut failed = 0_i64;

    for (index, local) in selected.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(Duration::from_secs(delay_sec.max(1))).await;
        }
        let current = (index + 1) as i64;
        let now = chrono::Utc::now().timestamp();
        let comic_id = local.id;
        let comic_title = local.name.clone();

        match jmcomic_core::utils::get_comic(state.app.clone(), comic_id).await {
            Ok(remote) => {
                let summary = summarize(&remote, &local);
                let status = build_status(comic_id, now, &summary, None);
                if let Err(err) = state
                    .db
                    .run_blocking(move |db| db.update_status_upsert(&status))
                    .await
                {
                    warn!(error = ?err, comic_id, "写入更新检查结果失败"); // coverage-exclude: 写入检查结果的数据库错误防御日志
                }
                checked += 1;
                if summary.missing_chapters > 0 {
                    updated += 1;
                }
                let _ = CheckDownloadedUpdatesEvent::Progress {
                    current,
                    total,
                    comic_id,
                    comic_title,
                    remote_chapters: summary.remote_chapters,
                    local_chapters: summary.local_chapters,
                    missing_chapters: summary.missing_chapters,
                    latest_chapter_title: summary.latest_chapter_title.clone(),
                    has_update: summary.missing_chapters > 0,
                }
                .emit(&state.app);
            }
            Err(err) => {
                failed += 1;
                warn!(comic_id, message = err.to_message(), "检查漫画更新失败");
                let status = build_status(
                    comic_id,
                    now,
                    // 失败时也让 local_chapters 表示“已下载章节”，前端才能据此判断结果是否过期。
                    &UpdateSummary {
                        remote_chapters: 0,
                        local_chapters: local
                            .chapter_infos
                            .iter()
                            .filter(|chapter| chapter.is_downloaded == Some(true))
                            .count() as i64,
                        missing_chapters: 0,
                        latest_chapter_title: None,
                    },
                    Some(err.to_message()),
                );
                let _ = state
                    .db
                    .run_blocking(move |db| db.update_status_upsert(&status))
                    .await;
                let _ = CheckDownloadedUpdatesEvent::Progress {
                    current,
                    total,
                    comic_id,
                    comic_title,
                    remote_chapters: 0,
                    local_chapters: 0,
                    missing_chapters: 0,
                    latest_chapter_title: None,
                    has_update: false,
                }
                .emit(&state.app);
            }
        }
    }

    let _ = CheckDownloadedUpdatesEvent::End {
        checked,
        updated,
        failed,
        skipped,
    }
    .emit(&state.app);
    info!(checked, updated, failed, skipped, "检查已下载漫画更新完成");
}

/// 自动检查：由后台定时器调用，到间隔才真正触发一轮。
pub async fn auto_check_if_due(state: &ServerState) {
    let hours = state.app.config_ref().read().comic_update_check_auto_hours;
    if hours == 0 {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    let last = state
        .db
        .run_blocking(|db| db.app_state_get(AUTO_CHECK_STATE_KEY))
        .await
        .ok()
        .flatten()
        .and_then(|value| value.parse::<i64>().ok());
    if let Some(last) = last {
        if now.saturating_sub(last) < (hours as i64) * 3600 {
            return;
        }
    }
    if let Err(err) = trigger_manual_check(state, false).await {
        // 冷却未到或被其他任务占用都算正常情况，不打错误日志；但要留下可追溯的记录，
        // 否则用户只看到“自动检查没跑”，分不清是配置为 0、冷却中还是被别的任务占着。
        info!(message = %err.message, "自动检查更新未执行");
        let should_audit = state
            .db
            .run_blocking(|db| db.app_state_get(AUTO_CHECK_AUDIT_KEY))
            .await
            .ok()
            .flatten()
            .and_then(|value| value.parse::<i64>().ok())
            .is_none_or(|last| now.saturating_sub(last) >= AUTO_CHECK_AUDIT_INTERVAL_SECS);
        if should_audit {
            let message = err.message.clone();
            let _ = state
                .db
                .run_blocking(move |db| db.record_audit("auto_check_skipped", "system", &message))
                .await;
            let now_text = now.to_string();
            let _ = state
                .db
                .run_blocking(move |db| db.app_state_set(AUTO_CHECK_AUDIT_KEY, &now_text))
                .await;
        }
        return;
    }
    let now_text = now.to_string();
    let _ = state
        .db
        .run_blocking(move |db| db.app_state_set(AUTO_CHECK_STATE_KEY, &now_text))
        .await;
}

/// 启动自动检查定时器；配置为 0 时只做一次读取就退出。
pub fn spawn_auto_check(state: ServerState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(600)).await;
            auto_check_if_due(&state).await; // coverage-exclude: 后台定时循环的周期触发体（测试只调用单次检查）
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use jmcomic_core::types::ChapterInfo;

    /// 测试辅助：构造一个只带章节列表的漫画。
    fn comic_with(id: i64, chapters: &[(i64, &str, bool)]) -> Comic {
        Comic {
            id,
            name: format!("漫画{id}"),
            chapter_infos: chapters
                .iter()
                .map(|(chapter_id, title, downloaded)| ChapterInfo {
                    chapter_id: *chapter_id,
                    chapter_title: (*title).to_string(),
                    order: *chapter_id,
                    is_pdf_exported: false,
                    is_cbz_exported: false,
                    is_downloaded: Some(*downloaded),
                    chapter_download_dir: None,
                })
                .collect(),
            ..Comic::default()
        }
    }

    /// 上游新增章节时能算出差集，并给出最新章节标题。
    #[test]
    fn summarize_detects_new_chapters() {
        let local = comic_with(1, &[(100, "第1话", true)]);
        let remote = comic_with(1, &[(100, "第1话", false), (101, "第2话", false)]);
        let summary = summarize(&remote, &local);
        assert_eq!(summary.remote_chapters, 2);
        assert_eq!(summary.local_chapters, 1);
        assert_eq!(summary.missing_chapters, 1);
        assert_eq!(summary.latest_chapter_title.as_deref(), Some("第2话"));
    }

    /// 章节顺序变化但集合一致时不算更新。
    #[test]
    fn summarize_ignores_reordered_chapters() {
        let local = comic_with(1, &[(100, "第1话", true), (101, "第2话", true)]);
        let remote = comic_with(1, &[(101, "第2话", false), (100, "第1话", false)]);
        let summary = summarize(&remote, &local);
        assert_eq!(summary.missing_chapters, 0);
        assert!(summary.latest_chapter_title.is_none());
    }

    /// 本地未下载的章节即使在元数据里存在，也算“缺章节”。
    #[test]
    fn summarize_counts_unfinished_local_chapters() {
        let local = comic_with(1, &[(100, "第1话", true), (101, "第2话", false)]);
        let remote = comic_with(1, &[(100, "第1话", false), (101, "第2话", false)]);
        assert_eq!(summarize(&remote, &local).missing_chapters, 1);
    }

    /// 冷却时间按剩余秒数递减，没有记录时不限制。
    #[test]
    fn cooldown_remaining_stays_within_range() {
        assert_eq!(cooldown_remaining(None, 600, 1_000), 0);
        assert_eq!(cooldown_remaining(Some(1_000), 600, 1_000), 600);
        assert_eq!(cooldown_remaining(Some(1_000), 600, 1_300), 300);
        assert_eq!(cooldown_remaining(Some(1_000), 600, 1_600), 0);
        assert_eq!(cooldown_remaining(Some(1_000), 0, 1_000), 0);
    }

    /// 候选按最久未检查优先，未到间隔的被跳过，批次上限生效。
    #[test]
    fn select_candidates_rotates_and_limits_batch() {
        let downloaded = vec![
            comic_with(1, &[]),
            comic_with(2, &[]),
            comic_with(3, &[]),
            comic_with(4, &[]),
        ];
        let mut checked_at = HashMap::new();
        checked_at.insert(1, 1_000);
        checked_at.insert(2, 500);
        checked_at.insert(3, 900);
        // 漫画 4 从未检查过，应排在最前。
        let (selected, skipped) = select_candidates(&downloaded, &checked_at, 600, 1_200, 2);
        assert_eq!(skipped, 2, "1 和 3 距上次检查不足 600 秒");
        assert_eq!(selected, vec![4, 2]);
    }

    /// 全部都在间隔内时返回空列表并把跳过数报出来。
    #[test]
    fn select_candidates_can_be_empty() {
        let downloaded = vec![comic_with(1, &[])];
        let mut checked_at = HashMap::new();
        checked_at.insert(1, 1_000);
        let (selected, skipped) = select_candidates(&downloaded, &checked_at, 600, 1_100, 10);
        assert!(selected.is_empty());
        assert_eq!(skipped, 1);
    }

    /// 批次为 0 时按至少 1 本处理，避免配置错误导致永远不检查。
    #[test]
    fn select_candidates_always_checks_one() {
        let downloaded = vec![comic_with(1, &[]), comic_with(2, &[])];
        let (selected, _) = select_candidates(&downloaded, &HashMap::new(), 0, 0, 0);
        assert_eq!(selected.len(), 1);
    }

    /// 结果结构把缺章节转换成“有更新”标记。
    #[test]
    fn build_status_maps_update_flag() {
        let summary = UpdateSummary {
            remote_chapters: 3,
            local_chapters: 1,
            missing_chapters: 2,
            latest_chapter_title: Some("第3话".to_string()),
        };
        let status = build_status(7, 100, &summary, None);
        assert!(status.has_update);
        assert_eq!(status.missing_chapters, 2);
        assert_eq!(status.latest_chapter_title.as_deref(), Some("第3话"));
    }
}
#[cfg(test)]
mod mock_site_tests {
    use std::time::Duration;

    use jmcomic_core::responses::{GetComicRespData, SeriesRespData};

    use super::*;
    use crate::{
        state::JobKind,
        test_support::{seed_comic_for_routes, MockServer},
    };

    /// 构造指定漫画的详情响应。
    fn album(comic_id: i64, chapters: &[i64]) -> serde_json::Value {
        let data = GetComicRespData {
            id: comic_id,
            name: format!("桩漫画{comic_id}"),
            series: chapters
                .iter()
                .enumerate()
                .map(|(index, id)| SeriesRespData {
                    id: id.to_string(),
                    name: format!("第{}话", index + 1),
                    sort: (index + 1).to_string(),
                })
                .collect(),
            ..Default::default()
        };
        serde_json::to_value(data).unwrap()
    }

    /// 等待更新检查结果达到预期条数。
    async fn wait_statuses(
        mock: &MockServer,
        expected: usize,
    ) -> Vec<crate::db::ComicUpdateStatus> {
        for _ in 0..200 {
            let statuses = mock.server.db.update_status_all().unwrap_or_default();
            if statuses.len() >= expected {
                return statuses;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("等待更新检查结果超时"); // coverage-exclude: 测试辅助等待超时断言
    }

    #[tokio::test]
    async fn manual_check_records_updates_and_errors() {
        let mock = MockServer::new();
        let state = mock.state();
        // 一本有新增章节，一本上游请求失败。
        seed_comic_for_routes(&mock.server, 101);
        seed_comic_for_routes(&mock.server, 102);
        mock.site
            .set_data_for_query_id("/album", 101, album(101, &[1, 2]));
        mock.site
            .set_status("/album", 400, r#"{"code":400,"data":""}"#);

        trigger_manual_check(&state, true).await.expect("触发检查");
        let statuses = wait_statuses(&mock, 2).await;
        let updated = statuses
            .iter()
            .find(|status| status.comic_id == 101)
            .expect("有更新的记录");
        assert!(updated.has_update);
        assert_eq!(updated.missing_chapters, 1);
        let failed = statuses
            .iter()
            .find(|status| status.comic_id == 102)
            .expect("失败的记录");
        assert!(failed.error.is_some());
        assert!(!failed.has_update);
    }

    #[tokio::test]
    async fn manual_check_enforces_cooldown_conflict_and_force() {
        let mock = MockServer::new();
        let state = mock.state();
        seed_comic_for_routes(&mock.server, 111);
        mock.site
            .set_data_for_query_id("/album", 111, album(111, &[1]));

        // 占住任务名额时直接冲突。
        let guard = state
            .background
            .try_acquire(JobKind::CheckComicUpdates)
            .expect("占位成功");
        let busy = trigger_manual_check(&state, true)
            .await
            .expect_err("应当冲突");
        assert_eq!(busy.code, "job_running");
        drop(guard);

        // 库存任务正在跑时也不允许同时检查。
        let scan = state
            .background
            .try_acquire(JobKind::SiteScan)
            .expect("占位成功");
        let busy = trigger_manual_check(&state, true)
            .await
            .expect_err("应当冲突");
        assert_eq!(busy.code, "job_running");
        drop(scan);

        trigger_manual_check(&state, true).await.expect("强制检查");
        wait_statuses(&mock, 1).await;
        // 冷却期内非强制检查被拒绝，force 可以绕过。
        let cooldown = trigger_manual_check(&state, false)
            .await
            .expect_err("冷却未到");
        assert_eq!(cooldown.code, "check_cooldown");
        trigger_manual_check(&state, true)
            .await
            .expect("force 忽略冷却");
    }

    #[tokio::test]
    async fn auto_check_respects_interval_and_audits_skips() {
        let mock = MockServer::new();
        let state = mock.state();
        seed_comic_for_routes(&mock.server, 121);
        mock.site
            .set_data_for_query_id("/album", 121, album(121, &[1]));

        // 默认 0 小时：直接返回，不触发任何检查。
        auto_check_if_due(&state).await;
        assert!(mock.server.db.update_status_all().unwrap().is_empty());

        let mut config = state.app.config_ref().read().clone();
        config.comic_update_check_auto_hours = 1;
        state.app.replace_config(config);

        auto_check_if_due(&state).await;
        wait_statuses(&mock, 1).await;
        let checked_at = state
            .db
            .app_state_get(AUTO_CHECK_STATE_KEY)
            .unwrap()
            .expect("记录检查时间");

        // 刚检查过，间隔未到不再触发。
        let before = mock.site.count("/album");
        auto_check_if_due(&state).await;
        assert_eq!(mock.site.count("/album"), before);

        // 把上次检查时间改到很久以前，并占住任务名额，验证审计记录只写一次。
        state.db.app_state_set(AUTO_CHECK_STATE_KEY, "1").unwrap();
        let guard = state
            .background
            .try_acquire(JobKind::CheckComicUpdates)
            .expect("占位成功");
        auto_check_if_due(&state).await;
        let audited = state
            .db
            .app_state_get(AUTO_CHECK_AUDIT_KEY)
            .unwrap()
            .expect("写入审计时间");
        auto_check_if_due(&state).await;
        assert_eq!(
            state.db.app_state_get(AUTO_CHECK_AUDIT_KEY).unwrap(),
            Some(audited)
        );
        drop(guard);
        assert!(checked_at.parse::<i64>().is_ok());

        // 后台定时器可以直接挂到当前运行时上。
        spawn_auto_check(state.clone());
    }

    #[test]
    fn build_status_marks_update_when_chapters_missing() {
        let summary = UpdateSummary {
            remote_chapters: 3,
            local_chapters: 1,
            missing_chapters: 2,
            latest_chapter_title: Some("第3话".to_string()),
        };
        let status = build_status(9, 100, &summary, None);
        assert!(status.has_update);
        assert_eq!(status.missing_chapters, 2);
        assert_eq!(status.latest_chapter_title.as_deref(), Some("第3话"));

        let unchanged = build_status(9, 100, &summary, Some("boom".to_string()));
        assert!(unchanged.has_update);
        assert_eq!(unchanged.error.as_deref(), Some("boom"));
    }
}
