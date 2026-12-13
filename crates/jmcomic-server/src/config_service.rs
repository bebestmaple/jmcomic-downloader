use std::path::{Path, PathBuf};

use aes_gcm::{
    aead::{Aead, AeadCore, KeyInit, OsRng},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use eyre::{eyre, WrapErr};
use jmcomic_core::{config::Config, paths::AppPaths};

use crate::db::Database;

const ENC_PREFIX: &str = "enc:v1:";

/// 配置服务负责数据库 JSON 和内存 Config 之间的转换，并对 JM 密码做静态加密。
pub struct ConfigService {
    db: Database,
    paths: AppPaths,
    cipher: ConfigCipher,
}

impl ConfigService {
    pub fn new(db: Database, paths: AppPaths, cipher: ConfigCipher) -> Self {
        Self { db, paths, cipher }
    }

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
        Ok(config)
    }

    /// 返回给浏览器的配置不能包含 JM 密码。
    pub fn sanitize(config: &Config) -> Config {
        let mut sanitized = config.clone();
        sanitized.password.clear();
        sanitized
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

    pub fn save(&self, mut config: Config) -> eyre::Result<Config> {
        config.apply_paths(&self.paths);
        config.normalize();
        let existing = self.load()?;
        // 前端拿不到原密码，留空表示“保持原密码”；只有填写新密码才覆盖。
        if config.password.is_empty() {
            config.password = existing.password;
        }
        if !config.password.is_empty() && !config.password.starts_with(ENC_PREFIX) {
            config.password = self.cipher.encrypt(&config.password)?;
        }
        self.db.save_config_json(&config.to_json()?)?;
        // 返回内存版本时必须恢复明文，否则 AppHandle 会把密文当成 JM 密码使用。
        let mut result = config;
        if result.password.starts_with(ENC_PREFIX) {
            result.password = self.cipher.decrypt(&result.password)?;
        }
        Ok(result)
    }
}

pub struct ConfigCipher {
    cipher: Aes256Gcm,
}

impl ConfigCipher {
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
                    .map_err(|_| eyre!("创建 JM 凭据加密器失败"))?,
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

    pub fn encrypt(&self, plaintext: &str) -> eyre::Result<String> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, plaintext.as_bytes())
            .map_err(|_| eyre!("加密 JM 密码失败"))?;
        let mut payload = nonce.to_vec();
        payload.extend_from_slice(&ciphertext);
        Ok(format!("{ENC_PREFIX}{}", STANDARD.encode(payload)))
    }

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
fn set_private_permissions(path: &PathBuf) -> eyre::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o600);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &PathBuf) -> eyre::Result<()> {
    Ok(())
}
