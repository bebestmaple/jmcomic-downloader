//! 测试夹具：临时目录 + 真实 `AppHandle`。
//!
//! 核心库的多数逻辑都挂在 `AppHandle` 上（配置、扫描缓存、导出锁），
//! 用一个临时数据目录构造真实的句柄，比手写 mock 更能覆盖实际路径。

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use tempfile::TempDir;

use crate::{
    app::AppHandle,
    config::{ApiDomainMode, Config},
    paths::AppPaths,
    types::DownloadFormat,
};

/// core 测试夹具，持有临时目录和真实应用句柄。
pub struct TestApp {
    _dir: TempDir,
    // `AppHandle` 构造时会 `tokio::spawn` 后台任务，必须有一个存活的运行时。
    _runtime: tokio::runtime::Runtime,
    /// 临时应用路径。
    pub paths: AppPaths,
    /// 真实应用句柄。
    pub app: AppHandle,
}

impl Default for TestApp {
    /// 创建默认测试运行环境。
    fn default() -> Self {
        Self::new()
    }
}

impl TestApp {
    /// 创建带独立临时目录的测试环境。
    pub fn new() -> Self {
        Self::with_config(|_| {})
    }

    /// 允许测试在构造句柄前调整配置，例如关闭扫描缓存让断言稳定。
    pub fn with_config(mut customize: impl FnMut(&mut Config)) -> Self {
        let dir = tempfile::tempdir().expect("创建临时目录");
        let paths = paths_for(dir.path());
        paths.create_dirs().expect("创建数据目录");
        let mut config = Config::default_for(&paths);
        // 测试里文件变更频繁，默认关掉扫描缓存，需要验证缓存的用例自己打开。
        config.dir_scan_cache_ttl_sec = 0;
        customize(&mut config);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("创建 tokio 运行时");
        let app = {
            let _guard = runtime.enter();
            AppHandle::new(paths.clone(), config)
        };
        Self {
            _dir: dir,
            _runtime: runtime,
            paths,
            app,
        }
    }

    /// 在测试自带的运行时上阻塞执行异步逻辑。
    ///
    /// 用例用 `#[test]` 而不是 `#[tokio::test]`，才能在结束时安全释放夹具里的运行时。
    pub fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self._runtime.block_on(future)
    }

    /// 返回测试数据根目录。
    pub fn root(&self) -> &Path {
        &self.paths.data_dir
    }

    /// 返回测试下载目录。
    pub fn download_dir(&self) -> &Path {
        &self.paths.download_dir
    }

    /// 返回测试导出目录。
    pub fn export_dir(&self) -> &Path {
        &self.paths.export_dir
    }

    /// 写入一个文件，自动创建父目录，返回绝对路径。
    pub fn write(&self, relative: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.paths.data_dir.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建父目录");
        }
        fs::write(&path, contents).expect("写入文件");
        path
    }

    /// 在测试根目录下创建子目录并返回路径。
    pub fn mkdir(&self, relative: &str) -> PathBuf {
        let path = self.paths.data_dir.join(relative);
        fs::create_dir_all(&path).expect("创建目录");
        path
    }
}

/// 图片 CDN 是进程级改写，用到桩服务的用例需要串行持有这把锁。
pub(crate) static IMAGE_BASE_LOCK: Mutex<()> = Mutex::new(());

