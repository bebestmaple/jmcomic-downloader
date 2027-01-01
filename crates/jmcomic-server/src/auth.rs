//! 管理员认证、会话 Cookie、登录限流与鉴权中间件。

use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::{ConnectInfo, Extension, Request, State},
    http::{header, Extensions, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine as _;
use eyre::{eyre, WrapErr};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, net::SocketAddr, sync::Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{
    db::{now_unix, Database},
    error::AppError,
    state::ServerState,
};

/// 同一来源连续登录失败达到该次数后进入锁定。
const LOGIN_MAX_FAILURES: u32 = 5;
/// 失败计数的时间窗口：窗口内累计达到上限才锁定。
const LOGIN_WINDOW_SECONDS: i64 = 10 * 60;
/// 锁定时长。
const LOGIN_LOCK_SECONDS: i64 = 10 * 60;

/// 单个来源的失败记录。
#[derive(Debug, Clone, Copy)]
struct LoginAttempt {
    failures: u32,
    window_start: i64,
    locked_until: i64,
}

/// 登录失败节流：按来源累计失败次数，超限后短时间直接拒绝，避免在线爆破。
///
/// 来源优先取反向代理写入的 `X-Forwarded-For` / `X-Real-IP`，取不到时统一记为
/// `direct`。直连暴露时所有请求共用一个计数，属于有意的保守策略。
#[derive(Debug, Default)]
pub struct LoginThrottle {
    attempts: Mutex<HashMap<String, LoginAttempt>>,
}

impl LoginThrottle {
    /// 返回当前仍处于锁定状态的剩余秒数。
    pub fn locked_seconds(&self, key: &str, now: i64) -> Option<i64> {
        let attempts = self.attempts.lock().unwrap_or_else(|err| err.into_inner());
        attempts
            .get(key)
            .filter(|attempt| attempt.locked_until > now)
            .map(|attempt| attempt.locked_until - now)
    }

    /// 记录一次失败；达到上限后开始锁定。
    pub fn record_failure(&self, key: &str, now: i64) {
        let mut attempts = self.attempts.lock().unwrap_or_else(|err| err.into_inner());
        let attempt = attempts.entry(key.to_string()).or_insert(LoginAttempt {
            failures: 0,
            window_start: now,
            locked_until: 0,
        });
        // 距离第一次失败超过窗口，重新计数。
        if now.saturating_sub(attempt.window_start) > LOGIN_WINDOW_SECONDS {
            attempt.failures = 0;
            attempt.window_start = now;
        }
        attempt.failures += 1;
        if attempt.failures >= LOGIN_MAX_FAILURES {
            attempt.locked_until = now + LOGIN_LOCK_SECONDS;
        }
    }

    /// 登录成功后清空该来源的失败记录。
    pub fn record_success(&self, key: &str) {
        let mut attempts = self.attempts.lock().unwrap_or_else(|err| err.into_inner());
        attempts.remove(key);
    }

    /// 清理已经过期的记录，避免来源很多时表无限增长。
    pub fn prune(&self, now: i64) {
        let mut attempts = self.attempts.lock().unwrap_or_else(|err| err.into_inner());
        attempts.retain(|_, attempt| {
            attempt.locked_until > now
                || now.saturating_sub(attempt.window_start) <= LOGIN_WINDOW_SECONDS
        });
    }
}

/// 清理来源标识：去除首尾空白并限制长度，避免异常代理头无限撑大限流表。
fn clean_login_source(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    Some(value.chars().take(128).collect())
}

/// 解析登录限流使用的来源标识。
///
/// 默认完全不信任客户端可伪造的 `X-Real-IP` / `X-Forwarded-For`，直接使用连接来源地址；
/// 只有显式开启 `TRUST_PROXY` 后才读取代理头：优先 `X-Real-IP`，其次取
/// `X-Forwarded-For` 最右侧一项（由最近一层可信代理追加，客户端无法控制），
/// 都缺失时退回连接地址，再缺失则记为 `direct`。
pub fn resolve_login_source(
    headers: &HeaderMap,
    peer_ip: Option<&str>,
    trust_proxy: bool,
) -> String {
    if trust_proxy {
        if let Some(source) = headers
            .get("x-real-ip")
            .and_then(|value| value.to_str().ok())
            .and_then(clean_login_source)
        {
            return source;
        }
        if let Some(source) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').rev().find_map(clean_login_source))
        {
            return source;
        }
    }
    peer_ip
        .and_then(clean_login_source)
        .unwrap_or_else(|| "direct".to_string())
}

/// 登录请求携带的限流来源，由路由中间件根据连接地址与代理配置写入。
#[derive(Debug, Clone)]
pub struct LoginSource(String);

/// 从请求扩展中读取 TCP 连接来源地址；测试注入的 MockConnectInfo 同样识别。
fn peer_from_extensions(extensions: &Extensions) -> Option<SocketAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0)
        .or_else(|| {
            extensions
                .get::<axum::extract::connect_info::MockConnectInfo<SocketAddr>>()
                .map(|info| info.0)
        })
}

