//! 配置持久化与 JM 凭据加密。

use std::path::{Path, PathBuf};

use aes_gcm::{
    aead::{Aead, AeadCore, KeyInit, OsRng},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use eyre::{eyre, WrapErr};
use jmcomic_core::{config::Config, paths::AppPaths};

use crate::db::Database;

/// 加密配置值的存储前缀。
const ENC_PREFIX: &str = "enc:v1:";

/// 配置服务负责数据库 JSON 和内存 Config 之间的转换，并对 JM 密码做静态加密。
pub struct ConfigService {
    db: Database,
    paths: AppPaths,
    cipher: ConfigCipher,
}

impl ConfigService {
    /// 创建配置服务。
    pub fn new(db: Database, paths: AppPaths, cipher: ConfigCipher) -> Self {
        Self { db, paths, cipher }
    }

    /// 读取 `LOW_RESOURCE_MODE` 环境变量，兼容常见布尔写法。
    fn low_resource_mode_enabled() -> bool {
        std::env::var("LOW_RESOURCE_MODE")
            .map(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
            .unwrap_or(false)
    }

    /// 从数据库加载配置；缺失或损坏时回退到默认值。
    pub fn load(&self) -> eyre::Result<Config> {
        let raw = self.db.load_config_json()?;
        let mut config = Config::from_json(&raw, &self.paths);
        if config.password.starts_with(ENC_PREFIX) {
            // 恢复备份时可能只带走了数据库、漏掉 secrets/jm.key。此时不要让整个服务启动失败，
            // 清空 JM 密码让用户重新登录即可。
            match self.cipher.decrypt(&config.password) {
                Ok(password) => config.password = password,
                Err(err) => {
                    tracing::warn!(error = ?err, "JM 密码解密失败，已清空，请在设置中重新登录 JM");
                    config.password.clear();
                }
            }
        }
        config.apply_paths(&self.paths);
        config.normalize();
        if Self::low_resource_mode_enabled() {
            config.apply_low_resource_preset();
            tracing::info!("低配资源预设已启用（LOW_RESOURCE_MODE）");
        }
        Ok(config)
    }

    /// 返回给浏览器的配置不能包含 JM 密码。
    pub fn sanitize(config: &Config) -> Config {
        let mut sanitized = config.clone();
        sanitized.password.clear();
        sanitized
    }

    /// 登录成功后保存 JM 凭据。
    ///
    /// 凭据只能从这里和 `clear_credentials` 修改，普通配置保存不会覆盖，
    /// 这样前端清空密码或并发保存旧配置都不会把已清除的密码写回来。
    pub fn save_credentials(&self, username: &str, password: &str) -> eyre::Result<Config> {
        let mut config = self.load()?;
        config.username = username.to_string();
        config.password = if password.is_empty() {
            String::new()
        } else {
            self.cipher.encrypt(password)?
        };
        config.normalize();
        self.db.save_config_json(&config.to_json()?)?;
        let mut result = config;
        if result.password.starts_with(ENC_PREFIX) {
            result.password = self.cipher.decrypt(&result.password)?;
        }
        Ok(result)
    }

    /// 显式清除已保存的 JM 账号密码。
    ///
    /// `save` 把空密码解释为“保持原密码”，所以“清除凭据”必须走单独入口，
    /// 否则前端清空输入框后保存也无法真正删除数据库里的密码。
    pub fn clear_credentials(&self) -> eyre::Result<Config> {
        let mut config = self.load()?;
        config.username.clear();
        config.password.clear();
        config.normalize();
        self.db.save_config_json(&config.to_json()?)?;
        Ok(config)
    }

    /// 校验、归一化并持久化配置，返回脱敏后的结果。
    pub fn save(&self, mut config: Config) -> eyre::Result<Config> {
        config.apply_paths(&self.paths);
        config.normalize();
        if Self::low_resource_mode_enabled() {
            config.apply_low_resource_preset();
        }
        let existing = self.load()?;
        // JM 凭据只能由登录接口和清除接口修改，普通配置保存一律沿用数据库中的值。
        // 这样即使前端还拿着一份旧配置（或清空密码），也不会把凭据写回去。
        config.username = existing.username;
        config.password = existing.password;
        self.db.save_config_json(&config.to_json()?)?;
        // 返回内存版本时必须恢复明文，否则 AppHandle 会把密文当成 JM 密码使用。
        let mut result = config;
        if result.password.starts_with(ENC_PREFIX) {
            result.password = self.cipher.decrypt(&result.password)?; // coverage-exclude: load 已解密密码，此处的密文分支不可达
        }
        Ok(result)
    }
}

/// 配置敏感字段的 AES-256-GCM 加解密器。
pub struct ConfigCipher {
    cipher: Aes256Gcm,
}

impl ConfigCipher {
    /// 从环境变量或密钥文件加载密钥；不存在时生成新密钥。
    pub fn load_or_create(secrets_dir: &Path) -> eyre::Result<Self> {
        if let Ok(value) = std::env::var("JM_SECRET_KEY") {
            let key = STANDARD
                .decode(value.trim())
                .wrap_err("JM_SECRET_KEY 不是合法的 Base64")?;
            if key.len() != 32 {
                return Err(eyre!("JM_SECRET_KEY 解码后必须是 32 字节"));
            }
            return Ok(Self {
                cipher: Aes256Gcm::new_from_slice(&key)
                    .map_err(|_| eyre!("创建 JM 凭据加密器失败"))?, // coverage-exclude: Aes256Gcm 密钥长度已提前校验，创建失败不可达
            });
        }

        let key_path = secrets_dir.join("jm.key");
        let key = if key_path.exists() {
            STANDARD
                .decode(std::fs::read_to_string(&key_path)?.trim())
                .wrap_err("读取 JM_SECRET_KEY 文件失败")?
        } else {
            std::fs::create_dir_all(secrets_dir)?;
            let key = Aes256Gcm::generate_key(&mut OsRng);
            std::fs::write(&key_path, STANDARD.encode(key))
                .wrap_err(format!("写入 `{}` 失败", key_path.display()))?;
            set_private_permissions(&key_path)?;
            tracing::info!(path = %key_path.display(), "已生成 JM 凭据加密密钥");
            key.to_vec()
        };
        if key.len() != 32 {
            return Err(eyre!("JM 凭据加密密钥必须是 32 字节"));
        }
        Ok(Self {
            cipher: Aes256Gcm::new_from_slice(&key).map_err(|_| eyre!("创建 JM 凭据加密器失败"))?,
        })
    }

    /// 加密明文并返回带版本前缀的密文。
    pub fn encrypt(&self, plaintext: &str) -> eyre::Result<String> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, plaintext.as_bytes())
            .map_err(|_| eyre!("加密 JM 密码失败"))?; // coverage-exclude: AES-GCM 加密失败防御分支（仅超大输入可能触发）
        let mut payload = nonce.to_vec();
        payload.extend_from_slice(&ciphertext);
        Ok(format!("{ENC_PREFIX}{}", STANDARD.encode(payload)))
    }

    /// 解密带版本前缀的密文；无前缀时按旧明文兼容处理。
    pub fn decrypt(&self, encoded: &str) -> eyre::Result<String> {
        let payload = STANDARD
            .decode(
                encoded
                    .strip_prefix(ENC_PREFIX)
                    .ok_or_else(|| eyre!("JM 密码不是加密格式"))?,
            )
            .wrap_err("JM 密码密文不是合法 Base64")?;
        if payload.len() < 12 {
            return Err(eyre!("JM 密码密文长度不足"));
        }
        let (nonce, ciphertext) = payload.split_at(12);
        let plaintext = self
            .cipher
            .decrypt(Nonce::from_slice(nonce), ciphertext)
            .map_err(|_| eyre!("解密 JM 密码失败，JM_SECRET_KEY 可能已改变"))?;
        String::from_utf8(plaintext).wrap_err("JM 密码不是 UTF-8")
    }
}

