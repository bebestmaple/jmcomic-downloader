use std::sync::Arc;

use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine as _;
use eyre::{WrapErr, eyre};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    db::{now_unix, Database},
    error::AppError,
    state::ServerState,
};

const SESSION_COOKIE: &str = "jm_session";
const SESSION_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

#[derive(Clone)]
pub struct AuthService {
    db: Database,
    cookie_secure: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

pub struct LoginResult {
    pub user: CurrentUser,
    pub cookie: String,
}

impl AuthService {
    pub fn new(db: Database) -> Self {
        let cookie_secure = std::env::var("COOKIE_SECURE")
            .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"))
            .unwrap_or(false);
        Self { db, cookie_secure }
    }

    /// 首次启动必须由环境变量提供管理员账号；已有管理员后环境变量不再覆盖。
    pub fn bootstrap_admin(&self) -> eyre::Result<()> {
        if self.db.count_users()? > 0 {
            if std::env::var("ADMIN_PASSWORD").is_ok() {
                tracing::warn!(
                    "数据库中已有管理员，ADMIN_USERNAME/ADMIN_PASSWORD 已忽略；如需重置请使用 reset-admin-password"
                );
            }
            return Ok(());
        }
        let username = std::env::var("ADMIN_USERNAME")
            .wrap_err("首次启动必须提供 ADMIN_USERNAME 环境变量")?;
        let password = std::env::var("ADMIN_PASSWORD")
            .wrap_err("首次启动必须提供 ADMIN_PASSWORD 环境变量")?;
        if username.trim().is_empty() || password.is_empty() {
            return Err(eyre!("ADMIN_USERNAME 和 ADMIN_PASSWORD 不能为空"));
        }
        let hash = hash_password(&password)?;
        self.db
            .create_user(username.trim(), &hash)
            .wrap_err("初始化管理员失败")?;
        tracing::info!(username = %username.trim(), "已初始化管理员账号");
        Ok(())
    }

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

    pub fn logout(&self, headers: &HeaderMap) -> Result<(), AppError> {
        if let Some(token) = cookie_value(headers, SESSION_COOKIE) {
            self.db
                .delete_session(&token_hash(&token))
                .map_err(AppError::internal)?;
        }
        Ok(())
    }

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

    pub fn clear_cookie(&self) -> String {
        session_cookie("", self.cookie_secure, 0)
    }
}

pub async fn require_auth(
    State(state): State<ServerState>,
    mut request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let user = state
        .auth
        .authenticate(request.headers())?
        .ok_or_else(|| AppError::unauthorized("请先登录"))?;
    request.extensions_mut().insert(user);
    Ok(next.run(request).await)
}

pub fn current_user(request: &Request) -> Result<CurrentUser, AppError> {
    request
        .extensions()
        .get::<CurrentUser>()
        .cloned()
        .ok_or_else(|| AppError::unauthorized("请先登录"))
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies.split(';').find_map(|cookie| {
        let (key, value) = cookie.trim().split_once('=')?;
        (key == name).then(|| value.to_string())
    })
}

fn session_cookie(token: &str, secure: bool, max_age: i64) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure_flag}")
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn token_hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex(&digest)
}

fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

pub fn hash_password(password: &str) -> eyre::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| eyre!("生成 Argon2id 哈希失败: {err}"))
}

pub fn verify_password(hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub async fn login_handler(
    State(state): State<ServerState>,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, AppError> {
    let result = state
        .auth
        .login(payload.username.trim(), &payload.password)?;
    let body = Json(result.user);
    let mut response = body.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        result
            .cookie
            .parse()
            .map_err(|_| AppError::internal(eyre!("构造 Cookie 失败")))?,
    );
    Ok(response)
}

pub async fn logout_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    state.auth.logout(&headers)?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        state
            .auth
            .clear_cookie()
            .parse()
            .map_err(|_| AppError::internal(eyre!("构造 Cookie 失败")))?,
    );
    Ok(response)
}

pub async fn me_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<Json<Option<CurrentUser>>, AppError> {
    Ok(Json(state.auth.authenticate(&headers)?))
}

pub async fn require_json_content_type(request: Request) -> Result<Request, AppError> {
    if request.method() == axum::http::Method::GET
        || request.method() == axum::http::Method::HEAD
        || request.method() == axum::http::Method::OPTIONS
    {
        return Ok(request);
    }
    let Some(content_type) = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        return Err(AppError::bad_request("请求必须使用 application/json"));
    };
    if !content_type.starts_with("application/json") {
        return Err(AppError::bad_request("请求必须使用 application/json"));
    }
    Ok(request)
}

#[allow(dead_code)]
pub fn body_empty() -> Body {
    Body::empty()
}

pub type SharedAuth = Arc<AuthService>;