/// 为每个请求计算登录来源并写入请求扩展，供登录处理器做失败节流。
pub(crate) async fn attach_login_source(
    State(state): State<ServerState>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer_ip = peer_from_extensions(request.extensions()).map(|addr| addr.ip().to_string());
    let source = resolve_login_source(
        request.headers(),
        peer_ip.as_deref(),
        state.auth.trust_proxy(),
    );
    request.extensions_mut().insert(LoginSource(source));
    next.run(request).await
}

/// 读取布尔型环境变量，兼容 1/true/yes 写法。
fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
        .unwrap_or(false)
}

/// 会话 Cookie 名称。
const SESSION_COOKIE: &str = "jm_session";
/// 会话有效期，默认七天。
const SESSION_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

/// Web 管理员认证服务，负责密码哈希、会话创建与校验、登录限流。
#[derive(Clone)]
pub struct AuthService {
    db: Database,
    cookie_secure: bool,
    // 登录会执行内存开销较大的 Argon2 校验；限制同时进行的尝试，避免并发爆破耗尽 CPU。
    login_gate: std::sync::Arc<Semaphore>,
    // 连续失败后的短期锁定，按来源统计。
    throttle: std::sync::Arc<LoginThrottle>,
    /// 是否信任反向代理写入的客户端地址头。
    trust_proxy: bool,
}

/// 已认证的当前用户信息，挂到请求扩展中供后续处理器使用。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentUser {
    /// 主键 ID。
    pub id: i64,
    /// 用户名。
    pub username: String,
}

/// 登录请求体。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    /// 用户名。
    pub username: String,
    /// 密码。
    pub password: String,
}

/// 修改密码请求体。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    /// 当前密码。
    pub current_password: String,
    /// 新密码。
    pub new_password: String,
}

/// 登录结果，包含用户信息和待写入的会话 Cookie。
#[derive(Debug)]
pub struct LoginResult {
    /// 用户信息。
    pub user: CurrentUser,
    /// 会话 Cookie。
    pub cookie: String,
}

impl AuthService {
    /// 创建认证服务实例。
    pub fn new(db: Database) -> Self {
        let cookie_secure = env_flag("COOKIE_SECURE");
        let trust_proxy = env_flag("TRUST_PROXY");
        Self {
            db,
            cookie_secure,
            trust_proxy,
            login_gate: std::sync::Arc::new(Semaphore::new(2)),
            throttle: std::sync::Arc::new(LoginThrottle::default()),
        }
    }

    /// 返回是否信任反向代理写入的来源请求头。
    pub fn trust_proxy(&self) -> bool {
        self.trust_proxy
    }

    /// 首次启动必须由环境变量提供管理员账号；已有管理员后环境变量不再覆盖。
    pub fn bootstrap_admin(&self) -> eyre::Result<()> {
        let admin_password = std::env::var("ADMIN_PASSWORD")
            .ok()
            .filter(|value| !value.is_empty());
        if self.db.count_users()? > 0 {
            if admin_password.is_some() {
                tracing::warn!(
                    "数据库中已有管理员，ADMIN_USERNAME/ADMIN_PASSWORD 已忽略；如需重置请使用 reset-admin-password" // coverage-exclude: tracing 宏多行消息的续行
                );
            }
            return Ok(());
        }
        let username =
            std::env::var("ADMIN_USERNAME").wrap_err("首次启动必须提供 ADMIN_USERNAME 环境变量")?;
        let password =
            admin_password.ok_or_else(|| eyre!("首次启动必须提供 ADMIN_PASSWORD 环境变量"))?;
        if username.trim().is_empty() || password.is_empty() {
            return Err(eyre!("ADMIN_USERNAME 和 ADMIN_PASSWORD 不能为空"));
        }
        self.create_admin(username.trim(), &password)
    }

    /// 直接创建管理员账号，供启动引导与测试复用。
    pub fn create_admin(&self, username: &str, password: &str) -> eyre::Result<()> {
        if username.trim().is_empty() || password.is_empty() {
            return Err(eyre!("ADMIN_USERNAME 和 ADMIN_PASSWORD 不能为空"));
        }
        if password.len() < 8 {
            return Err(eyre!("ADMIN_PASSWORD 至少需要 8 个字符"));
        }
        let hash = hash_password(password)?;
        self.db
            .create_user(username.trim(), &hash)
            .wrap_err("初始化管理员失败")?;
        tracing::info!(username = %username.trim(), "已初始化管理员账号");
        Ok(())
    }

