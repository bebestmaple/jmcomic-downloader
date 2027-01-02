//! 阅读进度数据访问。

use super::*;

impl Database {
    /// 读取指定漫画章节的阅读进度。
    pub fn get_reading_progress(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
    ) -> eyre::Result<Option<ReadingProgressRow>> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                    comic_name, chapter_title
             FROM reading_progress
             WHERE user_id = ?1 AND comic_id = ?2 AND chapter_id = ?3",
            params![user_id, comic_id, chapter_id],
            reading_progress_from_row,
        )
        .optional()
        .wrap_err("查询阅读进度失败")
    }

    /// 查询指定用户在某本漫画下的全部章节阅读进度。
    pub fn list_reading_progress_for_comic(
        &self,
        user_id: i64,
        comic_id: i64,
    ) -> eyre::Result<Vec<ReadingProgressRow>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                    comic_name, chapter_title
             FROM reading_progress
             WHERE user_id = ?1 AND comic_id = ?2
             ORDER BY chapter_id ASC",
        )?;
        let rows = stmt.query_map(params![user_id, comic_id], reading_progress_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 页码从 1 开始；`page = 0` 表示未读，`completed = 1` 表示已读完。
    pub fn save_reading_progress(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
        page: i64,
        page_count: i64,
        completed: bool,
    ) -> eyre::Result<ReadingProgressRow> {
        self.save_reading_progress_with_meta(
            user_id, comic_id, chapter_id, page, page_count, completed, None, None,
        )
    }

    /// 保存阅读进度，并同步记录漫画名与章节标题，便于未下载漫画在书架续读。
    #[allow(clippy::too_many_arguments)]
    pub fn save_reading_progress_with_meta(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
        page: i64,
        page_count: i64,
        completed: bool,
        comic_name: Option<&str>,
        chapter_title: Option<&str>,
    ) -> eyre::Result<ReadingProgressRow> {
        let conn = self.lock()?;
        let now = now_unix();
        conn.execute(
            "INSERT INTO reading_progress
                (user_id, comic_id, chapter_id, page, page_count, completed, updated_at,
                 comic_name, chapter_title)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(user_id, comic_id, chapter_id) DO UPDATE SET
                page = excluded.page,
                page_count = excluded.page_count,
                completed = excluded.completed,
                updated_at = excluded.updated_at,
                comic_name = COALESCE(excluded.comic_name, reading_progress.comic_name),
                chapter_title = COALESCE(excluded.chapter_title, reading_progress.chapter_title)",
            params![
                user_id,
                comic_id,
                chapter_id,
                page,
                page_count,
                i64::from(completed),
                now,
                comic_name,
                chapter_title
            ],
        )
        .wrap_err("保存阅读进度失败")?;
        Ok(ReadingProgressRow {
            comic_id,
            chapter_id,
            page,
            page_count,
            completed,
            updated_at: now,
            comic_name: comic_name.map(str::to_string),
            chapter_title: chapter_title.map(str::to_string),
        })
    }

    /// 删除指定章节的阅读进度，返回删除的行数。
    ///
    /// 删除已下载章节时同步清理，避免书架继续显示已经不存在的内容。
    pub fn delete_reading_progress_for_chapter(
        &self,
        user_id: i64,
        comic_id: i64,
        chapter_id: i64,
    ) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn
            .execute(
                "DELETE FROM reading_progress
                 WHERE user_id = ?1 AND comic_id = ?2 AND chapter_id = ?3",
                params![user_id, comic_id, chapter_id],
            )
            .wrap_err("删除章节阅读进度失败")?;
        Ok(deleted as u64)
    }

    /// 删除整本漫画的全部阅读进度，返回删除的行数。
    ///
    /// 删除已下载漫画时同步清理，书架和继续阅读不再保留失效记录。
    pub fn delete_reading_progress_for_comic(
        &self,
        user_id: i64,
        comic_id: i64,
    ) -> eyre::Result<u64> {
        let conn = self.lock()?;
        let deleted = conn
            .execute(
                "DELETE FROM reading_progress WHERE user_id = ?1 AND comic_id = ?2",
                params![user_id, comic_id],
            )
            .wrap_err("删除漫画阅读进度失败")?;
        Ok(deleted as u64)
    }

    /// 返回最近未读完的记录，供“继续阅读”使用。同一本漫画只取最近阅读的一话。
    ///
    /// `limit` 是单页候选行数；`cursor` 是上一页最后一条候选记录的
    /// `(updated_at, comic_id)`，用于游标分页。相比 offset，阅读进度在两页之间
    /// 更新时不会把后续记录整体挪位，也不会因此漏掉漫画。
    pub fn recent_reading_progress(
        &self,
        user_id: i64,
        limit: i64,
        cursor: Option<(i64, i64)>,
    ) -> eyre::Result<Vec<ReadingProgressRow>> {
        // 调用方会多取一行判断是否还有下一页，因此这里允许 101。
        let limit = limit.clamp(1, 101);
        let (cursor_updated_at, cursor_comic_id) = cursor.unwrap_or((0, 0));
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                    comic_name, chapter_title
             FROM (
                SELECT comic_id, chapter_id, page, page_count, completed, updated_at,
                       comic_name, chapter_title,
                       ROW_NUMBER() OVER (
                           PARTITION BY comic_id
                           ORDER BY updated_at DESC, id DESC
                       ) AS row_num
                FROM reading_progress
                WHERE user_id = ?1 AND completed = 0 AND page > 0
             )
             WHERE row_num = 1
               AND (?3 = 0 OR updated_at < ?3 OR (updated_at = ?3 AND comic_id < ?4))
             ORDER BY updated_at DESC, comic_id DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![user_id, limit, cursor_updated_at, cursor_comic_id],
            reading_progress_from_row,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

/// 把阅读进度数据库行转换为内存结构。
fn reading_progress_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReadingProgressRow> {
    Ok(ReadingProgressRow {
        comic_id: row.get(0)?,
        chapter_id: row.get(1)?,
        page: row.get(2)?,
        page_count: row.get(3)?,
        completed: row.get::<_, i64>(4)? != 0,
        updated_at: row.get(5)?,
        comic_name: row.get(6)?,
        chapter_title: row.get(7)?,
    })
}
