//! 服务端集成测试夹具：临时数据目录 + 真实 SQLite + 真实路由。

use std::{path::PathBuf, sync::Arc, time::Instant};

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use jmcomic_core::{paths::AppPaths, AppHandle};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::{
    auth::AuthService,
    build_router,
    config_service::{ConfigCipher, ConfigService},
    db::Database,
    state::{BackgroundJobs, ServerState},
};

/// 测试管理员用户名。
pub const ADMIN_USER: &str = "admin";
/// 测试管理员密码。
pub const ADMIN_PASSWORD: &str = "test-password-123";

/// 服务端集成测试夹具：临时数据目录、真实 SQLite 与真实路由。
pub struct TestServer {
    _dir: TempDir,
    /// 仅在同步测试里自建运行时；异步测试复用 `#[tokio::test]` 的运行时，
    /// 否则运行时会在异步上下文里析构并直接 panic。
    _runtime: Option<tokio::runtime::Runtime>,
    /// 临时应用路径。
    pub paths: AppPaths,
    /// 测试数据库。
    pub db: Database,
    /// 真实应用句柄。
    pub app: AppHandle,
    /// 认证服务。
    pub auth: Arc<AuthService>,
    /// 服务端共享状态。
    pub state: ServerState,
    /// 组装好的测试路由。
    pub router: Router,
}

impl Default for TestServer {
    /// 创建默认测试服务。
    fn default() -> Self {
        Self::new()
    }
}

impl TestServer {
    /// 创建带独立临时目录的测试服务。
    pub fn new() -> Self {
        Self::with_config(|_| {})
    }

    /// 创建测试服务并允许自定义配置。
    pub fn with_config(mut customize: impl FnMut(&mut jmcomic_core::config::Config)) -> Self {
        let dir = tempfile::tempdir().expect("创建临时目录");
        let paths = test_paths(dir.path());
        paths.create_dirs().expect("创建数据目录");
        // SPA 回退需要一个静态目录，即使测试不关心前端页面。
        std::fs::create_dir_all(&paths.static_dir).ok();

        let runtime = if tokio::runtime::Handle::try_current().is_ok() {
            None
        } else {
            Some(
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("创建 tokio 运行时"),
            )
        };
        let db = Database::open(&paths.db_path, &paths).expect("打开测试数据库");
        let cipher = ConfigCipher::load_or_create(&paths.secrets_dir).expect("初始化配置密钥");
        let config_service = Arc::new(ConfigService::new(db.clone(), paths.clone(), cipher));
        let mut config = config_service.load().expect("读取默认配置");
        config.dir_scan_cache_ttl_sec = 0;
        customize(&mut config);
        let config = config_service.save(config).expect("保存测试配置");

        let app = match runtime.as_ref() {
            Some(runtime) => {
                let _guard = runtime.enter();
                AppHandle::new(paths.clone(), config)
            }
            None => AppHandle::new(paths.clone(), config),
        };
        app.set_task_store(Arc::new(db.clone()));

        let auth = Arc::new(AuthService::new(db.clone()));
        auth.create_admin(ADMIN_USER, ADMIN_PASSWORD)
            .expect("创建测试管理员");

        let state = ServerState {
            app: app.clone(),
            db: db.clone(),
            config: config_service,
            auth: auth.clone(),
            paths: paths.clone(),
            started_at: Instant::now(),
            background: Arc::new(BackgroundJobs::default()),
            export_lock: Arc::new(tokio::sync::Mutex::new(())),
        };
        let router = build_router(state.clone());
        Self {
            _dir: dir,
            _runtime: runtime,
            paths,
            db,
            app,
            auth,
            state,
            router,
        }
    }

    /// 供维护任务等需要完整 `ServerState` 的用例复用。
    pub fn state(&self) -> ServerState {
        self.state.clone()
    }