    /// 重置指定管理员密码，并使该用户的全部旧会话失效。
    pub fn reset_admin_password(&self, username: Option<&str>, password: &str) -> eyre::Result<()> {
        if password.len() < 8 {
            return Err(eyre!("新密码至少需要 8 个字符"));
        }
        let user = match username {
            Some(username) => self
                .db
                .find_user(username)?
                .ok_or_else(|| eyre!("管理员 `{username}` 不存在"))?,
            None => self
                .db
                .first_user()?
                .ok_or_else(|| eyre!("数据库中没有管理员"))?,
        };
        let hash = hash_password(password)?;
        self.db.update_password(user.id, &hash)?;
        self.db.delete_user_sessions(user.id)?;
        Ok(())
    }

    /// 尝试获取登录并发许可，限制同时进行的 Argon2 校验数量。
    pub fn try_acquire_login(&self) -> Result<OwnedSemaphorePermit, AppError> {
        self.login_gate.clone().try_acquire_owned().map_err(|_| {
            AppError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_requests",
                "登录尝试过于频繁，请稍后再试",
            )
        })
    }

    /// 查询来源的锁定剩余秒数。
    pub fn locked_seconds(&self, source: &str, now: i64) -> Option<i64> {
        self.throttle.locked_seconds(source, now)
    }

    /// 记录一次登录失败。
    pub fn record_login_failure(&self, source: &str, now: i64) {
        self.throttle.record_failure(source, now);
    }

    /// 登录成功后清理失败记录。
    pub fn record_login_success(&self, source: &str) {
        self.throttle.record_success(source);
        self.throttle.prune(now_unix());
    }

    /// 校验用户名和密码，创建会话并返回登录结果。
    pub fn login(&self, username: &str, password: &str) -> Result<LoginResult, AppError> {
        let user = self
            .db
            .find_user(username)
            .map_err(AppError::internal)?
            .ok_or_else(|| AppError::unauthorized("用户名或密码错误"))?;
        if !verify_password(&user.password_hash, password) {
            return Err(AppError::unauthorized("用户名或密码错误"));
        }
        let token = random_token();
        let token_hash = token_hash(&token);
        let expires_at = now_unix() + SESSION_TTL_SECONDS;
        self.db
            .create_session(&token_hash, user.id, expires_at)
            .map_err(AppError::internal)?;
        self.db
            .record_audit("login", &user.username, "管理员登录成功")
            .map_err(AppError::internal)?;
        Ok(LoginResult {
            user: CurrentUser {
                id: user.id,
                username: user.username,
            },
            cookie: session_cookie(&token, self.cookie_secure, SESSION_TTL_SECONDS),
        })
    }

    /// 删除当前请求携带的会话。
    pub fn logout(&self, headers: &HeaderMap) -> Result<(), AppError> {
        if let Some(token) = cookie_value(headers, SESSION_COOKIE) {
            self.db
                .delete_session(&token_hash(&token))
                .map_err(AppError::internal)?;
        }
        Ok(())
    }

    /// 从 Cookie 中解析并校验会话，返回当前用户；无会话时返回 `None`。
    pub fn authenticate(&self, headers: &HeaderMap) -> Result<Option<CurrentUser>, AppError> {
        let Some(token) = cookie_value(headers, SESSION_COOKIE) else {
            return Ok(None);
        };
        let hash = token_hash(&token);
        let Some(session) = self.db.find_session(&hash).map_err(AppError::internal)? else {
            return Ok(None);
        };
        if session.expires_at <= now_unix() {
            let _ = self.db.delete_session(&hash);
            return Ok(None);
        }
        // 每次请求写数据库会让静态资源也产生写放大；一小时更新一次足够。
        if now_unix() - session.last_seen_at > 3600 {
            let _ = self.db.touch_session(&hash, now_unix());
        }
        Ok(Some(CurrentUser {
            id: session.user_id,
            username: session.username,
        }))
    }

    /// 修改管理员密码。当前会话保留，其他设备上的会话立即失效。
    pub fn change_password(
        &self,
        user: &CurrentUser,
        current_password: &str,
        new_password: &str,
        headers: &HeaderMap,
    ) -> Result<(), AppError> {
        if current_password.len() > 1024 || new_password.len() > 1024 {
            return Err(AppError::bad_request("密码长度不能超过 1024 个字符"));
        }
        let record = self
            .db
            .find_user(&user.username)
            .map_err(AppError::internal)?
            .ok_or_else(|| AppError::unauthorized("登录状态已失效，请重新登录"))?;
        if !verify_password(&record.password_hash, current_password) {
            return Err(AppError::bad_request("当前密码不正确"));
        }
        if new_password.len() < 8 {
            return Err(AppError::bad_request("新密码至少需要 8 个字符"));
        }
        if new_password == current_password {
            return Err(AppError::bad_request("新密码不能与当前密码相同"));
        }
        let hash = hash_password(new_password).map_err(AppError::internal)?;
        self.db
            .update_password(user.id, &hash)
            .map_err(AppError::internal)?;
        let keep_hash = cookie_value(headers, SESSION_COOKIE).map(|token| token_hash(&token));
        self.db
            .delete_other_sessions(user.id, keep_hash.as_deref())
            .map_err(AppError::internal)?;
        self.db
            .record_audit("password_change", &user.username, "管理员修改密码")
            .map_err(AppError::internal)?;
        Ok(())
    }

    /// 生成用于清除会话 Cookie 的 `Set-Cookie` 值。
    pub fn clear_cookie(&self) -> String {
        session_cookie("", self.cookie_secure, 0)
    }
}

