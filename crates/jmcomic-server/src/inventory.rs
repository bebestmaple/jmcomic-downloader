//! 本地库存列表缓存、后台刷新与下载/导出事件失效监听。
//!
//! 库存页每次进入都会请求 `GET /api/v1/downloaded`。直接扫描 NAS 上的整个下载目录
//! 需要递归找元数据、读取全部 JSON 并解析章节目录，低配设备或网络存储上会明显卡顿。
//! 这里缓存预序列化后的 JSON：命中时直接返回；TTL 过期或收到失效通知时先返回旧快照，
//! 再由单飞后台线程刷新，前端通过响应头 `x-inventory-stale` 决定是否轮询新结果。

use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use axum::body::Bytes;
use jmcomic_core::{
    events::{CoreEvent, DownloadEvent, Event as CoreEventTrait, ExportCbzEvent, ExportPdfEvent},
    AppHandle,
};

/// 库存响应是否来自旧快照、且服务端正在后台刷新的响应头。
pub const INVENTORY_STALE_HEADER: &str = "x-inventory-stale";

/// 库存列表构建函数，生产环境扫描下载目录，测试可注入受控实现。
type InventoryLoader = Arc<dyn Fn(&AppHandle) -> Bytes + Send + Sync>;

/// 库存列表缓存。
#[derive(Clone)]
pub struct InventoryCache {
    /// 共享缓存状态。
    inner: Arc<InventoryCacheInner>,
}

/// 缓存内部共享状态。
struct InventoryCacheInner {
    /// 库存 JSON 构建器。
    loader: InventoryLoader,
    /// 互斥保护的缓存数据与刷新标记。
    state: Mutex<InventoryState>,
    /// 首次加载或后台刷新完成时唤醒等待者。
    ready: Condvar,
}

/// 缓存数据与刷新状态。
struct InventoryState {
    /// 最近一次成功构建的快照。
    snapshot: Option<InventorySnapshot>,
    /// 是否有刷新线程正在进行。
    refreshing: bool,
    /// 失效代数：失效时递增，用来丢弃失效前启动的刷新结果。
    generation: u64,
    /// 是否收到过失效通知且尚未生成新快照。
    dirty: bool,
}

/// 一份预序列化后的库存快照。
struct InventorySnapshot {
    /// 快照生成时间。
    computed_at: Instant,
    /// 序列化后的漫画列表 JSON。
    body: Bytes,
}

impl Default for InventoryCache {
    /// 创建空缓存。
    fn default() -> Self {
        Self::new()
    }
}

impl InventoryCache {
    /// 创建空库存缓存。
    pub fn new() -> Self {
        Self::with_loader(Arc::new(load_inventory_body))
    }

    /// 使用指定构建函数创建缓存，便于测试控制扫描时序。
    fn with_loader(loader: InventoryLoader) -> Self {
        Self {
            inner: Arc::new(InventoryCacheInner {
                loader,
                state: Mutex::new(InventoryState {
                    snapshot: None,
                    refreshing: false,
                    generation: 0,
                    dirty: false,
                }),
                ready: Condvar::new(),
            }),
        }
    }

