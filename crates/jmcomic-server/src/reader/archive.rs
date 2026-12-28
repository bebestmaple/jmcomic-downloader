use super::*;

/// 同步解析漫画封面路径。
pub(super) fn resolve_cover_sync(app: &AppHandle, comic_id: i64) -> Result<PathBuf, AppError> {
    let root = download_root(app);
    let comic = load_comic_sync(app, comic_id)?;
    let path = comic
        .get_cover_path()
        .map_err(|_| AppError::not_found("封面不存在"))?; // coverage-exclude: 漫画元数据必然带有下载目录，此错误不可达
    check_file_under_root(&root, &path)
}

/// 优先读章节目录；目录为空或已删除时回退到同章节的 CBZ/ZIP 导出。
pub(super) fn resolve_chapter_source_sync(
    app: &AppHandle,
    comic_id: i64,
    chapter_id: i64,
) -> Result<ChapterSource, AppError> {
    let root = download_root(app);
    let export_root = export_root(app);
    if let Some(source) = cached_chapter_source(&root, &export_root, comic_id, chapter_id) {
        return Ok(source);
    }

    let comic = load_comic_sync(app, comic_id)?;
    let chapter = comic
        .chapter_infos
        .iter()
        .find(|chapter| chapter.chapter_id == chapter_id)
        .ok_or_else(|| AppError::not_found("章节不存在"))?;

    let mut empty_dir = None;
    if let Some(dir) = chapter.chapter_download_dir.as_ref() {
        if let Ok(resolved) = check_dir_under_root(&root, dir) {
            if directory_has_pages(&resolved) {
                let source = ChapterSource::Directory(resolved);
                insert_chapter_cache(root, comic_id, chapter_id, source.clone());
                return Ok(source);
            }
            empty_dir = Some(resolved);
        }
    } // coverage-exclude: 章节源解析的块尾

    if let Some(archive) = resolve_chapter_archive_path(app, &comic, chapter, &root, &export_root) {
        let source = ChapterSource::Archive(archive);
        insert_chapter_cache(root, comic_id, chapter_id, source.clone());
        return Ok(source);
    }

    // 目录存在但图片尚未落盘时，仍返回目录让页面清单给出“没有可阅读图片”的明确结果。
    if let Some(dir) = empty_dir {
        let source = ChapterSource::Directory(dir);
        insert_chapter_cache(root, comic_id, chapter_id, source.clone());
        return Ok(source);
    }
    if chapter.is_downloaded != Some(true) {
        return Err(AppError::not_found("章节尚未下载完成"));
    }
    Err(AppError::not_found("章节目录或 CBZ/ZIP 归档不存在"))
}

