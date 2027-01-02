//! 运行时配置读写与 JM 凭据管理接口。

use axum::{
    extract::{Extension, State},
    Json,
};
use jmcomic_core::config::Config;
use serde::Deserialize;
use tracing::instrument;

use super::record_audit_async;
use crate::{
    auth::CurrentUser,
    error::{ApiResult, AppError},
    state::ServerState,
};

/// JM 账号登录请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    /// 用户名。
    pub username: String,
    /// 密码。
    pub password: String,
    #[serde(default)]
    /// 是否记住 JM 凭据。
    pub remember_credentials: bool,
}

/// 清除已保存的 JM 登录凭据，并重置上游客户端会话。
#[instrument(level = "error", skip_all)]
pub async fn clear_jm_credentials(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
) -> ApiResult<Json<Config>> {
    let config_service = state.config.clone();
    let config = tokio::task::spawn_blocking(move || config_service.clear_credentials())
        .await
        .map_err(AppError::internal)?
        .map_err(|err| AppError::from_eyre("清除 JM 凭据失败", err))?; // coverage-exclude: 数据库/配置写入失败的防御分支
    state.app.replace_config(config.clone());
    // 同时丢弃内存中的 JM Cookie，清除凭据后立即回到未登录状态。
    state.app.jm_client_ref().clear_session();
    state.clear_upstream_caches();
    record_audit_async(
        &state,
        "jm_credentials_clear",
        &user.username,
        "清除已保存的 JM 凭据",
    )
    .await;
    Ok(Json(crate::config_service::ConfigService::sanitize(
        &config,
    )))
}

/// 读取当前运行配置，敏感字段由配置服务脱敏后返回。
#[instrument(level = "error", skip_all)]
pub async fn get_config(State(state): State<ServerState>) -> Json<Config> {
    let config = state.app.config_ref().read().clone();
    Json(crate::config_service::ConfigService::sanitize(&config))
}

/// 校验并保存配置，同时热更新日志、并发等运行时组件。
#[instrument(level = "error", skip_all)]
pub async fn save_config(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Json(config): Json<Config>,
) -> ApiResult<Json<Config>> {
    let old_config = state.app.config_ref().read().clone();
    let config_service = state.config.clone();
    let new_config = tokio::task::spawn_blocking(move || config_service.save(config))
        .await
        .map_err(AppError::internal)?
        .map_err(|err| AppError::from_eyre("保存配置失败", err))?; // coverage-exclude: 配置保存失败的防御分支

    let proxy_changed = old_config.proxy_mode != new_config.proxy_mode
        || old_config.proxy_host != new_config.proxy_host
        || old_config.proxy_port != new_config.proxy_port;
    let concurrency_changed = old_config.chapter_concurrency != new_config.chapter_concurrency
        || old_config.img_concurrency != new_config.img_concurrency;
    let scan_config_changed = old_config.download_dir != new_config.download_dir
        || old_config.dir_fmt != new_config.dir_fmt
        || old_config.dir_name_normalization != new_config.dir_name_normalization
        || old_config.dir_scan_cache_ttl_sec != new_config.dir_scan_cache_ttl_sec;
    let file_logger_changed = old_config.enable_file_logger != new_config.enable_file_logger;
    let log_level_changed = old_config.log_level != new_config.log_level;
    let auto_backup_changed = new_config.auto_backup_enabled
        && (!old_config.auto_backup_enabled
            || old_config.auto_backup_interval_hours != new_config.auto_backup_interval_hours
            || old_config.auto_backup_retention_count != new_config.auto_backup_retention_count);

    state.app.replace_config(new_config.clone());
    // 代理、登录凭据等配置变化后旧响应可能不再适用，直接清空上游缓存。
    state.clear_upstream_caches();

    if concurrency_changed {
        // 并发数不再需要重启：新任务立即按新上限排队，已下载中的任务不会被打断。
        state
            .app
            .download_manager_ref()
            .update_concurrency(new_config.chapter_concurrency, new_config.img_concurrency);
    }
    if scan_config_changed {
        jmcomic_core::utils::invalidate_id_to_dir_map_cache();
        jmcomic_core::utils::invalidate_comic_chapter_cache();
        state.inventory_cache.invalidate();
    }
    if proxy_changed {
        state.app.jm_client_ref().reload_client();
    }
    if file_logger_changed {
        jmcomic_core::logger::reload_file_logger()
            .map_err(|err| AppError::from_eyre("切换文件日志失败", err))?; // coverage-exclude: 文件日志切换失败的防御分支
    }
    if log_level_changed {
        jmcomic_core::logger::set_log_level(new_config.log_level)
            .map_err(|err| AppError::from_eyre("设置日志级别失败", err))?; // coverage-exclude: 日志级别切换失败的防御分支
    }
    if auto_backup_changed {
        // 首次启用或调整备份策略后立即检查一次，不需要等下一个 10 分钟轮询周期。
        crate::backup::trigger_auto_backup(state.clone());
    }
    record_audit_async(&state, "config_update", &user.username, "更新应用配置").await;
    Ok(Json(crate::config_service::ConfigService::sanitize(
        &new_config,
    )))
}

/// 使用 JM 用户名和密码登录上游，可选择记住凭据。
#[instrument(level = "error", skip_all)]
pub async fn jm_login(
    State(state): State<ServerState>,
    Json(payload): Json<LoginRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if payload.username.len() > 128 || payload.password.len() > 1024 {
        return Err(AppError::bad_request("用户名或密码过长"));
    }
    let profile = state
        .app
        .jm_client_ref()
        .login(&payload.username, &payload.password)
        .await
        .map_err(|err| AppError::from_eyre("登录 JM 失败", err))?;
    if payload.remember_credentials {
        let config_service = state.config.clone();
        let username = payload.username;
        let password = payload.password;
        let config = tokio::task::spawn_blocking(move || {
            config_service.save_credentials(&username, &password)
        })
        .await
        .map_err(AppError::internal)?
        .map_err(|err| AppError::from_eyre("保存 JM 凭据失败", err))?; // coverage-exclude: JM 凭据保存失败的防御分支
        state.app.replace_config(config);
    }
    state.clear_upstream_caches();
    Ok(Json(serde_json::to_value(profile)?))
}