    /// 标记库存已变化：保留旧快照供立即响应，同时让下一次读取触发后台刷新。
    ///
    /// 删除漫画、创建下载任务、下载完成、导出完成或扫描配置变化后调用。
    pub fn invalidate(&self) {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()); // coverage-exclude: Mutex 中毒仅在持锁线程 panic 时发生
        state.generation = state.generation.wrapping_add(1);
        state.dirty = true;
        self.inner.ready.notify_all();
    }

    /// 读取库存 JSON，返回 `(响应字节, 是否正在后台刷新旧快照)`。
    ///
    /// `ttl` 为 0 时禁用缓存，直接同步扫描，便于测试与显式关闭目录缓存的场景。
    /// 首次没有快照时同步扫描一次；已有快照但过期或已失效时立即返回旧快照，
    /// 并在后台单飞刷新，避免每次进入库存页都阻塞等待整库扫描。
    pub fn get_or_load(&self, app: &AppHandle, ttl: Duration) -> (Bytes, bool) {
        if ttl.is_zero() {
            return (load_inventory_body(app), false);
        }

        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()); // coverage-exclude: Mutex 中毒仅在持锁线程 panic 时发生
        loop {
            if let Some(cached) = &state.snapshot {
                let stale = state.dirty || cached.computed_at.elapsed() >= ttl;
                let body = cached.body.clone();
                if stale && !state.refreshing {
                    state.refreshing = true;
                    let generation = state.generation;
                    let inner = Arc::clone(&self.inner);
                    let loader = Arc::clone(&self.inner.loader);
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let body = loader(&app);
                        let mut guard = inner
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()); // coverage-exclude: Mutex 中毒仅在持锁线程 panic 时发生
                                                                               // 扫描期间若再次失效（例如又完成一章下载），丢弃本次结果，
                                                                               // 让下一次请求继续基于旧快照刷新，避免旧数据覆盖新快照。
                        if guard.generation == generation {
                            guard.snapshot = Some(InventorySnapshot {
                                computed_at: Instant::now(),
                                body,
                            });
                            guard.dirty = false;
                        }
                        guard.refreshing = false;
                        inner.ready.notify_all();
                    });
                }
                return (body, stale);
            }

            if state.refreshing {
                state = self
                    .inner
                    .ready
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner()); // coverage-exclude: Mutex 中毒仅在持锁线程 panic 时发生
                continue;
            }

            state.refreshing = true;
            let generation = state.generation;
            let loader = Arc::clone(&self.inner.loader);
            drop(state);
            let body = loader(app);
            let mut guard = self
                .inner
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()); // coverage-exclude: Mutex 中毒仅在持锁线程 panic 时发生
            let unchanged = guard.generation == generation;
            if unchanged {
                guard.snapshot = Some(InventorySnapshot {
                    computed_at: Instant::now(),
                    body: body.clone(),
                });
                guard.dirty = false;
            }
            guard.refreshing = false;
            self.inner.ready.notify_all();
            if unchanged {
                return (body, false);
            }
            // 首次扫描期间缓存被失效，丢弃旧结果后重试，确保返回的首次结果不会过期。
            state = guard;
        }
    }
}

/// 扫描下载目录并把库存列表序列化为 JSON 字节。
fn load_inventory_body(app: &AppHandle) -> Bytes {
    let comics = crate::routes::get_downloaded_comics_inner(app);
    // Comic 只包含常规字符串、数字、布尔与数组，序列化不会失败；兜底空数组避免请求崩溃。
    let body = serde_json::to_vec(&comics).unwrap_or_else(|_| b"[]".to_vec()); // coverage-exclude: 内存结构序列化失败不可达
    Bytes::from(body)
}

/// 判断一个核心事件是否可能改变库存列表内容。
///
/// 创建下载任务会写入漫画元数据；章节下载完成会写入章节元数据与图片；
/// CBZ/PDF 导出结束会更新章节的导出标记，这些都需要让库存缓存失效。
pub fn inventory_changed_by_event(event: &CoreEvent) -> bool {
    match event.event.as_str() {
        DownloadEvent::NAME => serde_json::from_value::<DownloadEvent>(event.data.clone())
            .is_ok_and(|event| match event {
                DownloadEvent::TaskCreate { .. } => true,
                DownloadEvent::TaskUpdate { state, .. } => state
                    == jmcomic_core::downloader::download_task_state::DownloadTaskState::Completed,
                DownloadEvent::Speed { .. }
                | DownloadEvent::Sleeping { .. }
                | DownloadEvent::TaskDelete { .. } => false,
            }),
        ExportCbzEvent::NAME => serde_json::from_value::<ExportCbzEvent>(event.data.clone())
            .is_ok_and(|event| matches!(event, ExportCbzEvent::End { .. })),
        ExportPdfEvent::NAME => serde_json::from_value::<ExportPdfEvent>(event.data.clone())
            .is_ok_and(|event| {
                matches!(
                    event,
                    ExportPdfEvent::CreateEnd { .. } | ExportPdfEvent::MergeEnd { .. }
                )
            }),
        _ => false,
    }
}