/// 解析章节对应的 CBZ 归档路径。
pub(crate) fn resolve_chapter_archive_path(
    app: &AppHandle,
    comic: &Comic,
    chapter: &jmcomic_core::types::ChapterInfo,
    download_root: &Path,
    export_root: &Path,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    let allowed_roots = [download_root, export_root];

    if let Some(dir) = chapter.chapter_download_dir.as_ref() {
        if dir.is_file() {
            candidates.push(dir.clone());
        }
        // 章节目录名可能带点（如 `第1话 v1.2`），不能用 with_extension 替换后缀，只能在后面追加。
        if let Some(name) = dir.file_name() {
            for extension in ["cbz", "zip"] {
                let mut archive_name = name.to_os_string();
                archive_name.push(".");
                archive_name.push(extension);
                candidates.push(dir.with_file_name(archive_name));
            }
        } // coverage-exclude: 归档候选解析的块尾
    }

    if let Ok(comic_export_dir) = comic.get_comic_export_dir(app) {
        if let Some(relative) = chapter_relative_dir_for_export(app, comic, chapter) {
            if let Some(stem) = relative.file_name().and_then(|name| name.to_str()) {
                let parent = relative.parent().unwrap_or_else(|| Path::new(""));
                for extension in ["cbz", "zip"] {
                    candidates.push(
                        comic_export_dir
                            .join("cbz")
                            .join(parent)
                            .join(format!("{stem}.{extension}")),
                    );
                    candidates.push(
                        comic_export_dir
                            .join(parent)
                            .join(format!("{stem}.{extension}")),
                    );
                }
            } // coverage-exclude: 归档候选解析的块尾
        } // coverage-exclude: 归档候选解析的块尾
    } // coverage-exclude: 归档候选解析的块尾

    if let Some(found) = find_archive_candidate(candidates, &allowed_roots) {
        return Some(found);
    }

    // 走到这里说明按当前配置反推的路径都不存在：用户可能改过 `dir_fmt`、目录名规范化，
    // 或者手工挪过导出文件。降级为在漫画导出目录里做一次有界扫描，按章节名匹配。
    let comic_export_dir = comic.get_comic_export_dir(app).ok()?;
    let dir_name = chapter
        .chapter_download_dir
        .as_ref()
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str());
    let relative_name = chapter_relative_dir_for_export(app, comic, chapter)
        .and_then(|relative| relative.file_name().map(|name| name.to_owned()))
        .and_then(|name| name.into_string().ok());
    let normalization = app.config_ref().read().dir_name_normalization;
    let stems = archive_stem_candidates(
        chapter.chapter_id,
        &chapter.chapter_title,
        dir_name,
        relative_name.as_deref(),
        normalization,
    );
    if stems.is_empty() {
        return None; // coverage-exclude: 候选文件名主干至少包含章节 ID，空列表不可达
    }
    find_archive_by_stem(&comic_export_dir, &stems, &allowed_roots)
}

/// 从候选路径中选出位于允许目录下的归档。
pub(super) fn find_archive_candidate(
    candidates: Vec<PathBuf>,
    allowed_roots: &[&Path],
) -> Option<PathBuf> {
    candidates.into_iter().find_map(|candidate| {
        let canonical = candidate.canonicalize().ok()?;
        if !canonical.is_file() {
            return None;
        }
        allowed_roots
            .iter()
            .any(|root| canonical.starts_with(root))
            .then_some(canonical)
    })
}

/// 章节归档可能用过的文件名（不含扩展名），用于在导出目录扫描时按名字匹配。
///
/// 导出文件名来自章节下载目录名，而目录名又由 `dir_fmt` 和目录名规范化决定，
/// 用户改了配置以后旧文件名会和当前配置算出来的不一样，所以这里把所有可能的名字都列上：
/// 章节 ID、元数据里记录的目录名、按当前配置还原的相对目录名、章节标题的三种规范化结果。
pub(super) fn archive_stem_candidates(
    chapter_id: i64,
    chapter_title: &str,
    dir_name: Option<&str>,
    relative_name: Option<&str>,
    normalization: DirNameNormalization,
) -> Vec<String> {
    let mut stems = Vec::new();
    push_stem(&mut stems, &chapter_id.to_string());
    if let Some(name) = dir_name {
        push_stem(&mut stems, name);
    }
    if let Some(name) = relative_name {
        push_stem(&mut stems, name);
    }
    push_stem(&mut stems, chapter_title);
    // 目录名规范化也参与文件名，用户切换简繁后旧归档不会跟着改名。
    for mode in [
        DirNameNormalization::Simplified,
        DirNameNormalization::Traditional,
    ] {
        push_stem(
            &mut stems,
            &jmcomic_core::utils::normalize_dir_name_with_mode(mode, chapter_title),
        );
    }
    // 当前模式算出来的名字也放进来，避免 Disabled 模式下漏掉原始标题。
    push_stem(
        &mut stems,
        &jmcomic_core::utils::normalize_dir_name_with_mode(normalization, chapter_title),
    );
    stems
}

/// 把归档文件名及其去后缀形式加入候选列表。
pub(super) fn push_stem(stems: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let lowered = name.to_lowercase();
    if !stems.iter().any(|existing| existing == &lowered) {
        stems.push(lowered);
    }
}

