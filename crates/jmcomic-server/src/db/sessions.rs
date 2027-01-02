//! 管理员用户与会话数据访问。

use super::*;

impl Database {
    /// 统计用户数量，用于判断是否需要初始化管理员。
    pub fn count_users(&self) -> eyre::Result<i64> {
        let conn = self.lock()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))?)
    }

    /// 创建用户并返回自增主键。
    pub fn create_user(&self, username: &str, password_hash: &str) -> eyre::Result<i64> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO users (username, password_hash, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?3)",
            params![username, password_hash, now],
        )
        .wrap_err("创建管理员失败")?;
        Ok(conn.last_insert_rowid())
    }

    /// 按用户名查询用户。
    pub fn find_user(&self, username: &str) -> eyre::Result<Option<UserRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, username, password_hash FROM users WHERE username = ?1",
            params![username],
            |row| {
                Ok(UserRow {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .optional()
        .wrap_err("查询管理员失败")
    }

    /// 返回第一个用户，用于单用户场景的管理员恢复。
    pub fn first_user(&self) -> eyre::Result<Option<UserRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT id, username, password_hash FROM users ORDER BY id LIMIT 1",
            [],
            |row| {
                Ok(UserRow {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .optional()
        .wrap_err("查询管理员失败")
    }

    /// 更新指定用户的密码哈希。
    pub fn update_password(&self, user_id: i64, password_hash: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
            params![password_hash, now_unix(), user_id],
        )
        .wrap_err("更新管理员密码失败")?;
        Ok(())
    }

    /// 创建会话记录；数据库中只保存 Token 哈希。
    pub fn create_session(
        &self,
        token_hash: &str,
        user_id: i64,
        expires_at: i64,
    ) -> eyre::Result<()> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?3)",
            params![token_hash, user_id, now, expires_at],
        )
        .wrap_err("创建会话失败")?;
        Ok(())
    }

    /// 按 Token 哈希查询未过期会话。
    pub fn find_session(&self, token_hash: &str) -> eyre::Result<Option<SessionRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT s.user_id, u.username, s.expires_at, s.last_seen_at
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1",
            params![token_hash],
            |row| {
                Ok(SessionRow {
                    user_id: row.get(0)?,
                    username: row.get(1)?,
                    expires_at: row.get(2)?,
                    last_seen_at: row.get(3)?,
                })
            },
        )
        .optional()
        .wrap_err("查询会话失败")
    }

    /// 更新会话的最后活跃时间。
    pub fn touch_session(&self, token_hash: &str, last_seen_at: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE sessions SET last_seen_at = ?1 WHERE token_hash = ?2",
            params![last_seen_at, token_hash],
        )?;
        Ok(())
    }

    /// 按 Token 哈希删除会话。
    pub fn delete_session(&self, token_hash: &str) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM sessions WHERE token_hash = ?1",
            params![token_hash],
        )?;
        Ok(())
    }

    /// 删除指定用户的全部会话。
    pub fn delete_user_sessions(&self, user_id: i64) -> eyre::Result<()> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])?;
        Ok(())
    }

    /// 修改密码后让其他设备上的会话失效，但保留当前这次登录。
    pub fn delete_other_sessions(
        &self,
        user_id: i64,
        keep_hash: Option<&str>,
    ) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = match keep_hash {
            Some(hash) => conn.execute(
                "DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2",
                params![user_id, hash],
            )?,
            None => conn.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])?,
        };
        Ok(deleted as u64)
    }

    /// 测试用：列出会话表里保存的 Token 哈希，验证明文不会被落库。
    /// 测试辅助：返回数据库中的会话 Token 哈希列表。
    #[cfg(test)]
    pub fn list_session_tokens_for_test(&self) -> eyre::Result<Vec<String>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT token_hash FROM sessions")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?; // coverage-exclude: 测试专用列表辅助的收集错误分支
        Ok(rows)
    }

    /// 清理已过期会话，返回删除数量。
    pub fn prune_sessions(&self) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            params![now_unix()],
        )?;
        Ok(deleted as u64)
    }
}
