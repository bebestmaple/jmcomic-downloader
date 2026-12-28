//! 章节落盘替换、元数据写入与漫画封面下载公共逻辑。
//!
//! 下载任务与在线阅读都需要把临时目录原子替换为正式章节目录并写入元数据；
//! 这里统一实现备份、回滚、按章节串行锁与封面下载，避免两套实现各自处理导致并发覆盖。

use std::path::{Path, PathBuf};

use eyre::{eyre, OptionExt, WrapErr};
use tokio::fs;

use crate::{
    app::AppHandle,
    extensions::AppHandleExt,
    jm_client::cover_url,
    types::{ChapterInfo, Comic},
    utils,
};

/// 章节正式目录替换时对旧页面的处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChapterFinalizePolicy {
    /// 完全替换旧章节目录，用于重新下载整章。
    Replace,
    /// 保留旧目录中与当前章节页数对应的页面，用于在线阅读补齐残缺章节目录时避免丢页。
    PreserveExistingPages(usize),
}

/// 查找章节内指定页的已存在图片文件。
fn find_chapter_page_file(dir: &Path, page: usize) -> Option<PathBuf> {
    let stem = format!("{page:04}");
    ["jpg", "png", "webp", "gif"]
        .into_iter()
        .find_map(|extension| {
            let path = dir.join(format!("{stem}.{extension}"));
            std::fs::metadata(&path)
                .is_ok_and(|metadata| metadata.len() > 0)
                .then_some(path)
        })
}

/// 在持有章节落盘锁的情况下合并旧章节目录中的页面到暂存目录。
async fn preserve_existing_pages(
    staging_dir: &Path,
    chapter_download_dir: &Path,
    page_count: usize,
) -> eyre::Result<()> {
    if !chapter_download_dir.is_dir() {
        return Ok(());
    }
    for page in 1..=page_count {
        if find_chapter_page_file(staging_dir, page).is_some() {
            continue;
        }
        let Some(source) = find_chapter_page_file(chapter_download_dir, page) else {
            continue;
        };
        let file_name = source
            .file_name()
            .ok_or_else(|| eyre!("章节页面文件名无效: {}", source.display()))?;
        let destination = staging_dir.join(file_name);
        fs::copy(&source, &destination).await.wrap_err(format!(
            "合并已有章节页面`{}`到暂存目录失败",
            source.display()
        ))?;
    }
    Ok(())
}

/// 把暂存章节目录原子替换为正式目录，并写入漫画与章节元数据。
///
/// 返回 `true` 表示已完成替换；暂存目录不存在时返回 `false`，用于并发请求下的幂等收尾。
/// 同一章节的下载与在线阅读共用同一把锁，替换失败或元数据写入失败时会恢复旧目录。
pub async fn finalize_chapter_directory(
    app: &AppHandle,
    comic: &Comic,
    chapter_info: &ChapterInfo,
    staging_dir: &Path,
    policy: ChapterFinalizePolicy,
) -> eyre::Result<bool> {
    let lock = app
        .get_download_manager()
        .chapter_finalize_lock(chapter_info.chapter_id);
    let _guard = lock.lock().await;
    if !staging_dir.is_dir() {
        return Ok(false);
    }
    let chapter_download_dir = chapter_info
        .chapter_download_dir
        .as_ref()
        .ok_or_eyre("`chapter_download_dir`字段为`None`")?;
    if let ChapterFinalizePolicy::PreserveExistingPages(page_count) = policy {
        preserve_existing_pages(staging_dir, chapter_download_dir, page_count).await?;
    }

    let chapter_dir_name = chapter_download_dir.file_name().map_or_else(
        || "chapter".to_string(), // coverage-exclude: 章节目录没有文件名时的兜底命名，路径字段恒有文件名
        |name| name.to_string_lossy().to_string(),
    );
    let backup_dir = chapter_download_dir.with_file_name(format!(
        ".{chapter_dir_name}.replacing-{}",
        uuid::Uuid::new_v4()
    ));
    let has_backup = if chapter_download_dir.exists() {
        fs::rename(chapter_download_dir, &backup_dir)
            .await
            .wrap_err(format!(
                "备份旧章节目录`{}`失败",
                chapter_download_dir.display()
            ))?;
        true
    } else {
        false
    };

    if let Err(err) = fs::rename(staging_dir, chapter_download_dir).await {
        if has_backup {
            if let Err(restore_err) = fs::rename(&backup_dir, chapter_download_dir).await {
                tracing::error!(
                    error = ?restore_err,
                    backup = %backup_dir.display(),
                    "恢复旧章节目录失败，备份目录已保留"
                );
            }
        }
        return Err(err).wrap_err(format!(
            "将暂存目录`{}`重命名为`{}`失败",
            staging_dir.display(),
            chapter_download_dir.display()
        ));
    }

    let metadata_result = (|| -> eyre::Result<()> {
        comic.ensure_comic_metadata()?;
        chapter_info.save_chapter_metadata()?;
        Ok(())
    })();
    if let Err(err) = metadata_result {
        // 元数据写入失败时把目录移回暂存并恢复旧目录，保证下一次读取或重试仍可继续完成保存。
        if let Err(restore_err) = fs::rename(chapter_download_dir, staging_dir).await {
            tracing::error!(
                error = ?restore_err,
                staging = %staging_dir.display(),
                "元数据写入失败后移回暂存目录失败"
            );
        }
        if has_backup {
            if let Err(restore_err) = fs::rename(&backup_dir, chapter_download_dir).await {
                tracing::error!(
                    error = ?restore_err,
                    backup = %backup_dir.display(),
                    "元数据写入失败后恢复旧章节目录失败"
                );
            }
        }
        return Err(err.wrap_err("写入章节元数据失败，已回滚章节目录"));
    }

    if has_backup {
        if let Err(err) = fs::remove_dir_all(&backup_dir).await {
            tracing::warn!(
                error = ?err,
                backup = %backup_dir.display(),
                "删除旧章节目录备份失败，可稍后手动清理"
            );
        }
    }
    utils::invalidate_id_to_dir_map_cache();
    utils::invalidate_comic_chapter_cache();
    Ok(true)
}