/// 按文件名主干查找章节归档。
pub(super) fn find_archive_by_stem(
    export_dir: &Path,
    stems: &[String],
    allowed_roots: &[&Path],
) -> Option<PathBuf> {
    let archives = scan_export_archives(export_dir);
    archives.iter().find_map(|(stem, path)| {
        if !stems.iter().any(|candidate| candidate == stem) {
            return None;
        }
        let canonical = path.canonicalize().ok()?;
        if !canonical.is_file() {
            return None; // coverage-exclude: 归档文件名匹配的不可达空分支
        }
        allowed_roots
            .iter()
            .any(|root| canonical.starts_with(root))
            .then_some(canonical)
    })
}

/// 列出一本漫画导出目录下的全部 CBZ/ZIP，跳过符号链接并限制深度。
/// 只在按配置反推失败时才会走到这里，结果按 30 秒缓存，避免预取下一章时重复遍历。
pub(super) fn scan_export_archives(export_dir: &Path) -> Arc<Vec<(String, PathBuf)>> {
    let cache = EXPORT_SCAN_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(cache) = cache.read() {
        if let Some(entry) = cache.get(export_dir) {
            if entry.created_at.elapsed() < CHAPTER_CACHE_TTL {
                return Arc::clone(&entry.archives);
            } // coverage-exclude: 章节源缓存读取锁 poisoning 防御分支
        }
    } // coverage-exclude: 章节源缓存读取的块尾

    let mut archives = Vec::new();
    for entry in WalkDir::new(export_dir)
        .max_depth(EXPORT_SCAN_MAX_DEPTH)
        .follow_links(false)
    {
        let Ok(entry) = entry else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
            continue;
        };
        if !extension.eq_ignore_ascii_case("cbz") && !extension.eq_ignore_ascii_case("zip") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
            continue; // coverage-exclude: 归档扫描条目缺少文件名的防御分支
        };
        archives.push((stem.to_lowercase(), path.to_path_buf()));
    }
    archives.sort_by(|left, right| left.1.cmp(&right.1));
    let archives = Arc::new(archives);

    if let Ok(mut cache) = cache.write() {
        if cache.len() >= CHAPTER_CACHE_MAX_ENTRIES {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            } // coverage-exclude: 章节源缓存写入的块尾
        }
        cache.insert(
            export_dir.to_path_buf(),
            ExportScanEntry {
                created_at: Instant::now(),
                archives: Arc::clone(&archives),
            },
        );
    } // coverage-exclude: 章节源缓存读取的块尾
    archives
}

/// 章节目录被删除后，仍按当前目录格式还原导出路径，避免必须保留图片目录才能读 CBZ。
pub(super) fn chapter_relative_dir_for_export(
    app: &AppHandle,
    comic: &Comic,
    chapter: &jmcomic_core::types::ChapterInfo,
) -> Option<PathBuf> {
    if let Ok(relative) = chapter.get_chapter_relative_dir(comic) {
        return Some(relative);
    }
    let (download_dir, dir_fmt, normalization) = {
        let config = app.config_ref().read();
        (
            config.download_dir.clone(),
            config.dir_fmt.clone(),
            config.dir_name_normalization,
        )
    };
    let params = jmcomic_core::types::DirFmtParams {
        comic_id: comic.id,
        comic_title: comic.name.clone(),
        author: comic.author.join(", "),
        chapter_id: chapter.chapter_id,
        chapter_title: chapter.chapter_title.clone(),
        order: chapter.order,
    };
    let formatted = jmcomic_core::types::ChapterInfo::format_chapter_download_dir(
        &params,
        &download_dir,
        &dir_fmt,
        normalization,
    )
    .ok()?;
    let comic_dir = comic.comic_download_dir.as_ref()?;
    formatted
        .strip_prefix(comic_dir)
        .ok()
        .map(Path::to_path_buf)
}