/// 鉴权中间件：校验会话并把当前用户写入请求扩展，未登录返回 401。
pub async fn require_auth(
    State(state): State<ServerState>,
    mut request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let auth = state.auth.clone();
    let headers = request.headers().clone();
    let user = tokio::task::spawn_blocking(move || auth.authenticate(&headers))
        .await
        .map_err(|err| AppError::internal(eyre!("鉴权任务失败: {err}")))??
        .ok_or_else(|| AppError::unauthorized("请先登录"))?;
    request.extensions_mut().insert(user);
    Ok(next.run(request).await)
}

/// 从 `Cookie` 请求头中读取指定名称的值。
pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies.split(';').find_map(|cookie| {
        let (key, value) = cookie.trim().split_once('=')?;
        (key == name).then(|| value.to_string())
    })
}

/// 构造管理员会话 Cookie。
fn session_cookie(token: &str, secure: bool, max_age: i64) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure_flag}"
    )
}

/// 生成随机会话令牌。
fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// 计算会话令牌的哈希。
fn token_hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex(&digest)
}

/// 把字节数组编码为十六进制字符串。
fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// 使用 Argon2id 为明文密码生成带随机盐的哈希。
pub fn hash_password(password: &str) -> eyre::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| eyre!("生成 Argon2id 哈希失败: {err}")) // coverage-exclude: Argon2 使用随机盐与固定参数，生成哈希失败不可达
}

/// 校验明文密码是否与 Argon2 哈希匹配。
pub fn verify_password(hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// 处理 `POST /api/v1/auth/login`，成功时写入会话 Cookie。
pub async fn login_handler(
    State(state): State<ServerState>,
    Extension(login_source): Extension<LoginSource>,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, AppError> {
    let username = payload.username.trim().to_string();
    // 限制认证输入长度，避免超长字符串占用 Argon2 时间和审计表空间。
    if username.len() > 128 || payload.password.len() > 1024 {
        return Err(AppError::bad_request("用户名或密码过长"));
    }
    let audit_username = username.clone();
    let source = login_source.0;
    let now = now_unix();
    // 锁定期间直接拒绝，不进入 Argon2 校验，既省 CPU 也拖慢爆破节奏。
    if let Some(remaining) = state.auth.locked_seconds(&source, now) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "login_locked",
            format!("登录失败次数过多，请 {} 分钟后再试", (remaining + 59) / 60),
        ));
    }
    // 认证成功或失败都会在离开作用域时释放名额。
    let _permit = state.auth.try_acquire_login()?;
    // Argon2 校验是 CPU 密集型同步操作，放到阻塞线程池，避免卡住 Tokio worker。
    let auth = state.auth.clone();
    let password = payload.password;
    let result = tokio::task::spawn_blocking(move || auth.login(&username, &password))
        .await
        .map_err(|err| AppError::internal(eyre!("登录校验任务失败: {err}")))?; // coverage-exclude: 阻塞任务 JoinError 防御分支
    match result {
        Ok(result) => {
            state.auth.record_login_success(&source);
            let body = Json(result.user);
            let mut response = body.into_response();
            response.headers_mut().insert(
                header::SET_COOKIE,
                result
                    .cookie
                    .parse()
                    .map_err(|_| AppError::internal(eyre!("构造 Cookie 失败")))?, // coverage-exclude: 生成的会话 Cookie 固定合法，解析失败不可达
            );
            Ok(response)
        }
        Err(err) if err.status == StatusCode::UNAUTHORIZED => {
            // 失败也写入审计，方便在内网排查异常登录；同时延迟返回，增加在线爆破成本。
            state.auth.record_login_failure(&source, now_unix());
            let locked = state
                .auth
                .locked_seconds(&source, now_unix())
                .map(|remaining| format!("，已锁定 {} 分钟", (remaining + 59) / 60))
                .unwrap_or_default();
            let detail = format!("管理员登录失败，来源 {source}{locked}");
            let _ = state
                .db
                .run_blocking(move |db| db.record_audit("login_failed", &audit_username, &detail))
                .await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            Err(err)
        }
        Err(err) => Err(err), // coverage-exclude: 登录内部错误的透传分支（DB 异常防御）
    }
}