/// 启动后台监听：下载完成或导出结束等事件发生时自动失效库存缓存。
pub fn spawn_inventory_event_listener(cache: InventoryCache, app: AppHandle) {
    tokio::spawn(async move {
        let mut receiver = app.events().subscribe();
        loop {
            match receiver.recv().await {
                Ok(event) => {
                    if inventory_changed_by_event(&event) {
                        cache.invalidate();
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // 事件积压时可能错过完成事件，直接失效一次最稳妥。
                    cache.invalidate();
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break, // coverage-exclude: 应用事件总线随进程存活，不会在运行期关闭
            }
        }
    }); // coverage-exclude: 监听任务随进程长驻，正常测试不会自然结束
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestServer;
    use jmcomic_core::{
        downloader::download_task_state::DownloadTaskState,
        types::{ChapterInfo, Comic},
    };

    /// 在测试下载目录写入一本最小可读漫画元数据。
    fn write_comic(server: &TestServer, id: i64) {
        let dir = server.download_dir().join(format!("缓存测试漫画{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        let comic = Comic {
            id,
            name: format!("缓存测试漫画{id}"),
            comic_download_dir: Some(dir.clone()),
            ..Default::default()
        };
        std::fs::write(
            dir.join("元数据.json"),
            serde_json::to_string(&comic).unwrap(),
        )
        .unwrap();
    }

    /// 从库存响应体解析按 ID 升序排列的漫画列表，避免元数据同毫秒修改时间导致顺序不稳定。
    fn response_ids(body: &Bytes) -> Vec<i64> {
        let mut ids: Vec<i64> = serde_json::from_slice::<Vec<Comic>>(body)
            .unwrap()
            .into_iter()
            .map(|comic| comic.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// 构造广播事件，data 与 `EventBus::emit` 的序列化形态一致。
    fn make_event<T: serde::Serialize>(name: &'static str, payload: T) -> CoreEvent {
        CoreEvent {
            event: name.to_string(),
            data: serde_json::to_value(payload).unwrap(),
        }
    }

    /// 测试用例：首次加载同步扫描；TTL 内命中缓存；失效后先返回旧快照再后台刷新。
    #[test]
    fn 库存缓存命中失效与后台单飞刷新() {
        let server = TestServer::new();
        let cache = InventoryCache::new();
        let ttl = Duration::from_secs(60);
        write_comic(&server, 1);

        let (body, stale) = cache.get_or_load(&server.app, ttl);
        assert!(!stale);
        assert_eq!(response_ids(&body), vec![1]);

        write_comic(&server, 2);
        let (body, stale) = cache.get_or_load(&server.app, ttl);
        assert!(!stale, "TTL 内应命中缓存而不是重新扫描");
        assert_eq!(response_ids(&body), vec![1]);

        cache.invalidate();
        let (body, stale) = cache.get_or_load(&server.app, ttl);
        assert!(stale, "失效后应立即返回旧快照");
        assert_eq!(response_ids(&body), vec![1]);

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let (body, stale) = cache.get_or_load(&server.app, ttl);
            if !stale {
                assert_eq!(response_ids(&body), vec![1, 2]);
                break;
            }
            assert!(Instant::now() < deadline, "后台刷新超时");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// 测试用例：TTL 为 0 时绕过库存缓存，每次都同步重新扫描。
    #[test]
    fn ttl为零时每次同步扫描库存() {
        let server = TestServer::new();
        let cache = InventoryCache::new();
        write_comic(&server, 1);
        let (body, stale) = cache.get_or_load(&server.app, Duration::ZERO);
        assert!(!stale);
        assert_eq!(response_ids(&body), vec![1]);
        write_comic(&server, 2);
        let (body, stale) = cache.get_or_load(&server.app, Duration::ZERO);
        assert!(!stale);
        assert_eq!(response_ids(&body), vec![1, 2]);
    }

    /// 测试用例：只有创建任务、下载完成和导出结束会触发库存缓存失效。
    #[test]
    fn 事件失效判断覆盖下载与导出状态() {
        let chapter_info = ChapterInfo {
            chapter_id: 1,
            ..Default::default()
        };
        assert!(inventory_changed_by_event(&make_event(
            DownloadEvent::NAME,
            DownloadEvent::TaskCreate {
                state: DownloadTaskState::Pending,
                comic_id: 1,
                comic_name: "漫画".to_string(),
                chapter_info: Box::new(chapter_info),
                downloaded_img_count: 0,
                total_img_count: 0,
            }
        )));
        assert!(inventory_changed_by_event(&make_event(
            DownloadEvent::NAME,
            DownloadEvent::TaskUpdate {
                chapter_id: 1,
                state: DownloadTaskState::Completed,
                downloaded_img_count: 1,
                total_img_count: 1,
                error_reason: None,
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            DownloadEvent::NAME,
            DownloadEvent::TaskUpdate {
                chapter_id: 1,
                state: DownloadTaskState::Downloading,
                downloaded_img_count: 0,
                total_img_count: 1,
                error_reason: None,
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            DownloadEvent::NAME,
            DownloadEvent::Speed {
                speed: "1MB/s".to_string()
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            DownloadEvent::NAME,
            DownloadEvent::Sleeping {
                chapter_id: 1,
                remaining_sec: 3
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            DownloadEvent::NAME,
            DownloadEvent::TaskDelete { chapter_id: 1 }
        )));
        assert!(inventory_changed_by_event(&make_event(
            ExportCbzEvent::NAME,
            ExportCbzEvent::End {
                uuid: "u".to_string(),
                comic_id: 1,
                chapter_export_dir: std::path::PathBuf::from("/tmp")
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            ExportCbzEvent::NAME,
            ExportCbzEvent::Start {
                uuid: "u".to_string(),
                comic_title: "漫画".to_string(),
                total: 1
            }
        )));
        assert!(inventory_changed_by_event(&make_event(
            ExportPdfEvent::NAME,
            ExportPdfEvent::CreateEnd {
                uuid: "u".to_string(),
                comic_id: 1,
                chapter_export_dir: std::path::PathBuf::from("/tmp")
            }
        )));
        assert!(inventory_changed_by_event(&make_event(
            ExportPdfEvent::NAME,
            ExportPdfEvent::MergeEnd {
                uuid: "u".to_string(),
                comic_id: 1,
                chapter_export_dir: std::path::PathBuf::from("/tmp")
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            ExportPdfEvent::NAME,
            ExportPdfEvent::MergeStart {
                uuid: "u".to_string(),
                comic_title: "漫画".to_string(),
                total: 1
            }
        )));
        assert!(!inventory_changed_by_event(&make_event(
            "unknown-event",
            serde_json::json!({})
        )));
        assert!(!inventory_changed_by_event(&CoreEvent {
            event: DownloadEvent::NAME.to_string(),
            data: serde_json::json!({ "event": "不存在" }),
        }));
        assert!(!inventory_changed_by_event(&CoreEvent {
            event: ExportCbzEvent::NAME.to_string(),
            data: serde_json::json!({}),
        }));
        assert!(!inventory_changed_by_event(&CoreEvent {
            event: ExportPdfEvent::NAME.to_string(),
            data: serde_json::json!({}),
        }));
    }

    /// 测试用例：后台事件监听收到下载完成事件会失效库存缓存，无关事件不会。
    #[tokio::test]
    async fn 后台事件监听在任务完成时失效缓存() {
        let server = TestServer::new();
        let cache = InventoryCache::new();
        let ttl = Duration::from_secs(60);
        write_comic(&server, 1);
        let (_, stale) = cache.get_or_load(&server.app, ttl);
        assert!(!stale);

        spawn_inventory_event_listener(cache.clone(), server.app.clone());
        tokio::time::sleep(Duration::from_millis(30)).await;

        DownloadEvent::Speed {
            speed: "1MB/s".to_string(),
        }
        .emit(&server.app)
        .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !cache.get_or_load(&server.app, ttl).1,
            "速度事件不应触发库存缓存失效"
        );

        DownloadEvent::TaskUpdate {
            chapter_id: 1,
            state: DownloadTaskState::Completed,
            downloaded_img_count: 1,
            total_img_count: 1,
            error_reason: None,
        }
        .emit(&server.app)
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if cache.get_or_load(&server.app, ttl).1 {
                break;
            }
            assert!(Instant::now() < deadline, "下载完成事件未失效库存缓存");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// 测试用例：首次加载尚未完成时，并发请求在条件变量上等待并复用同一次扫描结果。
    #[test]
    fn 首次并发加载单飞且其余请求等待() {
        let server = TestServer::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
        let calls_in_loader = Arc::clone(&calls);
        let cache = InventoryCache::with_loader(Arc::new(move |_| {
            calls_in_loader.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            entered_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Bytes::from_static(b"[1]")
        }));
        let _default_cache = InventoryCache::default();
        let first_cache = cache.clone();
        let first_app = server.app.clone();
        let first = std::thread::spawn(move || {
            first_cache.get_or_load(&first_app, Duration::from_secs(60))
        });
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("首次扫描应进入加载函数");
        let second_cache = cache.clone();
        let second_app = server.app.clone();
        let second = std::thread::spawn(move || {
            second_cache.get_or_load(&second_app, Duration::from_secs(60))
        });
        std::thread::sleep(Duration::from_millis(40));
        release_tx.send(()).unwrap();
        let (first_body, first_stale) = first.join().unwrap();
        let (second_body, second_stale) = second.join().unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(!first_stale && !second_stale);
        assert_eq!(first_body, second_body);
    }

    /// 测试用例：首次扫描期间被失效时丢弃旧结果并重新扫描。
    #[test]
    fn 首次扫描期间失效会重试() {
        let server = TestServer::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
        let calls_in_loader = Arc::clone(&calls);
        let cache = InventoryCache::with_loader(Arc::new(move |_| {
            let call = calls_in_loader.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if call == 0 {
                entered_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
                Bytes::from_static(b"old")
            } else {
                Bytes::from_static(b"new")
            }
        }));
        let loader_cache = cache.clone();
        let app = server.app.clone();
        let worker =
            std::thread::spawn(move || loader_cache.get_or_load(&app, Duration::from_secs(60)));
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("首次扫描应进入加载函数");
        cache.invalidate();
        release_tx.send(()).unwrap();
        let (body, stale) = worker.join().unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(!stale);
        assert_eq!(body, Bytes::from_static(b"new"));
    }

    /// 测试用例：后台刷新期间再次失效会丢弃旧刷新结果，下一次请求重新刷新。
    #[test]
    fn 后台刷新期间再次失效会丢弃旧结果() {
        let server = TestServer::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
        let calls_in_loader = Arc::clone(&calls);
        let cache = InventoryCache::with_loader(Arc::new(move |_| {
            match calls_in_loader.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Bytes::from_static(b"v1"),
                1 => {
                    entered_tx.send(()).unwrap();
                    release_rx.lock().unwrap().recv().unwrap();
                    Bytes::from_static(b"v2")
                }
                _ => Bytes::from_static(b"v3"),
            }
        }));
        let ttl = Duration::from_secs(60);
        let (body, stale) = cache.get_or_load(&server.app, ttl);
        assert!(!stale);
        assert_eq!(body, Bytes::from_static(b"v1"));

        cache.invalidate();
        let (body, stale) = cache.get_or_load(&server.app, ttl);
        assert!(stale);
        assert_eq!(body, Bytes::from_static(b"v1"));
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("后台刷新应进入加载函数");

        // 后台扫描还没结束时又发生一次失效，旧刷新结果必须被丢弃。
        cache.invalidate();
        release_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let guard = cache.inner.state.lock().unwrap();
            if !guard.refreshing {
                assert!(guard.dirty, "失效标记应保留，等待下一次刷新");
                assert_eq!(
                    guard.snapshot.as_ref().unwrap().body,
                    Bytes::from_static(b"v1")
                );
                break;
            }
            drop(guard);
            assert!(Instant::now() < deadline, "后台刷新未结束");
            std::thread::sleep(Duration::from_millis(10));
        }

        let (body, stale) = cache.get_or_load(&server.app, ttl);
        assert!(stale);
        assert_eq!(body, Bytes::from_static(b"v1"));
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let (body, stale) = cache.get_or_load(&server.app, ttl);
            if !stale {
                assert_eq!(body, Bytes::from_static(b"v3"));
                break;
            }
            assert!(Instant::now() < deadline, "第二批后台刷新超时");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    /// 测试用例：事件接收端积压时兜底失效库存缓存。
    #[tokio::test]
    async fn 事件积压触发库存失效() {
        let server = TestServer::new();
        let cache = InventoryCache::new();
        let ttl = Duration::from_secs(60);
        write_comic(&server, 1);
        assert!(!cache.get_or_load(&server.app, ttl).1);

        spawn_inventory_event_listener(cache.clone(), server.app.clone());
        tokio::time::sleep(Duration::from_millis(30)).await;
        for _ in 0..2100 {
            DownloadEvent::Speed {
                speed: "1MB/s".to_string(),
            }
            .emit(&server.app)
            .unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if cache.get_or_load(&server.app, ttl).1 {
                break;
            }
            assert!(Instant::now() < deadline, "事件积压未触发库存失效");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