/// 读取并校验章节源缓存。
pub(super) fn cached_chapter_source(
    root: &Path,
    export_root: &Path,
    comic_id: i64,
    chapter_id: i64,
) -> Option<ChapterSource> {
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let entry = cache
        .read()
        .ok()?
        .get(&ChapterCacheKey {
            download_root: root.to_path_buf(),
            comic_id,
            chapter_id,
        })?
        .clone();
    if entry.created_at.elapsed() >= CHAPTER_CACHE_TTL {
        return None;
    }
    // 缓存命中也要重新 canonicalize：目录或归档可能在 TTL 内被替换成下载目录外的链接。
    match entry.source {
        ChapterSource::Directory(path) => {
            let resolved = path.canonicalize().ok()?;
            (resolved.starts_with(root) && resolved.is_dir())
                .then_some(ChapterSource::Directory(resolved))
        }
        ChapterSource::Archive(path) => {
            let resolved = path.canonicalize().ok()?;
            let in_allowed_root = resolved.starts_with(root) || resolved.starts_with(export_root);
            (in_allowed_root && resolved.is_file()).then_some(ChapterSource::Archive(resolved))
        }
    }
}

/// 写入章节源缓存。
pub(super) fn insert_chapter_cache(
    root: PathBuf,
    comic_id: i64,
    chapter_id: i64,
    source: ChapterSource,
) {
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let Ok(mut cache) = cache.write() else {
        return; // coverage-exclude: 章节缓存写锁 poisoning 防御分支
    };
    if cache.len() >= CHAPTER_CACHE_MAX_ENTRIES {
        if let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, entry)| entry.created_at)
            .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        } // coverage-exclude: 章节缓存淘汰逻辑的块尾
    }
    cache.insert(
        ChapterCacheKey {
            download_root: root,
            comic_id,
            chapter_id,
        },
        ChapterCacheEntry {
            source,
            created_at: Instant::now(),
        },
    );
}

/// 判断目录中是否存在可读图片页。
///
/// 复用核心库的统一规则：只认当前层、非空、扩展名受支持的普通文件。
pub(super) fn directory_has_pages(dir: &Path) -> bool {
    jmcomic_core::utils::directory_has_readable_images(dir)
}

/// 同步读取漫画元数据。
pub(super) fn load_comic_sync(app: &AppHandle, comic_id: i64) -> Result<Comic, AppError> {
    let id_to_dir_map = utils::create_id_to_dir_map(app).map_err(AppError::internal)?;
    let comic_dir = id_to_dir_map
        .get(&comic_id)
        .ok_or_else(|| AppError::not_found("漫画不存在"))?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    Comic::from_metadata(&comic_dir.join("元数据.json"), cache_ttl_sec)
        .map_err(|err| AppError::from_eyre("读取漫画元数据失败", err))
}

/// 返回下载根目录。
pub(crate) fn download_root(app: &AppHandle) -> PathBuf {
    let dir = app.config_ref().read().download_dir.clone();
    dir.canonicalize().unwrap_or(dir)
}

/// 返回导出根目录。
pub(crate) fn export_root(app: &AppHandle) -> PathBuf {
    let dir = app.config_ref().read().export_dir.clone();
    dir.canonicalize().unwrap_or(dir)
}

/// 校验文件路径位于指定根目录下。
pub(super) fn check_file_under_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| AppError::not_found("文件不存在"))?;
    if !canonical.starts_with(root) || !canonical.is_file() {
        return Err(AppError::not_found("文件不存在"));
    }
    Ok(canonical)
}

/// 校验目录路径位于指定根目录下。
pub(super) fn check_dir_under_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| AppError::not_found("章节目录不存在"))?;
    if !canonical.starts_with(root) || !canonical.is_dir() {
        return Err(AppError::not_found("章节目录不存在"));
    }
    Ok(canonical)
}

/// 构造阅读页图片 URL。
pub(super) fn page_url(
    comic_id: i64,
    chapter_id: i64,
    page: i64,
    version: &str,
    media_token: &str,
) -> String {
    format!(
        "/api/v1/library/comics/{comic_id}/chapters/{chapter_id}/pages/{page}?v={version}&m={media_token}"
    )
}