/// 处理 `POST /api/v1/auth/logout`，删除会话并清除 Cookie。
pub async fn logout_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let auth = state.auth.clone();
    let headers_for_logout = headers.clone();
    tokio::task::spawn_blocking(move || auth.logout(&headers_for_logout))
        .await
        .map_err(|err| AppError::internal(eyre!("退出登录任务失败: {err}")))??; // coverage-exclude: 阻塞任务 JoinError 防御分支
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        state
            .auth
            .clear_cookie()
            .parse()
            .map_err(|_| AppError::internal(eyre!("构造 Cookie 失败")))?, // coverage-exclude: 清除 Cookie 固定合法，解析失败不可达
    );
    Ok(response)
}

/// 处理 `GET /api/v1/auth/me`，返回当前登录用户或 `null`。
pub async fn me_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Json<Option<CurrentUser>>, AppError> {
    let auth = state.auth.clone();
    let user = tokio::task::spawn_blocking(move || auth.authenticate(&headers))
        .await
        .map_err(|err| AppError::internal(eyre!("读取登录状态任务失败: {err}")))??; // coverage-exclude: 阻塞任务 JoinError 防御分支
    Ok(Json(user))
}

/// 处理 `POST /api/v1/auth/password`，修改当前管理员密码。
pub async fn change_password_handler(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    headers: HeaderMap,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<Response, AppError> {
    // 校验当前密码和生成新哈希同样会占用大量 CPU，放到阻塞线程池。
    let auth = state.auth.clone();
    let user_for_task = user.clone();
    let current_password = payload.current_password;
    let new_password = payload.new_password;
    tokio::task::spawn_blocking(move || {
        auth.change_password(&user_for_task, &current_password, &new_password, &headers)
    })
    .await
    .map_err(|err| AppError::internal(eyre!("修改密码任务失败: {err}")))??;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod coverage_tests {
    use std::sync::Mutex;

    use tempfile::TempDir;

    use super::*;

    /// 测试环境变量串行锁，避免并行用例互相覆盖。
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 测试辅助：service。
    fn service() -> (TempDir, AuthService) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        paths.create_dirs().unwrap();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        (dir, AuthService::new(db))
    }

    /// 测试辅助：cookie header。
    fn cookie_header(service: &AuthService, password: &str) -> (String, CurrentUser) {
        service.create_admin("admin", password).unwrap();
        let result = service.login("admin", password).unwrap();
        let token = result
            .cookie
            .split_once('=')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap()
            .to_string();
        (token, result.user)
    }

    /// 测试用例：创建管理员校验用户名与密码。
    #[test]
    fn 创建管理员校验用户名与密码() {
        let (_dir, auth) = service();
        assert!(auth.create_admin("", "password-1").is_err());
        assert!(auth.create_admin("admin", "").is_err());
        assert!(auth.create_admin("admin", "short").is_err());
        auth.create_admin(" admin ", "password-1").unwrap();
        assert_eq!(auth.db.count_users().unwrap(), 1);
        assert!(auth.create_admin("admin", "password-2").is_err());
    }

    /// 测试用例：首次引导依赖环境变量且已有管理员后忽略。
    #[test]
    fn 首次引导依赖环境变量且已有管理员后忽略() {
        let _lock = ENV_LOCK.lock().unwrap();
        std::env::remove_var("ADMIN_USERNAME");
        std::env::remove_var("ADMIN_PASSWORD");
        let (_dir, auth) = service();
        assert!(auth.bootstrap_admin().is_err());

        auth.create_admin("admin", "password-1").unwrap();
        // 已有管理员时不再要求环境变量。
        assert!(auth.bootstrap_admin().is_ok());
    }

    /// 测试用例：登录成功失败与锁定。
    #[test]
    fn 登录成功失败与锁定() {
        let (_dir, auth) = service();
        auth.create_admin("admin", "password-1").unwrap();

        assert_eq!(
            auth.login("missing", "password-1").unwrap_err().status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            auth.login("admin", "wrong").unwrap_err().status,
            StatusCode::UNAUTHORIZED
        );

        let result = auth.login("admin", "password-1").unwrap();
        assert_eq!(result.user.username, "admin");
        assert!(result.cookie.contains("HttpOnly"));
        assert!(result.cookie.contains("SameSite=Lax"));
        assert!(result.cookie.contains("Max-Age="));
        assert!(!result.cookie.contains("Secure"));

        let permit1 = auth.try_acquire_login().unwrap();
        let permit2 = auth.try_acquire_login().unwrap();
        let error = auth.try_acquire_login().unwrap_err();
        assert_eq!(error.status, StatusCode::TOO_MANY_REQUESTS);
        drop(permit1);
        drop(permit2);
        assert!(auth.try_acquire_login().is_ok());
    }

    /// 测试用例：会话认证覆盖缺失过期与刷新。
    #[test]
    fn 会话认证覆盖缺失过期与刷新() {
        let (_dir, auth) = service();
        let (token, user) = cookie_header(&auth, "password-1");

        assert!(auth.authenticate(&HeaderMap::new()).unwrap().is_none());

        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("other=1; jm_session={token}").parse().unwrap(),
        );
        let current = auth.authenticate(&headers).unwrap().unwrap();
        assert_eq!(current.id, user.id);

        let hash = token_hash(&token);
        auth.db.touch_session(&hash, 0).unwrap();
        auth.authenticate(&headers).unwrap().unwrap();
        assert!(auth.db.find_session(&hash).unwrap().unwrap().last_seen_at > 0);

        let expired_hash = token_hash("expired-token");
        auth.db
            .create_session(&expired_hash, user.id, now_unix() - 1)
            .unwrap();
        let mut expired_headers = HeaderMap::new();
        expired_headers.insert(header::COOKIE, "jm_session=expired-token".parse().unwrap());
        assert!(auth.authenticate(&expired_headers).unwrap().is_none());
        assert!(auth.db.find_session(&expired_hash).unwrap().is_none());
    }

    /// 测试用例：退出登录删除会话。
    #[test]
    fn 退出登录删除会话() {
        let (_dir, auth) = service();
        let (token, _user) = cookie_header(&auth, "password-1");
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("jm_session={token}").parse().unwrap(),
        );
        auth.logout(&headers).unwrap();
        assert!(auth.authenticate(&headers).unwrap().is_none());
        // 没有 Cookie 时退出也应成功。
        auth.logout(&HeaderMap::new()).unwrap();
        assert!(auth.clear_cookie().contains("Max-Age=0"));
    }

    /// 测试用例：修改密码的边界与保留当前会话。
    #[test]
    fn 修改密码的边界与保留当前会话() {
        let (_dir, auth) = service();
        let (token, user) = cookie_header(&auth, "password-1");
        let long = "x".repeat(1025);

        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("jm_session={token}").parse().unwrap(),
        );

        assert_eq!(
            auth.change_password(&user, &long, "password-2", &headers)
                .unwrap_err()
                .status,
            StatusCode::BAD_REQUEST
        );
        assert!(auth
            .change_password(&user, "wrong", "password-2", &headers)
            .is_err());
        assert!(auth
            .change_password(&user, "password-1", "short", &headers)
            .is_err());
        assert!(auth
            .change_password(&user, "password-1", "password-1", &headers)
            .is_err());

        auth.db
            .create_session("other", user.id, now_unix() + 3600)
            .unwrap();
        auth.change_password(&user, "password-1", "password-2", &headers)
            .unwrap();
        assert!(auth.authenticate(&headers).unwrap().is_some());
        assert!(auth.db.find_session("other").unwrap().is_none());
        assert!(auth.login("admin", "password-1").is_err());
        assert!(auth.login("admin", "password-2").is_ok());
    }

    /// 测试用例：重置密码要求长度并清理会话。
    #[test]
    fn 重置密码要求长度并清理会话() {
        let (_dir, auth) = service();
        let (token, _user) = cookie_header(&auth, "password-1");
        assert!(auth.reset_admin_password(None, "short").is_err());
        assert!(auth
            .reset_admin_password(Some("missing"), "password-2")
            .is_err());

        auth.reset_admin_password(Some("admin"), "password-2")
            .unwrap();
        let hash = token_hash(&token);
        assert!(auth.db.find_session(&hash).unwrap().is_none());
        assert!(auth.login("admin", "password-2").is_ok());

        assert!(auth.reset_admin_password(None, "password-3").is_ok());
    }

    /// 测试用例：is cookie 辅助函数。
    #[test]
    fn is_cookie_辅助函数() {
        let hash = token_hash("abc");
        assert_eq!(hash, token_hash("abc"));
        assert_eq!(hash.len(), 64);
        assert_ne!(random_token(), random_token());

        let mut headers = HeaderMap::new();
        assert!(cookie_value(&headers, "jm_session").is_none());
        headers.insert(header::COOKIE, "a=1; b=2".parse().unwrap());
        assert_eq!(cookie_value(&headers, "b").as_deref(), Some("2"));
        assert!(cookie_value(&headers, "c").is_none());

        let cookie = session_cookie("t", true, 10);
        assert!(cookie.contains("Secure"));
        assert!(cookie.contains("Max-Age=10"));
        assert!(!session_cookie("t", false, 10).contains("Secure"));

        let hash = hash_password("password-1").unwrap();
        assert!(verify_password(&hash, "password-1"));
        assert!(!verify_password(&hash, "other"));
        assert!(!verify_password("not-a-hash", "password-1"));
    }

    /// 测试用例：连续失败达到上限后锁定，成功后清空记录。
    #[test]
    fn 登录失败达到上限后锁定() {
        let throttle = super::LoginThrottle::default();
        let now = 1_000_000;
        for index in 0..4 {
            throttle.record_failure("1.2.3.4", now + index);
        }
        assert!(throttle.locked_seconds("1.2.3.4", now + 4).is_none());

        throttle.record_failure("1.2.3.4", now + 4);
        assert_eq!(
            throttle.locked_seconds("1.2.3.4", now + 5),
            Some(super::LOGIN_LOCK_SECONDS - 1)
        );
        // 锁定到期后自动放行，其他来源不受影响。
        assert!(throttle
            .locked_seconds("1.2.3.4", now + 5 + super::LOGIN_LOCK_SECONDS)
            .is_none());
        assert!(throttle.locked_seconds("5.6.7.8", now + 5).is_none());

        throttle.record_success("1.2.3.4");
        assert!(throttle.locked_seconds("1.2.3.4", now + 5).is_none());
    }

    /// 测试用例：失败计数超出窗口后重新开始。
    #[test]
    fn 失败窗口过期后重新计数() {
        let throttle = super::LoginThrottle::default();
        let now = 2_000_000;
        for index in 0..4 {
            throttle.record_failure("a", now + index);
        }
        // 窗口过期后再失败一次，不应直接触发锁定。
        let later = now + super::LOGIN_WINDOW_SECONDS + 10;
        throttle.record_failure("a", later);
        assert!(throttle.locked_seconds("a", later).is_none());
        assert_eq!(
            throttle.locked_seconds("a", later + 1_000_000),
            None,
            "锁定到期后也不应残留"
        );
    }

    /// 测试用例：默认不信任代理头，开启 TRUST_PROXY 后才按安全顺序解析来源。
    #[test]
    fn 登录来源解析与代理信任开关() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", " 10.0.0.9 ".parse().unwrap());
        headers.insert(
            "x-forwarded-for",
            " 192.168.1.5 , , 10.0.0.8 ".parse().unwrap(),
        );
        // 默认直连模式完全忽略可伪造代理头。
        assert_eq!(
            super::resolve_login_source(&headers, Some("127.0.0.1"), false),
            "127.0.0.1"
        );
        assert_eq!(super::resolve_login_source(&headers, None, false), "direct");
        assert_eq!(
            super::resolve_login_source(&headers, Some("  "), false),
            "direct"
        );

        // 开启代理信任后优先 X-Real-IP，再取 X-Forwarded-For 最右侧可信追加项。
        assert_eq!(
            super::resolve_login_source(&headers, Some("127.0.0.1"), true),
            "10.0.0.9"
        );
        headers.remove("x-real-ip");
        assert_eq!(
            super::resolve_login_source(&headers, Some("127.0.0.1"), true),
            "10.0.0.8"
        );

        headers.insert("x-forwarded-for", " , ".parse().unwrap());
        assert_eq!(
            super::resolve_login_source(&headers, Some("127.0.0.1"), true),
            "127.0.0.1"
        );
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert_eq!(super::resolve_login_source(&headers, None, true), "direct");

        // 超长来源截断，避免限流表被异常代理头撑大。
        headers.insert(
            "x-real-ip",
            format!("{}x", "a".repeat(200)).parse().unwrap(),
        );
        let truncated = super::resolve_login_source(&headers, None, true);
        assert_eq!(truncated.chars().count(), 128);
    }

    /// 测试用例：请求扩展中的真实连接地址与测试 Mock 连接地址都能识别。
    #[test]
    fn 连接地址扩展解析() {
        let mut extensions = Extensions::new();
        assert!(super::peer_from_extensions(&extensions).is_none());
        let addr: std::net::SocketAddr = "127.0.0.1:1234".parse().unwrap();
        extensions.insert(ConnectInfo(addr));
        assert_eq!(super::peer_from_extensions(&extensions), Some(addr));

        let mut mock = Extensions::new();
        mock.insert(axum::extract::connect_info::MockConnectInfo(addr));
        assert_eq!(super::peer_from_extensions(&mock), Some(addr));
    }

    /// 测试用例：限流表按时间窗口与锁定时间清理。
    #[test]
    fn 限流表清理过期记录() {
        let throttle = LoginThrottle::default();
        let now = now_unix();
        throttle.record_failure("old", now - LOGIN_WINDOW_SECONDS - 1);
        throttle.record_failure("fresh", now);
        throttle.prune(now);
        let attempts = throttle.attempts.lock().unwrap();
        assert!(!attempts.contains_key("old"));
        assert!(attempts.contains_key("fresh"));
    }

    /// 测试用例：登录来源空值回退与代理环境变量开关。
    #[test]
    fn 登录来源空头与信任代理开关() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", "  ".parse().unwrap());
        assert_eq!(resolve_login_source(&headers, None, true), "direct");
        headers.insert("x-real-ip", " 1.2.3.4 ".parse().unwrap());
        assert_eq!(resolve_login_source(&headers, None, true), "1.2.3.4");

        let _lock = ENV_LOCK.lock().unwrap();
        std::env::set_var("TRUST_PROXY", "true");
        let (_dir, auth) = service();
        assert!(auth.trust_proxy());
        std::env::set_var("TRUST_PROXY", "0");
        let (_dir2, auth2) = service();
        assert!(!auth2.trust_proxy());
        std::env::remove_var("TRUST_PROXY");
    }

    /// 测试用例：COOKIE_SECURE 环境变量控制安全 Cookie。
    #[test]
    fn 安全cookie由环境变量控制() {
        let _lock = ENV_LOCK.lock().unwrap();
        std::env::set_var("COOKIE_SECURE", "true");
        let (_dir, auth) = service();
        assert!(auth.cookie_secure);
        std::env::set_var("COOKIE_SECURE", "0");
        let (_dir2, auth2) = service();
        assert!(!auth2.cookie_secure);
        std::env::remove_var("COOKIE_SECURE");
    }

    /// 测试用例：已有管理员时设置密码环境变量只提示不覆盖；空密码视为未设置。
    #[test]
    fn 引导流程的空密码与已有管理员提示() {
        let _lock = ENV_LOCK.lock().unwrap();
        let (_dir, auth) = service();
        auth.create_admin("admin", "password-1").unwrap();
        std::env::set_var("ADMIN_PASSWORD", "another-password");
        assert!(auth.bootstrap_admin().is_ok());
        assert_eq!(auth.db.count_users().unwrap(), 1);
        std::env::remove_var("ADMIN_PASSWORD");

        let (_dir2, fresh) = service();
        std::env::set_var("ADMIN_USERNAME", "admin");
        std::env::set_var("ADMIN_PASSWORD", "");
        assert!(fresh.bootstrap_admin().is_err());
        std::env::remove_var("ADMIN_USERNAME");
        std::env::remove_var("ADMIN_PASSWORD");
    }

    /// 测试用例：没有管理员时重置密码返回明确错误。
    #[test]
    fn 无管理员时重置失败() {
        let (_dir, auth) = service();
        assert!(auth.reset_admin_password(None, "password-1").is_err());
        assert!(auth
            .reset_admin_password(Some("admin"), "password-1")
            .is_err());
    }
}