/// 按配置补齐漫画封面：已存在时跳过，缺封面时下载并原子写入 `cover.jpg`。
///
/// 多个章节并发调用时按漫画 ID 串行化，返回 `true` 表示本次新写入封面。
pub async fn ensure_comic_cover(app: &AppHandle, comic: &Comic) -> eyre::Result<bool> {
    if !app.get_config().read().should_download_cover {
        return Ok(false);
    }
    let cover_path = comic.get_cover_path().wrap_err("获取封面路径失败")?;
    let lock = app.get_download_manager().cover_lock(comic.id);
    let _guard = lock.lock().await;
    if std::fs::metadata(&cover_path).is_ok_and(|metadata| metadata.len() > 0) {
        tracing::trace!("封面已存在，跳过下载");
        return Ok(false);
    }
    if let Some(parent) = cover_path.parent() {
        std::fs::create_dir_all(parent)
            .wrap_err(format!("创建漫画目录`{}`失败", parent.display()))?;
    }
    let url = cover_url(comic.id);
    let (img_data, _format) = app
        .get_jm_client()
        .get_img_data_and_format(&url)
        .await
        .wrap_err(format!("下载图片`{url}`失败"))?;
    utils::write_file_atomically(&cover_path, img_data)
        .wrap_err(format!("保存图片`{}`失败", cover_path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{comic_json, MockEnv};

    /// 生成带默认下载目录字段的测试漫画。
    fn comic_with_chapter(env: &MockEnv, id: i64, chapter_id: i64) -> Comic {
        let mut comic: Comic =
            serde_json::from_str(&comic_json(id, "落盘测试漫画", &[chapter_id])).unwrap();
        comic
            .update_download_dir_fields_by_fmt(&env.app.app)
            .expect("计算下载目录");
        comic
    }

    /// 替换正式目录、写入元数据、幂等处理缺失暂存目录，并清理旧备份。
    #[test]
    fn finalize_replaces_existing_directory_and_writes_metadata() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let comic = comic_with_chapter(&env, 101, 201);
            let chapter = &comic.chapter_infos[0];
            let chapter_dir = chapter.chapter_download_dir.clone().unwrap();
            let staging = chapter_dir.with_file_name(".staging-replace");
            std::fs::create_dir_all(&chapter_dir).unwrap();
            std::fs::write(chapter_dir.join("0001.jpg"), b"old-page").unwrap();
            std::fs::write(chapter_dir.join("0009.jpg"), b"old-extra").unwrap();
            std::fs::create_dir_all(&staging).unwrap();
            std::fs::write(staging.join("0001.jpg"), b"new-page").unwrap();

            assert!(finalize_chapter_directory(
                &env.app.app,
                &comic,
                chapter,
                &staging,
                ChapterFinalizePolicy::Replace,
            )
            .await
            .expect("替换章节成功"));
            assert_eq!(
                std::fs::read(chapter_dir.join("0001.jpg")).unwrap(),
                b"new-page"
            );
            assert!(
                !chapter_dir.join("0009.jpg").exists(),
                "重新下载应完全替换旧页面"
            );
            assert!(chapter_dir.join("章节元数据.json").is_file());
            assert!(comic
                .comic_download_dir
                .as_ref()
                .unwrap()
                .join("元数据.json")
                .is_file());
            let leftovers = std::fs::read_dir(comic.comic_download_dir.as_ref().unwrap())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().contains(".replacing-"))
                .count();
            assert_eq!(leftovers, 0, "替换备份应被清理");

            // 暂存目录已经被移走时再次调用按幂等成功返回 false。
            assert!(!finalize_chapter_directory(
                &env.app.app,
                &comic,
                chapter,
                &staging,
                ChapterFinalizePolicy::Replace,
            )
            .await
            .expect("重复收尾成功"));
        });
    }

    /// 保留策略只合并当前页数范围内的旧页面，不搬运超出范围的旧页。
    #[test]
    fn finalize_preserves_existing_pages_within_page_count() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let comic = comic_with_chapter(&env, 102, 202);
            let chapter = &comic.chapter_infos[0];
            let chapter_dir = chapter.chapter_download_dir.clone().unwrap();
            let staging = chapter_dir.with_file_name(".staging-preserve");
            std::fs::create_dir_all(&chapter_dir).unwrap();
            std::fs::write(chapter_dir.join("0001.png"), b"old-one").unwrap();
            std::fs::write(chapter_dir.join("0003.png"), b"old-three").unwrap();
            std::fs::create_dir_all(&staging).unwrap();
            std::fs::write(staging.join("0002.png"), b"new-two").unwrap();

            assert!(finalize_chapter_directory(
                &env.app.app,
                &comic,
                chapter,
                &staging,
                ChapterFinalizePolicy::PreserveExistingPages(2),
            )
            .await
            .expect("保留旧页替换成功"));
            assert_eq!(
                std::fs::read(chapter_dir.join("0001.png")).unwrap(),
                b"old-one"
            );
            assert_eq!(
                std::fs::read(chapter_dir.join("0002.png")).unwrap(),
                b"new-two"
            );
            assert!(
                !chapter_dir.join("0003.png").exists(),
                "超出页数的旧页不应保留"
            );
        });
    }

    /// 元数据写入失败时恢复旧目录并把新页面移回暂存目录。
    #[test]
    fn finalize_rolls_back_when_metadata_write_fails() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let comic = comic_with_chapter(&env, 103, 203);
            let chapter = &comic.chapter_infos[0];
            let chapter_dir = chapter.chapter_download_dir.clone().unwrap();
            let staging = chapter_dir.with_file_name(".staging-rollback");
            std::fs::create_dir_all(&chapter_dir).unwrap();
            std::fs::write(chapter_dir.join("0001.png"), b"old-one").unwrap();
            std::fs::create_dir_all(staging.join("章节元数据.json")).unwrap();
            std::fs::write(staging.join("0002.png"), b"new-two").unwrap();

            let error = finalize_chapter_directory(
                &env.app.app,
                &comic,
                chapter,
                &staging,
                ChapterFinalizePolicy::Replace,
            )
            .await
            .expect_err("元数据写入失败应报错");
            assert!(format!("{error:?}").contains("写入章节元数据失败"));
            assert_eq!(
                std::fs::read(chapter_dir.join("0001.png")).unwrap(),
                b"old-one",
                "旧章节目录应被恢复"
            );
            assert!(
                staging.join("0002.png").is_file(),
                "新页面应移回暂存目录便于重试"
            );
        });
    }

    /// 封面按配置下载、已存在时不覆盖，关闭配置时不落盘。
    #[test]
    fn cover_respects_config_and_skips_existing_file() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let comic = comic_with_chapter(&env, 104, 204);
            let cover_path = comic.get_cover_path().unwrap();

            // 默认夹具关闭封面下载。
            assert!(!ensure_comic_cover(&env.app.app, &comic).await.unwrap());
            assert!(!cover_path.exists());

            let mut config = env.app.app.get_config().read().clone();
            config.should_download_cover = true;
            env.app.app.replace_config(config);
            assert!(ensure_comic_cover(&env.app.app, &comic).await.unwrap());
            assert!(cover_path.is_file());
            let first = std::fs::read(&cover_path).unwrap();
            assert!(!first.is_empty());

            // 已存在封面时不重复下载或覆盖。
            std::fs::write(&cover_path, b"existing-cover").unwrap();
            assert!(!ensure_comic_cover(&env.app.app, &comic).await.unwrap());
            assert_eq!(std::fs::read(&cover_path).unwrap(), b"existing-cover");
        });
    }
}