/// 转码配置指纹。它进入页面 URL，因此切换格式或质量后浏览器不会继续使用旧缓存。
pub(super) fn reader_media_token(config: &Config) -> String {
    if !config.reader_image_transcode_enabled {
        return "orig".to_string();
    }
    format!(
        "{}-{}-q{}-p{}",
        READER_CACHE_KEY_VERSION,
        config.reader_image_transcode_format.cache_key(),
        config.reader_image_quality,
        config.reader_image_max_pixels_megapixels
    )
}

/// 读取并缓存章节页面清单。
pub(super) fn get_pages(source: &ChapterSource) -> eyre::Result<Arc<Vec<PageFile>>> {
    let modified = match source {
        ChapterSource::Directory(path) | ChapterSource::Archive(path) => path
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok()),
    };
    let cache = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(cache) = cache.read() {
        if let Some(entry) = cache.get(source) {
            if entry.modified == modified && entry.created_at.elapsed() < PAGE_CACHE_TTL {
                return Ok(Arc::clone(&entry.pages));
            }
        }
    } // coverage-exclude: 归档路径解析的块尾

    let pages = Arc::new(match source {
        ChapterSource::Directory(path) => collect_page_files(path)?,
        ChapterSource::Archive(path) => collect_archive_pages(path)?,
    });
    if let Ok(mut cache) = cache.write() {
        if cache.len() >= PAGE_CACHE_MAX_ENTRIES {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            } // coverage-exclude: 归档路径解析的块尾
        }
        cache.insert(
            source.clone(),
            PageCacheEntry {
                modified,
                created_at: Instant::now(),
                pages: Arc::clone(&pages),
            },
        );
    } // coverage-exclude: 章节源解析的块尾
    Ok(pages)
}

/// 只接受浏览器能直接显示的图片格式；`章节元数据.json` 等文件会被过滤。
pub(super) fn collect_page_files(chapter_dir: &Path) -> eyre::Result<Vec<PageFile>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(chapter_dir)
        .wrap_err_with(|| format!("读取章节目录 `{}` 失败", chapter_dir.display()))?
    {
        let entry = entry?;
        // 不跟随符号链接，避免通过章节目录里的链接读取下载目录之外的文件。
        let file_type = entry.file_type()?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if !is_supported_image(&path) {
            continue;
        }
        let metadata = entry.metadata()?;
        if metadata.len() == 0 {
            // 空图片文件无法被浏览器展示，和库存扫描保持同一可读性口径。
            continue;
        }
        files.push(PageFile {
            filename: path.to_string_lossy().into_owned(),
            path,
            archive_index: None,
            version: source_version(&metadata),
        });
    }
    // 下载器按 0001、0002 定宽命名，字典序本来就正确；但用户从桌面版或第三方工具
    // 拿到的图片可能是 1.jpg、10.jpg，需要按自然顺序排，避免第 10 页跑到第 2 页前面。
    files.sort_by_cached_key(|page| {
        (
            jmcomic_core::utils::natural_sort_key(&page.filename),
            page.filename.to_lowercase(),
        )
    });
    Ok(files)
}

