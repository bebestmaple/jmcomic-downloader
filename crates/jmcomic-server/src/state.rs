use std::{sync::Arc, time::Instant};

use jmcomic_core::{paths::AppPaths, AppHandle};

use crate::{auth::AuthService, config_service::ConfigService, db::Database};

#[derive(Clone)]
pub struct ServerState {
    pub app: AppHandle,
    pub db: Database,
    pub config: Arc<ConfigService>,
    pub auth: Arc<AuthService>,
    pub paths: AppPaths,
    pub started_at: Instant,
}
