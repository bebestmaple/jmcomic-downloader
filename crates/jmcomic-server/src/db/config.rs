//! 数据库配置与通用状态访问。

use super::*;

impl Database {
    /// 读取通用状态值。
    pub fn app_state_get(&self, key: &str) -> eyre::Result<Option<String>> {
        let conn = self.lock()?;
        Ok(conn
            .query_row("SELECT value FROM app_state WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?) // coverage-exclude: 可选查询错误转换的续行
    }

    /// 写入通用状态值。
    pub fn app_state_set(&self, key: &str, value: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO app_state (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, Utc::now().timestamp()],
        )?;
        Ok(())
    }

    /// 执行一次轻量查询，确认数据库连接可用。
    pub fn ping(&self) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.query_row("SELECT 1", [], |_| Ok(()))
            .wrap_err("数据库健康检查失败")?;
        Ok(())
    }

    /// 读取持久化的配置 JSON。
    pub fn load_config_json(&self) -> eyre::Result<String> {
        let conn = self.lock()?;
        conn.query_row("SELECT config_json FROM settings WHERE id = 1", [], |row| {
            row.get(0)
        })
        .wrap_err("读取配置失败")
    }

    /// 覆盖保存配置 JSON。
    pub fn save_config_json(&self, config_json: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE settings SET config_json = ?1, updated_at = ?2 WHERE id = 1",
            params![config_json, now_unix()],
        )
        .wrap_err("保存配置失败")?;
        Ok(())
    }
}