/// 图片 CDN 指向桩服务期间的守卫，释放时恢复默认域名。
pub struct ImageBaseGuard {
    /// 串行化进程级改写的互斥锁。
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Drop for ImageBaseGuard {
    /// 恢复默认图片域名，避免影响后续用例。
    fn drop(&mut self) {
        crate::jm_client::set_test_image_base(None);
    }
}

/// 把图片 CDN 指向桩服务，直到返回的守卫被释放。
pub fn pin_image_base(site: &MockJmSite) -> ImageBaseGuard {
    let guard = IMAGE_BASE_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    crate::jm_client::set_test_image_base(Some(&site.base_url()));
    ImageBaseGuard { _lock: guard }
}

/// 指向本地桩服务的测试环境：独立临时目录 + 可自定义响应的 JM 桩服务。
pub struct MockEnv {
    /// 应用夹具。
    pub app: TestApp,
    /// 本地桩服务。
    pub site: MockJmSite,
    /// 保证同一时刻只有一个用例改写图片域名。
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl MockEnv {
    /// 创建指向桩服务的测试环境，默认关闭封面下载和下载间隔，便于快速断言。
    pub fn new() -> Self {
        let guard = IMAGE_BASE_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let site = MockJmSite::start();
        let base = site.base_url();
        let app = TestApp::with_config(|config| {
            config.api_domain_mode = ApiDomainMode::Custom;
            config.custom_api_domain = base.clone();
            config.proxy_mode = crate::types::ProxyMode::NoProxy;
            config.download_format = DownloadFormat::Jpeg;
            config.should_download_cover = false;
            config.chapter_download_interval_sec = 0;
            config.img_download_interval_sec = 0;
        });
        crate::jm_client::set_test_image_base(Some(&site.base_url()));
        Self {
            app,
            site,
            _guard: guard,
        }
    }
}

impl Default for MockEnv {
    /// 使用默认桩服务创建环境。
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Deref for MockEnv {
    type Target = TestApp;

    /// 直接访问底层应用夹具。
    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

/// 基于指定根目录构造测试路径集合。
pub fn paths_for(root: &Path) -> AppPaths {
    AppPaths {
        data_dir: root.to_path_buf(),
        download_dir: root.join("downloads"),
        export_dir: root.join("exports"),
        temp_dir: root.join("tmp"),
        logs_dir: root.join("logs"),
        db_path: root.join("db/jmcomic.sqlite"),
        secrets_dir: root.join("secrets"),
        static_dir: root.join("dist"),
    }
}

/// 生成一本漫画的元数据 JSON，章节只填必要字段。
pub fn comic_json(id: i64, name: &str, chapter_ids: &[i64]) -> String {
    let chapters: Vec<String> = chapter_ids
        .iter()
        .enumerate()
        .map(|(index, chapter_id)| {
            format!(
                r#"{{"chapterId":{chapter_id},"chapterTitle":"第{}话","order":{}}}"#,
                index + 1,
                index + 1
            )
        })
        .collect();
    format!(
        r#"{{"id":{id},"name":"{name}","addtime":"2024-01-01","description":"简介",
        "total_views":"1","likes":"2","chapterInfos":[{}],"series_id":"0",
        "comment_total":"0","author":["作者"],"tags":["标签"],"works":[],"actors":[],
        "related_list":[],"liked":false,"is_favorite":false,"is_aids":false}}"#,
        chapters.join(",")
    )
}
/// 本地 JM 桩服务：用真实 HTTP 响应模拟上游，覆盖登录、搜索、章节、图片下载等链路。
///
/// 所有 JSON 接口都按 JM 规则加密 `data` 字段，因此客户端走的是生产代码路径，
/// 不需要为测试单独开分支。图片接口按扩展名返回可解码的图片字节。
/// 服务跑在独立系统线程上，因此同步测试与异步测试都可以直接使用。
pub struct MockJmSite {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
    routes: Arc<Mutex<HashMap<String, MockRoute>>>,
    images: Arc<Mutex<Vec<String>>>,
    scramble_id: Arc<Mutex<i64>>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

/// 桩服务里一条路由的响应内容。
#[derive(Clone)]
enum MockRoute {
    /// 加密后的 JSON 数据（明文在此，按请求的 ts 加密）。
    Data(serde_json::Value),
    /// 原样返回的文本。
    Raw(String),
    /// 按请求 ts 加密的明文，用于构造解密成功但内容非法的响应。
    Plain(String),
    /// 指定状态码与文本。
    Status(u16, String),
    /// 按顺序轮换的响应，用于验证需要多次不同结果的流程。
    Sequence(Arc<Mutex<(Vec<MockRoute>, usize)>>),
}

/// 一张 1x1 的透明 GIF，用于验证 GIF 原样保存。
pub const TINY_GIF: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xFF, 0xFF, 0xFF, 0x21, 0xF9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2C, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3B,
];

impl MockJmSite {
    /// 启动桩服务；默认提供章节、模板、图片接口，其余路由按需注册。
    pub fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定桩服务端口");
        listener.set_nonblocking(true).expect("设置非阻塞");
        let base = format!("http://{}", listener.local_addr().expect("读取端口"));
        let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let routes: Arc<Mutex<HashMap<String, MockRoute>>> = Arc::new(Mutex::new(HashMap::new()));
        let images: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![
            "0001.webp".to_string(),
            "0002.webp".to_string(),
            "0003.gif".to_string(),
            "说明.txt".to_string(),
        ]));
        let scramble_id: Arc<Mutex<i64>> = Arc::new(Mutex::new(220_980));
        let stop = Arc::new(AtomicBool::new(false));