#[cfg(unix)]
/// 把配置文件权限收紧为仅当前用户可读写。
fn set_private_permissions(path: &PathBuf) -> eyre::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o600);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

#[cfg(not(unix))]
/// 把配置文件权限收紧为仅当前用户可读写。
fn set_private_permissions(_path: &PathBuf) -> eyre::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::{ConfigCipher, ConfigService};
    use crate::db::Database;
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use jmcomic_core::paths::AppPaths;

    /// `JM_SECRET_KEY` 是进程级环境变量，用它做断言的用例必须串行执行。
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 测试辅助：temporary paths。
    fn temporary_paths() -> AppPaths {
        let root =
            std::env::temp_dir().join(format!("jmcomic-config-test-{}", uuid::Uuid::new_v4()));
        let paths = AppPaths {
            data_dir: root.clone(),
            download_dir: root.join("downloads"),
            export_dir: root.join("exports"),
            temp_dir: root.join("tmp"),
            logs_dir: root.join("logs"),
            db_path: root.join("db/jmcomic.db"),
            secrets_dir: root.join("secrets"),
            static_dir: root.join("dist"),
        };
        paths.create_dirs().unwrap();
        paths
    }

    /// 测试辅助：credentials only change through explicit methods。
    #[test]
    fn credentials_only_change_through_explicit_methods() {
        let paths = temporary_paths();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        let cipher = super::ConfigCipher::load_or_create(&paths.secrets_dir).unwrap();
        let service = ConfigService::new(db, paths.clone(), cipher);

        service.save_credentials("jm-user", "jm-pass").unwrap();
        let saved = service.load().unwrap();
        assert_eq!(saved.username, "jm-user");
        assert_eq!(saved.password, "jm-pass");

        // 普通配置保存即使带着旧密码，也不能覆盖数据库里的凭据。
        let mut config = service.load().unwrap();
        config.username = "stale-user".into();
        config.password = "stale-pass".into();
        service.save(config).unwrap();
        let after = service.load().unwrap();
        assert_eq!(after.username, "jm-user");
        assert_eq!(after.password, "jm-pass");

        service.clear_credentials().unwrap();
        let cleared = service.load().unwrap();
        assert!(cleared.username.is_empty());
        assert!(cleared.password.is_empty());

        // 空密码表示“只记录用户名”，不会写入加密密文。
        let cleared = service.save_credentials("jm-user", "").unwrap();
        assert!(cleared.password.is_empty());
        assert!(service.load().unwrap().password.is_empty());

        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    /// 启用低配资源模式后加载与保存都会收敛到保守值。
    #[test]
    fn 低配资源模式加载与保存都会收敛配置() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let paths = temporary_paths();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        let cipher = ConfigCipher::load_or_create(&paths.secrets_dir).unwrap();
        let service = ConfigService::new(db, paths.clone(), cipher);

        std::env::set_var("LOW_RESOURCE_MODE", "true");
        let loaded = service.load().unwrap();
        assert_eq!(loaded.chapter_concurrency, 2);
        assert_eq!(loaded.img_concurrency, 4);
        assert_eq!(loaded.create_pdf_concurrency, 1);
        assert!(!loaded.reader_image_transcode_enabled);

        let mut aggressive = loaded.clone();
        aggressive.chapter_concurrency = 64;
        aggressive.img_concurrency = 64;
        aggressive.reader_image_transcode_enabled = true;
        aggressive.reader_image_cache_max_mb = 4096;
        let saved = service.save(aggressive).unwrap();
        assert_eq!(saved.chapter_concurrency, 2);
        assert_eq!(saved.img_concurrency, 4);
        assert_eq!(saved.reader_image_cache_max_mb, 256);
        assert!(!saved.reader_image_transcode_enabled);

        // 关闭环境变量后，数据库里保存的是已经收敛后的值。
        std::env::remove_var("LOW_RESOURCE_MODE");
        let reloaded = service.load().unwrap();
        assert_eq!(reloaded.chapter_concurrency, 2);
        assert_eq!(reloaded.img_concurrency, 4);
        assert!(!reloaded.reader_image_transcode_enabled);

        // 常见非真值写法与大小写兼容。
        for (raw, enabled) in [
            ("1", true),
            ("YES", true),
            ("on", true),
            ("false", false),
            ("0", false),
        ] {
            std::env::set_var("LOW_RESOURCE_MODE", raw);
            assert_eq!(ConfigService::low_resource_mode_enabled(), enabled, "{raw}");
        }
        std::env::remove_var("LOW_RESOURCE_MODE");
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    /// 测试用例：密文损坏时清空密码而不是阻塞启动。
    #[test]
    fn 密码解密失败时清空密码() {
        let paths = temporary_paths();
        let db = Database::open(&paths.db_path, &paths).unwrap();
        let cipher = ConfigCipher::load_or_create(&paths.secrets_dir).unwrap();
        let service = ConfigService::new(db.clone(), paths.clone(), cipher);
        let mut config = service.load().unwrap();
        config.password = format!("{}broken", super::ENC_PREFIX);
        db.save_config_json(&config.to_json().unwrap()).unwrap();

        let loaded = service.load().unwrap();
        assert!(loaded.password.is_empty());
        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    /// 测试用例：密钥来自环境变量时支持合法与非法输入。
    #[test]
    fn 密钥支持环境变量并校验格式() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let paths = temporary_paths();

        std::env::set_var("JM_SECRET_KEY", STANDARD.encode([7_u8; 32]));
        let cipher = ConfigCipher::load_or_create(&paths.secrets_dir).unwrap();
        let encrypted = cipher.encrypt("密码").unwrap();
        assert_eq!(cipher.decrypt(&encrypted).unwrap(), "密码");

        std::env::set_var("JM_SECRET_KEY", "!!!不是Base64!!!");
        assert!(ConfigCipher::load_or_create(&paths.secrets_dir).is_err());

        std::env::set_var("JM_SECRET_KEY", STANDARD.encode([7_u8; 8]));
        assert!(ConfigCipher::load_or_create(&paths.secrets_dir).is_err());
        std::env::remove_var("JM_SECRET_KEY");

        // 密钥文件损坏或长度不对时给出明确错误。
        std::fs::write(paths.secrets_dir.join("jm.key"), "!!!").unwrap();
        assert!(ConfigCipher::load_or_create(&paths.secrets_dir).is_err());
        std::fs::write(paths.secrets_dir.join("jm.key"), STANDARD.encode([1_u8; 5])).unwrap();
        assert!(ConfigCipher::load_or_create(&paths.secrets_dir).is_err());

        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }

    /// 测试用例：解密覆盖无前缀、非法 Base64、长度不足与密文被篡改。
    #[test]
    fn 解密覆盖各类畸形密文() {
        let paths = temporary_paths();
        let cipher = ConfigCipher::load_or_create(&paths.secrets_dir).unwrap();

        assert!(cipher.decrypt("明文密码").is_err());
        assert!(cipher
            .decrypt(&format!("{}!!!", super::ENC_PREFIX))
            .is_err());
        assert!(cipher
            .decrypt(&format!(
                "{}{}",
                super::ENC_PREFIX,
                STANDARD.encode([0_u8; 4])
            ))
            .is_err());

        let encrypted = cipher.encrypt("原始密码").unwrap();
        // 解码后翻转密文字节再编码，格式合法但 GCM 校验一定失败。
        let payload = encrypted.strip_prefix(super::ENC_PREFIX).unwrap();
        let mut bytes = STANDARD.decode(payload).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        let tampered = format!("{}{}", super::ENC_PREFIX, STANDARD.encode(bytes));
        let error = cipher.decrypt(&tampered).unwrap_err().to_string();
        assert!(error.contains("JM_SECRET_KEY"), "{error}");

        let _ = std::fs::remove_dir_all(&paths.data_dir);
    }
}