/// 深度覆盖：环境变量引导与超长输入。
#[cfg(test)]
mod deep_coverage_tests {
    use std::sync::Mutex;

    use super::*;

    /// 环境变量串行锁，避免并行用例互相覆盖。
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 构造独立的认证服务。
    fn service() -> (tempfile::TempDir, AuthService) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::test_support::test_paths(dir.path());
        paths.create_dirs().unwrap();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        (dir, AuthService::new(db))
    }

    /// 已有管理员时环境变量被忽略；首次引导时空账号被拒绝。
    #[test]
    fn 管理员引导覆盖忽略与空账号分支() {
        let _lock = ENV_LOCK.lock().unwrap();
        let (_dir, auth) = service();
        auth.create_admin("admin", "password-1").unwrap();
        std::env::set_var("ADMIN_USERNAME", "另一个管理员");
        std::env::set_var("ADMIN_PASSWORD", "another-password");
        assert!(auth.bootstrap_admin().is_ok(), "已有管理员时直接返回成功");
        std::env::remove_var("ADMIN_USERNAME");
        std::env::remove_var("ADMIN_PASSWORD");

        let (_dir2, empty) = service();
        std::env::set_var("ADMIN_USERNAME", "   ");
        std::env::set_var("ADMIN_PASSWORD", "   ");
        assert!(empty.bootstrap_admin().is_err(), "空用户名应被拒绝");
        std::env::remove_var("ADMIN_USERNAME");
        std::env::remove_var("ADMIN_PASSWORD");
    }

    /// 会话有效但用户已被删除时修改密码返回 401。
    #[test]
    fn 改密时用户不存在返回未授权() {
        let (_dir, auth) = service();
        let user = CurrentUser {
            id: 1,
            username: "ghost".to_string(),
        };
        let error = auth
            .change_password(&user, "old-password", "new-password", &HeaderMap::new())
            .unwrap_err();
        assert_eq!(error.status, StatusCode::UNAUTHORIZED);
    }

    /// 登录接口拒绝超长用户名，避免占用 Argon2 时间。
    #[tokio::test]
    async fn 登录接口拒绝超长输入() {
        let server = crate::test_support::TestServer::new();
        let response = server
            .json(
                "POST",
                "/api/v1/auth/login",
                "",
                serde_json::json!({
                    "username": "长".repeat(200),
                    "password": "password-123",
                }),
            )
            .await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST);
    }
}