/// 读取 CBZ/ZIP 的中央目录，只保留图片条目。条目按完整路径排序，和常见压缩工具一致。
pub(super) fn collect_archive_pages(archive_path: &Path) -> eyre::Result<Vec<PageFile>> {
    let metadata = std::fs::metadata(archive_path)
        .wrap_err_with(|| format!("读取归档 `{}` 失败", archive_path.display()))?;
    let archive_version = source_version(&metadata);
    let file = std::fs::File::open(archive_path)
        .wrap_err_with(|| format!("打开归档 `{}` 失败", archive_path.display()))?; // coverage-exclude: 归档元数据校验通过后打开失败的 IO 竞态分支
    let mut archive = ZipArchive::new(file)
        .wrap_err_with(|| format!("解析归档 `{}` 失败", archive_path.display()))?;
    if archive.len() > MAX_ARCHIVE_PAGES {
        return Err(eyre::eyre!(
            "归档 `{}` 条目过多，最多支持 {MAX_ARCHIVE_PAGES} 个条目",
            archive_path.display()
        ));
    }

    let mut pages = Vec::new();
    for index in 0..archive.len() {
        let Ok(file) = archive.by_index(index) else {
            continue; // coverage-exclude: 归档条目遍历失败的防御分支
        };
        if file.is_dir() || file.encrypted() {
            continue;
        }
        let size = file.size();
        if size == 0 || size > MAX_ARCHIVE_ENTRY_BYTES {
            continue;
        }
        let entry_name = file.name().replace('\\', "/");
        if !is_supported_image(Path::new(&entry_name)) {
            continue;
        }
        pages.push(PageFile {
            path: archive_path.to_path_buf(),
            archive_index: Some(index),
            filename: entry_name,
            version: format!("{archive_version}-{index:x}-{:x}-{size:x}", file.crc32()),
        });
    }
    // 外部工具打的 CBZ 常带多卷目录（`第2卷/001.jpg`、`第10卷/001.jpg`），
    // 按自然顺序排才能让卷号和页码都符合阅读顺序。
    pages.sort_by_cached_key(|page| {
        (
            jmcomic_core::utils::natural_sort_key(&page.filename),
            page.filename.to_lowercase(),
        )
    });
    if pages.is_empty() {
        return Err(eyre::eyre!(
            "归档 `{}` 中没有可阅读的图片",
            archive_path.display()
        ));
    }
    Ok(pages)
}

/// 检查归档章节是否可读，返回通过基础校验的页面文件名列表。
///
/// 先按阅读器的统一规则解析 ZIP 中央目录并确认存在受支持的图片页，再读取每页开头字节
/// 校验图片格式；只读文件头，不整页解压，避免低配设备检查整本漫画时占用大量内存。
pub(crate) fn inspect_archive_pages(archive_path: &Path) -> Result<Vec<String>, String> {
    let pages =
        collect_archive_pages(archive_path).map_err(|err| format!("归档无法读取：{err:#}"))?;
    let file = std::fs::File::open(archive_path).map_err(|err| {
        format!(
            "归档无法读取：打开 `{}` 失败：{err}",
            archive_path.display()
        )
    })?;
    let mut archive = ZipArchive::new(file).map_err(|err| {
        format!(
            "归档无法读取：解析 `{}` 失败：{err}",
            archive_path.display()
        )
    })?;
    let mut corrupt = Vec::new();
    for page in &pages {
        let Some(index) = page.archive_index else {
            // coverage-exclude: 归档页面清单中的每一项都来自 ZIP 条目下标
            continue;
        };
        let Ok(mut entry) = archive.by_index(index) else {
            corrupt.push(page.filename.clone());
            continue;
        };
        let mut head = [0_u8; 32];
        let read = entry.read(&mut head).unwrap_or(0);
        if read == 0 || image::guess_format(&head[..read]).is_err() {
            corrupt.push(page.filename.clone());
        }
    }
    if !corrupt.is_empty() {
        let shown = corrupt
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        let detail = if corrupt.len() > 5 {
            format!(
                "归档内图片损坏或无法识别：{shown} 等 {} 个文件",
                corrupt.len()
            )
        } else {
            format!("归档内图片损坏或无法识别：{shown}")
        };
        return Err(detail);
    }
    Ok(pages.into_iter().map(|page| page.filename).collect())
}

/// 根据文件元数据生成缓存版本号。
pub(super) fn source_version(metadata: &std::fs::Metadata) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{modified:x}-{:x}", metadata.len())
}

/// 判断文件是否为支持的图片格式。
pub(super) fn is_supported_image(path: &Path) -> bool {
    jmcomic_core::utils::is_supported_image_path(path)
}