    /// 返回测试下载目录。
    pub fn download_dir(&self) -> PathBuf {
        self.paths.download_dir.clone()
    }

    /// 返回测试导出目录。
    pub fn export_dir(&self) -> PathBuf {
        self.paths.export_dir.clone()
    }

    /// 登录并返回可直接放进请求头的 Cookie。
    pub async fn login_cookie(&self) -> String {
        let response = self
            .send(
                Request::post("/api/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "username": ADMIN_USER,
                            "password": ADMIN_PASSWORD,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "登录失败: {}",
            response.text()
        );
        response.cookie().expect("登录响应应包含会话 Cookie")
    }

    /// 向测试路由发送请求并返回响应。
    pub async fn send(&self, request: Request<Body>) -> TestResponse {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("路由不应直接失败");
        let status = response.status();
        let headers = response.headers().clone();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        TestResponse {
            status,
            headers,
            body: body.to_vec(),
        }
    }

    /// 带会话 Cookie 的 GET。
    pub async fn get(&self, path: &str, cookie: &str) -> TestResponse {
        self.send(
            Request::get(path)
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    /// 带会话 Cookie 的 JSON 请求。
    pub async fn json(
        &self,
        method: &str,
        path: &str,
        cookie: &str,
        body: serde_json::Value,
    ) -> TestResponse {
        self.send(
            Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", cookie)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }
}

/// 测试响应，封装状态码、响应头与响应体。
pub struct TestResponse {
    /// HTTP 状态码。
    pub status: StatusCode,
    /// 响应头。
    pub headers: axum::http::HeaderMap,
    /// 响应体字节。
    pub body: Vec<u8>,
}

impl TestResponse {
    /// 读取响应体文本。
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }

    /// 把响应体解析为 JSON。
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|err| panic!("响应不是 JSON: {err}; body={}", self.text()))
    }

    /// 读取响应中的会话 Cookie。
    pub fn cookie(&self) -> Option<String> {
        self.headers
            .get(axum::http::header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.split(';').next().unwrap_or_default().to_string())
    }

    /// 读取指定响应头。
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    }
}

/// 测试用路径布局，全部落在临时目录内。
pub fn test_paths(root: &std::path::Path) -> AppPaths {
    AppPaths {
        data_dir: root.to_path_buf(),
        download_dir: root.join("downloads"),
        export_dir: root.join("exports"),
        temp_dir: root.join("tmp"),
        logs_dir: root.join("logs"),
        db_path: root.join("db/jmcomic.sqlite"),
        secrets_dir: root.join("secrets"),
        static_dir: root.join("static"),
    }
}

/// 为路由测试写入一本最小漫画（封面 + 一个已下载章节），返回漫画对象。
pub fn seed_comic_for_routes(server: &TestServer, id: i64) -> jmcomic_core::types::Comic {
    use jmcomic_core::types::{ChapterInfo, Comic};

    let comic_dir = server.download_dir().join(format!("路由测试漫画{id}"));
    std::fs::create_dir_all(&comic_dir).unwrap();
    let image = image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    std::fs::write(comic_dir.join("cover.jpg"), &bytes).unwrap();
    let chapter_dir = comic_dir.join("第1话");
    std::fs::create_dir_all(&chapter_dir).unwrap();
    std::fs::write(chapter_dir.join("1.jpg"), &bytes).unwrap();

    let mut comic = Comic {
        id,
        name: format!("路由测试漫画{id}"),
        comic_download_dir: Some(comic_dir.clone()),
        ..Default::default()
    };
    comic.chapter_infos.push(ChapterInfo {
        chapter_id: 1,
        chapter_title: "第1话".to_string(),
        order: 1,
        is_downloaded: Some(true),
        chapter_download_dir: Some(chapter_dir),
        ..Default::default()
    });
    std::fs::write(
        comic_dir.join("元数据.json"),
        serde_json::to_string(&comic).unwrap(),
    )
    .unwrap();
    comic
}