        let worker = {
            let requests = Arc::clone(&requests);
            let routes = Arc::clone(&routes);
            let images = Arc::clone(&images);
            let scramble_id = Arc::clone(&scramble_id);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let requests = Arc::clone(&requests);
                            let routes = Arc::clone(&routes);
                            let images = Arc::clone(&images);
                            let scramble_id = Arc::clone(&scramble_id);
                            std::thread::spawn(move || {
                                let _ = serve_mock_connection(
                                    stream,
                                    requests,
                                    routes,
                                    images,
                                    scramble_id,
                                );
                            });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })
        };

        Self {
            base,
            requests,
            routes,
            images,
            scramble_id,
            stop,
            worker: Some(worker),
        }
    }

    /// 桩服务基础地址，可直接写入自定义 API 域名。
    pub fn base_url(&self) -> String {
        self.base.clone()
    }

    /// 设置某个路径返回的 JSON 数据（会自动按 JM 规则加密）。
    pub fn set_data(&self, path: &str, data: serde_json::Value) {
        self.routes
            .lock()
            .expect("桩服务路由锁")
            .insert(path.to_string(), MockRoute::Data(data));
    }

    /// 设置某个路径返回的原始文本。
    pub fn set_raw(&self, path: &str, body: &str) {
        self.routes
            .lock()
            .expect("桩服务路由锁")
            .insert(path.to_string(), MockRoute::Raw(body.to_string()));
    }

    /// 设置某个路径返回“可解密但内容非法”的响应。
    pub fn set_plaintext(&self, path: &str, plaintext: &str) {
        self.routes.lock().expect("桩服务路由锁").insert(
            path.to_string(),
            MockRoute::Plain(plaintext.to_string()),
        );
    }

    /// 设置某个路径按顺序轮换返回多个响应，用完后重复最后一个。
    fn set_sequence(&self, path: &str, routes: Vec<MockRoute>) {
        self.routes.lock().expect("桩服务路由锁").insert(
            path.to_string(),
            MockRoute::Sequence(Arc::new(Mutex::new((routes, 0)))),
        );
    }

    /// 为带 `id` 查询参数的接口单独设置响应（例如按漫画 ID 返回不同详情）。
    pub fn set_data_for_query_id(&self, path: &str, id: i64, data: serde_json::Value) {
        self.set_data(&format!("{path}?id={id}"), data);
    }

    /// 设置某个路径按顺序轮换返回多个加密 JSON 响应。
    pub fn set_sequence_data(&self, path: &str, values: Vec<serde_json::Value>) {
        let routes = values.into_iter().map(MockRoute::Data).collect();
        self.set_sequence(path, routes);
    }

    /// 设置某个路径返回指定状态码与文本。
    pub fn set_status(&self, path: &str, status: u16, body: &str) {
        self.routes.lock().expect("桩服务路由锁").insert(
            path.to_string(),
            MockRoute::Status(status, body.to_string()),
        );
    }

    /// 设置章节图片清单。
    pub fn set_images(&self, images: &[&str]) {
        *self.images.lock().expect("桩服务图片锁") =
            images.iter().map(|name| (*name).to_string()).collect();
    }

    /// 设置模板里返回的 scramble id。
    pub fn set_scramble_id(&self, value: i64) {
        *self.scramble_id.lock().expect("桩服务打散锁") = value;
    }

    /// 返回收到的请求行列表。
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("桩服务请求锁").clone()
    }

    /// 统计某个路径被请求的次数。
    pub fn count(&self, path: &str) -> usize {
        self.requests
            .lock()
            .expect("桩服务请求锁")
            .iter()
            .filter(|line| {
                line.split_whitespace()
                    .nth(1)
                    .is_some_and(|target| {
                        target
                            .split('?')
                            .next()
                            .is_some_and(|route| route == path)
                    })
            })
            .count()
    }
}

impl Drop for MockJmSite {
    /// 停止桩服务线程。
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// 读取一条 HTTP 请求并写回桩服务响应。
fn serve_mock_connection(
    mut stream: std::net::TcpStream,
    requests: Arc<Mutex<Vec<String>>>,
    routes: Arc<Mutex<HashMap<String, MockRoute>>>,
    images: Arc<Mutex<Vec<String>>>,
    scramble_id: Arc<Mutex<i64>>,
) -> std::io::Result<()> {
    use std::io::{Read, Write};

    stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut data = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        if let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        data.extend_from_slice(&chunk[..read]);
    };
    let header = String::from_utf8_lossy(&data[..header_end]).to_string();
    let content_length = header
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while data.len() < header_end + 4 + content_length {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..read]);
    }

    let request_line = header.lines().next().unwrap_or_default().to_string();
    requests
        .lock()
        .expect("桩服务请求锁")
        .push(request_line.clone());
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    let route_path = path.split('?').next().unwrap_or(path);
    let ts = header
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("tokenparam")
                .then(|| value.trim().split(',').next()?.parse::<u64>().ok())
                .flatten()
        })
        .unwrap_or(0);

    let query = path.split_once('?').map(|(_, query)| query).unwrap_or("");
    let route_key = format!("{route_path}?{query}");
    let id_key = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("id="))
        .map(|id| format!("{route_path}?id={id}"));
    let matched = {
        let routes = routes.lock().expect("桩服务路由锁");
        routes
            .get(&route_key)
            .or_else(|| id_key.as_ref().and_then(|key| routes.get(key)))
            .or_else(|| routes.get(route_path))
            .cloned()
    };
    let (status, body): (u16, Vec<u8>) = if let Some(route) = matched
    {
        match route {
            MockRoute::Data(value) => {
                let plaintext = serde_json::to_string(&value).unwrap_or_default();
                let encrypted = crate::jm_client::encrypt_jm_payload(ts, &plaintext);
                let body = serde_json::json!({"code": 200, "data": encrypted, "errorMsg": ""});
                (200, body.to_string().into_bytes())
            }
            MockRoute::Raw(body) => (200, body.into_bytes()),
            MockRoute::Sequence(sequence) => {
                let next = {
                    let mut sequence = sequence.lock().expect("桩服务序列锁");
                    let index = sequence.1.min(sequence.0.len().saturating_sub(1));
                    sequence.1 += 1;
                    sequence.0.get(index).cloned()
                };
                match next {
                    Some(MockRoute::Data(value)) => {
                        let plaintext = serde_json::to_string(&value).unwrap_or_default();
                        let encrypted = crate::jm_client::encrypt_jm_payload(ts, &plaintext);
                        let body =
                            serde_json::json!({"code": 200, "data": encrypted, "errorMsg": ""});
                        (200, body.to_string().into_bytes())
                    }
                    Some(MockRoute::Raw(body)) => (200, body.into_bytes()),
                    Some(MockRoute::Plain(plaintext)) => {
                        let encrypted = crate::jm_client::encrypt_jm_payload(ts, &plaintext);
                        let body =
                            serde_json::json!({"code": 200, "data": encrypted, "errorMsg": ""});
                        (200, body.to_string().into_bytes())
                    }
                    Some(MockRoute::Status(status, body)) => (status, body.into_bytes()),
                    // 序列里不再嵌套序列，遇到时按 404 处理。
                    Some(MockRoute::Sequence(_)) | None => (404, b"not found".to_vec()),
                }
            }
            MockRoute::Plain(plaintext) => {
                let encrypted = crate::jm_client::encrypt_jm_payload(ts, &plaintext);
                let body = serde_json::json!({"code": 200, "data": encrypted, "errorMsg": ""});
                (200, body.to_string().into_bytes())
            }
            MockRoute::Status(status, body) => (status, body.into_bytes()),
        }
    } else if route_path == "/chapter" {
        let list = images.lock().expect("桩服务图片锁").clone();
        let chapter = serde_json::json!({
            "id": 1,
            "series": [{"id": "1", "name": "第1话", "sort": "1"}],
            "tags": "标签",
            "name": "第1话",
            "images": list,
            "addtime": "2024-01-01",
            "series_id": "1",
            "is_favorite": false,
            "liked": false
        });
        let encrypted = crate::jm_client::encrypt_jm_payload(
            ts,
            &serde_json::to_string(&chapter).unwrap_or_default(),
        );
        let body = serde_json::json!({"code": 200, "data": encrypted, "errorMsg": ""});
        (200, body.to_string().into_bytes())
    } else if route_path == "/chapter_view_template" {
        let scramble = *scramble_id.lock().expect("桩服务打散锁");
        (
            200,
            format!("<html>var scramble_id = {scramble};</html>").into_bytes(),
        )
    } else if route_path.starts_with("/media/photos/") || route_path.starts_with("/media/albums/")
    {
        (200, mock_image_bytes(route_path))
    } else {
        (404, b"not found".to_vec())
    };

    let response = format!(
        "HTTP/1.1 {status} Mock\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

/// 按扩展名生成可解码的图片字节。
fn mock_image_bytes(path: &str) -> Vec<u8> {
    if path.ends_with(".gif") {
        return TINY_GIF.to_vec();
    }
    // PNG 编码器一定可用；扩展名只是决定下载器走 webp/gif 分支。
    let image = image::RgbImage::from_pixel(8, 8, image::Rgb([20, 40, 60]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("生成桩图片");
    bytes
}

/// 深度覆盖：夹具辅助方法与图片域名守卫。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;

    /// 夹具的文件、目录、阻塞执行与路径访问器都可用。
    #[test]
    fn 夹具辅助方法可用() {
        let app = TestApp::new();
        let file = app.write("子目录/文件.txt", "内容".as_bytes());
        assert!(file.exists());
        let dir = app.mkdir("另一个子目录");
        assert!(dir.is_dir());
        assert_eq!(app.block_on(async { 1 + 1 }), 2);
        assert!(app.root().is_dir());
        assert!(app.download_dir().is_dir());
        assert!(app.export_dir().is_dir());
        assert!(TestApp::default().root().is_dir());
    }

    /// 桩服务辅助方法可用，图片域名守卫能正确还原。
    #[test]
    fn 桩服务辅助方法可用() {
        let site = MockJmSite::start();
        site.set_data("/数据", serde_json::json!({"值": 1}));
        site.set_status("/错误", 500, "boom");
        site.set_sequence_data(
            "/序列",
            vec![serde_json::json!({"n": 1}), serde_json::json!({"n": 2})],
        );
        site.set_images(&["1.jpg", "2.jpg"]);
        site.set_scramble_id(123);
        assert!(site.base_url().starts_with("http://"));
        let _ = site.requests();
        let _ = site.count("/数据");
        let _ = MockEnv::default();

        {
            let _guard = pin_image_base(&site);
            assert!(crate::jm_client::cover_url(1).starts_with(&site.base_url()));
        }
        assert!(crate::jm_client::cover_url(1).starts_with("https://"));
    }
}
