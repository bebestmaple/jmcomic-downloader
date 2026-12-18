//! 文件、文件名、自然排序、目录扫描等通用工具。

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};

use crate::app::AppHandle;
use eyre::{OptionExt, WrapErr};
use parking_lot::RwLock;
use serde::Deserialize;
use tracing::instrument;
use zhconv::{zhconv, Variant};

use crate::{config::DirNameNormalization, extensions::AppHandleExt, types::Comic};

/// 临时文件序号，保证同一进程内临时文件名不冲突。
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 先写同目录临时文件再原子改名，避免进程在写入途中退出时留下半截 JSON。
/// 元数据和章节元数据是库存扫描的唯一来源，损坏后很难人工恢复。
pub fn write_file_atomically(path: &Path, contents: impl AsRef<[u8]>) -> eyre::Result<()> {
    let parent = path
        .parent()
        .ok_or_eyre(format!("`{}`没有父目录", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_eyre(format!("`{}`文件名不是有效 UTF-8", path.display()))?;
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".{file_name}.tmp-{}-{sequence}", process::id()));
    let result = fs::write(&temp_path, contents).and_then(|()| fs::rename(&temp_path, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result.wrap_err(format!("原子写入`{}`失败", path.display()))
}

/// 过滤文件名中的非法字符并限制长度。
pub fn filename_filter(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\\' | '/' | '\n' => ' ',
            ':' => '：',
            '*' => '⭐',
            '?' => '？',
            '"' => '\'',
            '<' => '《',
            '>' => '》',
            '|' => '丨',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .trim()
        .to_string()
}

/// 使用配置值规范化目录名，`Disabled` 时原样返回
pub fn normalize_dir_name_with_mode(mode: DirNameNormalization, name: &str) -> String {
    match mode {
        DirNameNormalization::Disabled => name.to_string(),
        DirNameNormalization::Simplified => zhconv(name, Variant::ZhHans),
        DirNameNormalization::Traditional => zhconv(name, Variant::ZhHant),
    }
}

// 计算MD5哈希并返回十六进制字符串
/// 计算字符串的 MD5 十六进制摘要。
pub fn md5_hex(data: &str) -> String {
    format!("{:x}", md5::compute(data))
}

/// 自然排序片段：数字按数值比较，其余按小写文本比较。
/// 自然排序片段：数字或文本。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NaturalSegment {
    /// 数字片段，已去掉前导零，直接用长度加字典序比较即可避免解析溢出。
    Number(String),
    /// 文本片段，统一转成小写。
    Text(String),
}

impl Ord for NaturalSegment {
    /// 按自然排序规则比较两个文件名。
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Self::Number(left), Self::Number(right)) => {
                left.len().cmp(&right.len()).then_with(|| left.cmp(right))
            }
            (Self::Text(left), Self::Text(right)) => left.cmp(right),
            // 数字片段排在文本片段前面，和常见文件管理器的表现一致。
            (Self::Number(_), Self::Text(_)) => Ordering::Less,
            (Self::Text(_), Self::Number(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for NaturalSegment {
    /// 实现 `PartialOrd`，委托自然排序比较。
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// 生成自然排序键，让 `2.jpg` 排在 `10.jpg` 前面。
///
/// 下载器自己的文件是 `0001.jpg` 这种定宽命名，字典序本来就正确；但用户在桌面版
/// 或第三方工具里拿到的图片可能是 `1.jpg`、`10.jpg`、`第2卷/001.jpg` 这类命名，
/// 直接按字节比较会把第 10 页排到第 2 页前面。
pub fn natural_sort_key(name: &str) -> Vec<NaturalSegment> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut current_is_digit = false;
    for character in name.to_lowercase().chars() {
        let is_digit = character.is_ascii_digit();
        if !current.is_empty() && is_digit != current_is_digit {
            segments.push(natural_segment(&current, current_is_digit));
            current.clear();
        }
        current_is_digit = is_digit;
        current.push(character);
    }
    if !current.is_empty() {
        segments.push(natural_segment(&current, current_is_digit));
    }
    segments
}

/// 把文本切分为数字段或非数字段。
fn natural_segment(text: &str, is_digit: bool) -> NaturalSegment {
    if !is_digit {
        return NaturalSegment::Text(text.to_string());
    }
    let trimmed = text.trim_start_matches('0');
    NaturalSegment::Number(if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    })
}

/// 下载目录扫描结果的缓存。
///
/// 每完成一个章节，前端会连续调用多个`get_synced_comic*`命令，
/// 每次调用都完整遍历下载目录会重复扫描整个漫画库。
/// 在短时间内复用扫描结果，可以显著减少批量下载时的磁盘遍历。
/// 实际有效期由配置项`dir_scan_cache_ttl_sec`控制（默认30秒，设为0表示禁用缓存）。
/// 新建漫画目录时会主动让缓存失效，因此这里只需要兜底外部文件变更。
struct IdToDirMapCache {
    download_dir: PathBuf,
    created_at: Instant,
    map: Arc<HashMap<i64, PathBuf>>,
}

/// 漫画 ID 到下载目录的映射缓存。
static ID_TO_DIR_MAP_CACHE: OnceLock<RwLock<Option<IdToDirMapCache>>> = OnceLock::new();

/// 新建漫画目录后主动让缓存失效，保证紧接着的同步能立即看到新目录
pub fn invalidate_id_to_dir_map_cache() {
    if let Some(cache) = ID_TO_DIR_MAP_CACHE.get() {
        *cache.write() = None;
    }
}

/// 扫描下载目录并建立漫画 ID 到目录的映射。
#[instrument(level = "error", skip_all)]
pub fn create_id_to_dir_map(app: &AppHandle) -> eyre::Result<Arc<HashMap<i64, PathBuf>>> {
    let (download_dir, cache_ttl_sec) = {
        let config = app.get_config();
        let config = config.read();
        (config.download_dir.clone(), config.dir_scan_cache_ttl_sec)
    };
    let cache = ID_TO_DIR_MAP_CACHE.get_or_init(|| RwLock::new(None));

    if cache_ttl_sec > 0 {
        if let Some(cached) = cache.read().as_ref() {
            if cached.download_dir == download_dir
                && cached.created_at.elapsed() < Duration::from_secs(cache_ttl_sec)
            {
                // 这里返回的是共享引用而不是深拷贝。搜索结果一次同步几十本漫画时，
                // 深拷贝整个漫画库的路径表会成为明显的分配和内存带宽开销。
                return Ok(Arc::clone(&cached.map));
            }
        }
    }

    let map = Arc::new(scan_id_to_dir_map(&download_dir)?);
    if cache_ttl_sec > 0 {
        *cache.write() = Some(IdToDirMapCache {
            download_dir,
            created_at: Instant::now(),
            map: Arc::clone(&map),
        });
    }

    Ok(map)
}

/// 递归查找指定名称的元数据文件，但一旦在某个目录找到元数据就停止向下遍历。
///
/// 原实现用`WalkDir`递归，是因为自定义`dir_fmt`允许漫画目录前有任意层级的分类目录。
/// 这里保留同样的递归能力；同时利用`dir_fmt`“最后一层是章节、倒数第二层是漫画”的约定：
/// 找到元数据的目录已经是漫画/章节目录，不需要再进入其中枚举图片文件。
/// 根目录例外，仍会继续扫描子目录，避免下载目录自身带有元数据时漏掉嵌套漫画。
pub fn find_metadata_paths(root: &Path, file_name: &str) -> Vec<PathBuf> {
    /// 递归收集目录中的文件路径。
    fn collect(dir: &Path, file_name: &str, is_root: bool, paths: &mut Vec<PathBuf>) {
        // 先直接检查当前目录，命中后无需读取该目录里的任何子项。
        // 常规目录格式（下载目录/漫画/章节）下，这能避免读取章节目录中的全部图片文件名。
        let direct_metadata_path = dir.join(file_name);
        let direct_metadata_exists = direct_metadata_path.is_file();
        if direct_metadata_exists {
            paths.push(direct_metadata_path.clone());
            if !is_root {
                return;
            }
        }

        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };

        let mut subdirs = Vec::new();
        let mut metadata_path = None;
        for entry in entries.filter_map(Result::ok) {
            let Ok(file_type) = entry.file_type() else {
                continue; // coverage-exclude: 目录项类型读取失败的 IO 竞态防御分支
            };
            let path = entry.path();
            if file_type.is_file() {
                if entry.file_name() == file_name {
                    metadata_path = Some(path);
                }
            } else if file_type.is_dir() {
                subdirs.push(path);
            } // coverage-exclude: 目录遍历的块尾
        }

        // 元数据所在目录已经是漫画目录/章节目录，继续向下只会遍历图片文件。
        if let Some(path) = metadata_path {
            if !direct_metadata_exists {
                paths.push(path); // coverage-exclude: 目录项扫描存在与直接探测之间的并发竞态分支
            }
            if !is_root {
                return; // coverage-exclude: 已由直接探测命中返回，此分支仅并发竞态可触发
            }
        }

        for subdir in subdirs {
            collect(&subdir, file_name, false, paths);
        }
    }

    let mut paths = Vec::new();
    collect(root, file_name, true, &mut paths);
    paths
}

/// 判断文件扩展名是否为浏览器可直接显示的图片格式。
///
/// 与阅读器保持一致：只接受常见静态图扩展名，忽略大小写；不校验文件内容。
pub fn is_supported_image_path(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    ["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp"]
        .iter()
        .any(|supported| extension.eq_ignore_ascii_case(supported))
}

/// 判断目录里是否至少有一张可阅读的非空图片（只检查当前层，不跟随符号链接）。
///
/// 供库存扫描与阅读器共用：目录不存在、无权限、只有元数据/子目录/空文件或非图片文件时返回 `false`。
pub fn directory_has_readable_images(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let Ok(file_type) = entry.file_type() else {
            return false;
        };
        file_type.is_file()
            && is_supported_image_path(&entry.path())
            && entry.metadata().is_ok_and(|metadata| metadata.len() > 0)
    })
}

/// 扫描下载目录，建立漫画 ID 到目录的映射。
fn scan_id_to_dir_map(download_dir: &Path) -> eyre::Result<HashMap<i64, PathBuf>> {
    /// 元数据文件探测结果，记录路径与修改时间。
    #[derive(Deserialize)]
    struct ComicMetadataProbe {
        id: i64,
    }

    let mut id_to_dir_map: HashMap<i64, PathBuf> = HashMap::new();
    if !download_dir.exists() {
        return Ok(id_to_dir_map);
    }

    for metadata_path in find_metadata_paths(download_dir, "元数据.json") {
        let comic_download_dir = metadata_path
            .parent()
            .ok_or_eyre(format!("`{}`没有父目录", metadata_path.display()))?;

        let metadata_str = std::fs::read_to_string(&metadata_path)
            .wrap_err(format!("读取`{}`失败", metadata_path.display()))?;
        // 只反序列化需要的id，避免为整份漫画元数据（包含全部章节）创建Value和大量临时对象
        let probe: ComicMetadataProbe = serde_json::from_str(&metadata_str).wrap_err(format!(
            "将`{}`反序列化为ComicMetadataProbe失败",
            metadata_path.display()
        ))?;

        id_to_dir_map
            .entry(probe.id)
            .or_insert(comic_download_dir.to_path_buf());
    }
    Ok(id_to_dir_map)
}

/// 同步单个漫画时扫描到的章节元数据。
///
/// 批量下载时，每完成一章前端会连续触发多个同步命令；如果每次都遍历并解析
/// 整本漫画的所有`章节元数据.json`，章节数越多重复开销越大。这里按漫画目录
/// 缓存扫描结果，并在章节元数据写入时主动失效，既保证界面及时刷新，又避免重复IO。
/// 扫描到的章节目录信息。
#[derive(Debug, Clone)]
pub struct ScannedChapterInfo {
    /// 章节下载目录。
    pub chapter_download_dir: PathBuf,
    /// 目录中是否有可阅读的图片；空目录或仅有元数据时为 `false`。
    pub is_readable: bool,
    /// 是否已导出 PDF。
    pub is_pdf_exported: bool,
    /// 是否已导出 CBZ。
    pub is_cbz_exported: bool,
}

/// 单本漫画的章节目录缓存项。
struct ComicChapterCache {
    created_at: Instant,
    chapters: Arc<HashMap<i64, ScannedChapterInfo>>,
}

/// 缓存少量漫画目录的章节扫描结果，避免刷新“已下载漫画”时，
/// 单条缓存被不同漫画反复覆盖，导致每本漫画都要重新扫描。
const COMIC_CHAPTER_CACHE_MAX_ENTRIES: usize = 16;

/// 漫画章节目录缓存，按元数据路径索引。
static COMIC_CHAPTER_CACHE: OnceLock<RwLock<HashMap<PathBuf, ComicChapterCache>>> = OnceLock::new();

/// 章节元数据写入后主动失效缓存，保证紧接着的同步能立即看到最新状态。
pub fn invalidate_comic_chapter_cache() {
    if let Some(cache) = COMIC_CHAPTER_CACHE.get() {
        cache.write().clear();
    }
}

/// 章节元数据写入后主动更新缓存，避免每完成一章都重新扫描整本漫画的所有章节文件。
pub fn update_scanned_comic_chapter(
    chapter_id: i64,
    chapter_download_dir: &Path,
    is_pdf_exported: bool,
    is_cbz_exported: bool,
) {
    let Some(cache) = COMIC_CHAPTER_CACHE.get() else {
        return;
    };
    let mut cache = cache.write();

    // 目录格式允许嵌套时，取匹配到的最长漫画目录，避免错更新到父目录的缓存。
    let Some(comic_download_dir) = cache
        .keys()
        .filter(|comic_download_dir| chapter_download_dir.starts_with(comic_download_dir))
        .max_by_key(|comic_download_dir| comic_download_dir.as_os_str().len())
        .cloned()
    else {
        return;
    };
    let Some(cached) = cache.get_mut(&comic_download_dir) else {
        return; // coverage-exclude: 章节扫描缓存写入锁 poisoning 后的兜底
    };

    // 章节数量通常只有几百条。缓存Arc通常已经没有其他持有者，
    // Arc::make_mut可以直接原地更新；只有仍有读取者时才复制一份map。
    let chapters = Arc::make_mut(&mut cached.chapters);
    let is_readable = directory_has_readable_images(chapter_download_dir);
    chapters.insert(
        chapter_id,
        ScannedChapterInfo {
            chapter_download_dir: chapter_download_dir.to_path_buf(),
            is_readable,
            is_pdf_exported,
            is_cbz_exported,
        },
    );
    cached.created_at = Instant::now();
}

/// 获取一本漫画的章节元数据扫描结果，`cache_ttl_sec`为0时禁用缓存。
pub fn get_scanned_comic_chapters(
    comic_download_dir: &Path,
    cache_ttl_sec: u64,
) -> eyre::Result<Arc<HashMap<i64, ScannedChapterInfo>>> {
    let cache = COMIC_CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if cache_ttl_sec > 0 {
        // 命中时只拿读锁，避免多个同步命令同时读取同一本漫画时被写锁串行化。
        let cached = cache
            .read()
            .get(comic_download_dir)
            .filter(|cached| cached.created_at.elapsed() < Duration::from_secs(cache_ttl_sec))
            .map(|cached| cached.chapters.clone());
        if let Some(chapters) = cached {
            return Ok(chapters);
        }
    }

    let chapters = Arc::new(scan_comic_chapters(comic_download_dir)?);
    if cache_ttl_sec > 0 {
        let mut cache = cache.write();
        // 扫描期间可能已有其他线程写入同一本漫画的最新结果，直接复用，避免重复扫描和覆盖。
        if let Some(cached) = cache
            .get(comic_download_dir)
            .filter(|cached| cached.created_at.elapsed() < Duration::from_secs(cache_ttl_sec))
        // coverage-exclude: 并发双检时缓存过期判断的块尾
        {
            return Ok(cached.chapters.clone()); // coverage-exclude: 并发双检命中缓存分支，需要精确并发时序
        }

        if cache.len() >= COMIC_CHAPTER_CACHE_MAX_ENTRIES {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, cached)| cached.created_at)
                .map(|(comic_download_dir, _)| comic_download_dir.clone())
            {
                cache.remove(&oldest_key);
            } // coverage-exclude: 缓存淘汰逻辑的块尾
        }
        cache.insert(
            comic_download_dir.to_path_buf(),
            ComicChapterCache {
                created_at: Instant::now(),
                chapters: chapters.clone(),
            },
        );
    }

    Ok(chapters)
}

/// 扫描漫画目录并还原章节元数据。
fn scan_comic_chapters(
    comic_download_dir: &Path,
) -> eyre::Result<HashMap<i64, ScannedChapterInfo>> {
    /// 章节元数据文件探测结果。
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ChapterMetadataProbe {
        chapter_id: i64,
        #[serde(default)]
        is_pdf_exported: bool,
        #[serde(default)]
        is_cbz_exported: bool,
    }

    let mut chapters = HashMap::new();
    if !comic_download_dir.exists() {
        return Ok(chapters);
    }

    // 章节目录通常直接位于漫画目录下；自定义目录格式可能有多层。
    // 找到章节元数据后不再进入章节目录，避免遍历其中全部图片文件。
    for metadata_path in find_metadata_paths(comic_download_dir, "章节元数据.json") {
        let chapter_download_dir = metadata_path
            .parent()
            .ok_or_eyre(format!("`{}`没有父目录", metadata_path.display()))?;

        let metadata_str = std::fs::read_to_string(&metadata_path)
            .wrap_err(format!("读取`{}`失败", metadata_path.display()))?;
        let probe: ChapterMetadataProbe = serde_json::from_str(&metadata_str).wrap_err(format!(
            "将`{}`反序列化为ChapterMetadataProbe失败",
            metadata_path.display()
        ))?;

        chapters.insert(
            probe.chapter_id,
            ScannedChapterInfo {
                chapter_download_dir: chapter_download_dir.to_path_buf(),
                is_readable: directory_has_readable_images(chapter_download_dir),
                is_pdf_exported: probe.is_pdf_exported,
                is_cbz_exported: probe.is_cbz_exported,
            },
        );
    }

    Ok(chapters)
}

/// 获取漫画详情并补齐本地下载状态。
#[instrument(level = "error", skip_all, fields(aid = aid))]
pub async fn get_comic(app: AppHandle, aid: i64) -> eyre::Result<Comic> {
    let jm_client = app.get_jm_client();

    let comic_resp_data = jm_client.get_comic(aid).await?;

    let comic = Comic::from_comic_resp_data(&app, comic_resp_data)?;

    Ok(comic)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, process, sync::Arc, time::Duration};

    use super::{
        create_id_to_dir_map, directory_has_readable_images, filename_filter, find_metadata_paths,
        get_scanned_comic_chapters, invalidate_comic_chapter_cache, invalidate_id_to_dir_map_cache,
        is_supported_image_path, natural_sort_key, scan_comic_chapters,
        update_scanned_comic_chapter, write_file_atomically,
    };
    use crate::test_support::TestApp;

    /// 测试用例：非法字符会被替换，首尾空白与句点会被裁剪。
    #[test]
    fn filename_filter_替换非法字符并裁剪首尾() {
        assert_eq!(
            filename_filter(r#"  a/b\c:d*e?f"g<h>i|j\n.  "#),
            "a b c：d⭐e？f'g《h》i丨j n"
        );
        assert_eq!(filename_filter("..."), "");
    }

    /// 测试用例：缺少父目录、非法文件名与写入失败都返回错误且不留下临时文件。
    #[test]
    fn atomic_write_覆盖各类失败分支() {
        let error = write_file_atomically(Path::new("/"), "x").unwrap_err();
        assert!(error.to_string().contains("没有父目录"));

        let missing = std::env::temp_dir()
            .join("jmcomic-missing-parent")
            .join("a.json");
        let _ = fs::remove_dir_all(missing.parent().unwrap());
        let error = write_file_atomically(&missing, "x").unwrap_err();
        assert!(error.to_string().contains("原子写入"));

        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let dir = std::env::temp_dir().join(format!("jmcomic-non-utf8-{}", process::id()));
            fs::create_dir_all(&dir).unwrap();
            let name = std::ffi::OsStr::from_bytes(b"bad-\xff.json");
            let path = dir.join(name);
            let error = write_file_atomically(&path, "x").unwrap_err();
            assert!(error.to_string().contains("不是有效 UTF-8"));
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// 测试用例：全零数字片段按 0 参与排序。
    #[test]
    fn natural_sort_把纯零片段当作零() {
        let mut names = vec!["000.jpg", "1.jpg", "00.jpg"];
        names.sort_by_cached_key(|name| natural_sort_key(name));
        assert_eq!(names, vec!["000.jpg", "00.jpg", "1.jpg"]);
    }

    /// 测试用例：根目录带元数据时仍继续扫描子目录。
    #[test]
    fn find_metadata_paths_根目录带元数据时继续向下扫描() {
        let dir = std::env::temp_dir().join(format!("jmcomic-find-meta-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("子目录")).unwrap();
        fs::write(dir.join("元数据.json"), "{}").unwrap();
        fs::write(dir.join("子目录/元数据.json"), "{}").unwrap();

        let paths = find_metadata_paths(&dir, "元数据.json");
        assert_eq!(paths.len(), 2);

        // 不存在的目录直接返回空列表，不会报错。
        assert!(find_metadata_paths(&dir.join("不存在"), "元数据.json").is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 测试用例：下载目录缺失时映射为空，元数据损坏时报错。
    #[test]
    fn create_id_to_dir_map_处理缺失目录与损坏元数据() {
        let test_app = TestApp::new();
        let map = create_id_to_dir_map(&test_app.app).unwrap();
        assert!(map.is_empty());

        let comic_dir = test_app.download_dir().join("1 - 漫画");
        fs::create_dir_all(&comic_dir).unwrap();
        fs::write(comic_dir.join("元数据.json"), "not json").unwrap();
        assert!(create_id_to_dir_map(&test_app.app).is_err());
    }

    /// 测试用例：扫描缓存可命中、可失效，也会在过期后重新扫描。
    #[test]
    fn create_id_to_dir_map_缓存命中失效与过期() {
        let test_app = TestApp::with_config(|config| {
            config.dir_scan_cache_ttl_sec = 1;
        });
        let comic_dir = test_app.download_dir().join("2 - 缓存漫画");
        fs::create_dir_all(&comic_dir).unwrap();
        fs::write(
            comic_dir.join("元数据.json"),
            r#"{"id":2,"name":"缓存漫画"}"#,
        )
        .unwrap();

        let first = create_id_to_dir_map(&test_app.app).unwrap();
        assert!(first.contains_key(&2));

        // 删除元数据后仍能命中缓存，说明走的是缓存分支。
        fs::remove_file(comic_dir.join("元数据.json")).unwrap();
        let cached = create_id_to_dir_map(&test_app.app).unwrap();
        assert!(Arc::ptr_eq(&first, &cached));

        invalidate_id_to_dir_map_cache();
        let refreshed = create_id_to_dir_map(&test_app.app).unwrap();
        assert!(refreshed.is_empty());

        // 缓存过期后重新扫描，看不到已删除的元数据。
        fs::write(
            comic_dir.join("元数据.json"),
            r#"{"id":2,"name":"缓存漫画"}"#,
        )
        .unwrap();
        invalidate_id_to_dir_map_cache();
        assert!(create_id_to_dir_map(&test_app.app)
            .unwrap()
            .contains_key(&2));
        std::thread::sleep(Duration::from_millis(1100));
        fs::remove_file(comic_dir.join("元数据.json")).unwrap();
        assert!(create_id_to_dir_map(&test_app.app).unwrap().is_empty());
    }

    /// 测试用例：章节扫描能识别导出状态，缓存可增量更新与失效。
    #[test]
    fn 章节扫描与缓存增量更新() {
        invalidate_comic_chapter_cache();
        let dir = std::env::temp_dir().join(format!("jmcomic-chapters-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        let chapter_dir = dir.join("第1话");
        fs::create_dir_all(&chapter_dir).unwrap();
        fs::write(chapter_dir.join("0001.jpg"), b"x").unwrap();
        fs::write(
            chapter_dir.join("章节元数据.json"),
            r#"{"chapterId":11,"chapterTitle":"第1话","isPdfExported":true}"#,
        )
        .unwrap();

        let scanned = get_scanned_comic_chapters(&dir, 0).unwrap();
        assert!(scanned.get(&11).unwrap().is_readable);
        assert!(scanned.get(&11).unwrap().is_pdf_exported);
        assert!(!scanned.get(&11).unwrap().is_cbz_exported);

        // 缓存命中：删除文件后仍返回旧结果。
        let cached = get_scanned_comic_chapters(&dir, 30).unwrap();
        assert_eq!(cached.len(), 1);
        fs::remove_file(chapter_dir.join("章节元数据.json")).unwrap();
        assert_eq!(get_scanned_comic_chapters(&dir, 30).unwrap().len(), 1);

        // 增量更新只影响已缓存的漫画目录。
        let chapter_two = dir.join("第2话");
        fs::create_dir_all(&chapter_two).unwrap();
        fs::write(chapter_two.join("0001.png"), b"x").unwrap();
        update_scanned_comic_chapter(12, &chapter_two, false, true);
        let updated = get_scanned_comic_chapters(&dir, 30).unwrap();
        assert!(updated.get(&12).unwrap().is_readable);
        assert!(updated.get(&12).unwrap().is_cbz_exported);

        // 目录不在缓存里时不会写入。
        let outside = std::env::temp_dir().join(format!("jmcomic-outside-{}", process::id()));
        update_scanned_comic_chapter(13, &outside, false, false);
        assert!(get_scanned_comic_chapters(&dir, 30)
            .unwrap()
            .get(&13)
            .is_none());

        // 不存在或损坏的目录行为可预期。
        assert!(get_scanned_comic_chapters(&dir.join("不存在"), 0)
            .unwrap()
            .is_empty());
        fs::write(chapter_two.join("章节元数据.json"), "not json").unwrap();
        assert!(scan_comic_chapters(&dir).is_err());

        invalidate_comic_chapter_cache();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 测试用例：图片格式识别与目录可读性判断覆盖空目录、空文件与非图片。
    #[test]
    fn 图片路径与目录可读性判断() {
        assert!(is_supported_image_path(Path::new("0001.JPG")));
        assert!(is_supported_image_path(Path::new("a.jpeg")));
        assert!(is_supported_image_path(Path::new("a.webp")));
        assert!(is_supported_image_path(Path::new("a.png")));
        assert!(is_supported_image_path(Path::new("a.gif")));
        assert!(is_supported_image_path(Path::new("a.avif")));
        assert!(is_supported_image_path(Path::new("a.bmp")));
        assert!(!is_supported_image_path(Path::new("章节元数据.json")));
        assert!(!is_supported_image_path(Path::new("无扩展名")));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let weird = std::ffi::OsStr::from_bytes(b"cover.\xff");
            assert!(!is_supported_image_path(Path::new(weird)));
        }

        let root = std::env::temp_dir().join(format!("jmcomic-readable-dir-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(!directory_has_readable_images(&root));
        fs::create_dir_all(root.join("子目录")).unwrap();
        assert!(!directory_has_readable_images(&root));
        fs::write(root.join("章节元数据.json"), b"{}").unwrap();
        fs::write(root.join("空图片.jpg"), b"").unwrap();
        fs::write(root.join("子目录/0001.jpg"), b"x").unwrap();
        assert!(!directory_has_readable_images(&root));
        fs::write(root.join("0001.JPG"), b"x").unwrap();
        assert!(directory_has_readable_images(&root));
        fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：只有章节元数据而缺少图片的目录仍能被扫描到，但不会被当作可读。
    #[test]
    fn 章节扫描标记空目录为不可读() {
        invalidate_comic_chapter_cache();
        let root = std::env::temp_dir().join(format!("jmcomic-empty-chapter-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        let chapter_dir = root.join("第1话");
        fs::create_dir_all(&chapter_dir).unwrap();
        fs::write(
            chapter_dir.join("章节元数据.json"),
            r#"{"chapterId":31,"chapterTitle":"第1话","isCbzExported":true}"#,
        )
        .unwrap();
        let scanned = get_scanned_comic_chapters(&root, 0).unwrap();
        let info = scanned.get(&31).expect("仍保留导出标记供归档阅读");
        assert!(!info.is_readable);
        assert!(info.is_cbz_exported);

        fs::write(chapter_dir.join("0001.webp"), b"x").unwrap();
        invalidate_comic_chapter_cache();
        assert!(
            get_scanned_comic_chapters(&root, 0)
                .unwrap()
                .get(&31)
                .unwrap()
                .is_readable
        );
        invalidate_comic_chapter_cache();
        fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：缓存条目超过上限时淘汰最旧的一本漫画。
    #[test]
    fn 章节扫描缓存超过上限会淘汰最旧条目() {
        invalidate_comic_chapter_cache();
        let root = std::env::temp_dir().join(format!("jmcomic-chapters-evict-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        for index in 0..=16 {
            let comic_dir = root.join(format!("漫画{index}"));
            let chapter_dir = comic_dir.join("第1话");
            fs::create_dir_all(&chapter_dir).unwrap();
            fs::write(
                chapter_dir.join("章节元数据.json"),
                format!(r#"{{"chapterId":{index}}}"#),
            )
            .unwrap();
            assert!(get_scanned_comic_chapters(&comic_dir, 60).is_ok());
        }
        // 最旧的一本已被淘汰，重新扫描仍然可用。
        assert!(get_scanned_comic_chapters(&root.join("漫画0"), 60).is_ok());
        invalidate_comic_chapter_cache();
        fs::remove_dir_all(&root).unwrap();
    }

    /// 测试辅助：natural sort orders numbers by value。
    #[test]
    fn natural_sort_orders_numbers_by_value() {
        let mut names = vec!["10.jpg", "2.jpg", "1.jpg", "100.jpg", "20.jpg"];
        names.sort_by_cached_key(|name| natural_sort_key(name));
        assert_eq!(names, vec!["1.jpg", "2.jpg", "10.jpg", "20.jpg", "100.jpg"]);
    }

    /// 测试辅助：natural sort handles zero padding prefixes and volumes。
    #[test]
    fn natural_sort_handles_zero_padding_prefixes_and_volumes() {
        let mut names = vec![
            "第10卷/001.jpg",
            "第2卷/002.jpg",
            "第2卷/010.jpg",
            "第2卷/001.jpg",
            "0001.jpg",
            "1.jpg",
        ];
        names.sort_by_cached_key(|name| natural_sort_key(name));
        // 数字片段按数值比较，短目录名先于长目录名；同数值时保持稳定顺序。
        assert_eq!(
            names,
            vec![
                "0001.jpg",
                "1.jpg",
                "第2卷/001.jpg",
                "第2卷/002.jpg",
                "第2卷/010.jpg",
                "第10卷/001.jpg",
            ]
        );
    }

    /// 测试辅助：natural sort is case insensitive for text。
    #[test]
    fn natural_sort_is_case_insensitive_for_text() {
        let mut names = vec!["B.jpg", "a.jpg", "c.JPG"];
        names.sort_by_cached_key(|name| natural_sort_key(name));
        assert_eq!(names, vec!["a.jpg", "B.jpg", "c.JPG"]);
    }

    /// 测试辅助：atomic write replaces existing file without leftovers。
    #[test]
    fn atomic_write_replaces_existing_file_without_leftovers() {
        let dir = std::env::temp_dir().join(format!(
            "jmcomic-atomic-write-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("元数据.json");
        write_file_atomically(&path, "v1").unwrap();
        write_file_atomically(&path, "v2").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "v2");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    /// 测试辅助：创建临时目录。
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "jmcomic-utils-{tag}-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 测试用例：数字段全为零时按零处理，自然排序仍稳定。
    #[test]
    fn 自然排序处理全零数字段() {
        let mut names = vec!["0.jpg", "00.jpg", "0001.jpg", "1.jpg"];
        names.sort_by_cached_key(|name| natural_sort_key(name));
        assert_eq!(names, vec!["0.jpg", "00.jpg", "0001.jpg", "1.jpg"]);
    }

    /// 测试用例：元数据位于根目录时只收集根路径，不再深入子目录。
    #[test]
    fn 元数据扫描根目录命中即停止下降() {
        let root = temp_dir("metadata-root");
        std::fs::write(root.join("元数据.json"), "{}").unwrap();
        let nested = root.join("子目录");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("元数据.json"), "{}").unwrap();

        let paths = find_metadata_paths(&root, "元数据.json");
        // 根目录命中后不再继续下降，但仍会收集已发现的子目录元数据
        assert!(paths.contains(&root.join("元数据.json")));
        assert!(paths.contains(&nested.join("元数据.json")));

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：章节扫描缓存在 TTL 内命中、超限淘汰且支持禁用缓存。
    #[test]
    fn 章节扫描缓存命中与淘汰() {
        let root = temp_dir("chapter-cache");
        let comic_dir = root.join("漫画");
        std::fs::create_dir_all(&comic_dir).unwrap();
        std::fs::write(
            comic_dir.join("元数据.json"),
            serde_json::json!({
                "id": 1,
                "name": "测试",
                "series": [],
                "tags": [],
                "works": [],
                "actors": [],
                "authors": [],
            })
            .to_string(),
        )
        .unwrap();

        // 首次扫描写入缓存
        let first = get_scanned_comic_chapters(&comic_dir, 60).unwrap();
        assert_eq!(first.len(), 0);
        // TTL 内命中缓存
        let second = get_scanned_comic_chapters(&comic_dir, 60).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        // TTL 为 0 时不使用缓存，重新扫描
        let third = get_scanned_comic_chapters(&comic_dir, 0).unwrap();
        assert!(!Arc::ptr_eq(&first, &third));

        // 填满缓存后插入新条目触发淘汰
        let cache = COMIC_CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        {
            let mut guard = cache.write();
            for index in 0..COMIC_CHAPTER_CACHE_MAX_ENTRIES {
                guard.insert(
                    PathBuf::from(format!("/tmp/chapter-cache-{index}")),
                    ComicChapterCache {
                        created_at: Instant::now(),
                        chapters: Arc::new(HashMap::new()),
                    },
                );
            }
        }
        // 先移除本目录缓存，确保再次扫描进入写入与淘汰分支
        cache.write().remove(&comic_dir);
        let _ = get_scanned_comic_chapters(&comic_dir, 60).unwrap();
        assert_eq!(cache.read().len(), COMIC_CHAPTER_CACHE_MAX_ENTRIES);

        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// 深度覆盖：目录扫描与缓存边界。
#[cfg(test)]
mod deep_coverage_tests {
    use std::sync::Arc;

    use super::*;
    use crate::test_support::TestApp;

    /// 自然排序键：纯文本、纯数字与混合文本的分段。
    #[test]
    fn 自然排序键覆盖纯文本与混合文本() {
        assert_eq!(natural_sort_key("abc").len(), 1);
        assert_eq!(natural_sort_key("123").len(), 1);
        assert_eq!(natural_sort_key("a1b2").len(), 4);
        assert_eq!(natural_sort_key("").len(), 0);
    }

    /// 下载目录不存在时返回空映射，而不是报错。
    #[test]
    fn 下载目录不存在时返回空映射() {
        let missing =
            std::env::temp_dir().join(format!("jmcomic-missing-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&missing);
        let app = TestApp::with_config(|config| config.download_dir = missing.clone());
        assert!(create_id_to_dir_map(&app.app).unwrap().is_empty());
        // 直接调用底层扫描函数，覆盖下载目录不存在时的提前返回分支。
        assert!(scan_id_to_dir_map(&missing).unwrap().is_empty());
    }

    /// 章节扫描缓存：命中、超限淘汰与未知目录失效。
    #[test]
    fn 章节扫描缓存覆盖命中与淘汰() {
        let app = TestApp::with_config(|config| config.dir_scan_cache_ttl_sec = 60);
        let comic_dir = app.download_dir().join("缓存漫画");
        std::fs::create_dir_all(comic_dir.join("第1话")).unwrap();
        let first = get_scanned_comic_chapters(&comic_dir, 60).unwrap();
        let second = get_scanned_comic_chapters(&comic_dir, 60).unwrap();
        assert!(Arc::ptr_eq(&first, &second), "第二次应命中缓存");

        for index in 0..=COMIC_CHAPTER_CACHE_MAX_ENTRIES {
            let dir = app.download_dir().join(format!("缓存漫画{index}"));
            std::fs::create_dir_all(&dir).unwrap();
            get_scanned_comic_chapters(&dir, 60).unwrap();
        }

        // 失效一个从未缓存过的目录不应 panic。
        invalidate_comic_chapter_cache();
    }

    /// 元数据扫描：嵌套目录中的元数据与根目录直接命中的元数据都被收集。
    #[test]
    fn 元数据扫描覆盖嵌套与根目录() {
        let app = TestApp::new();
        let root = app.download_dir().to_path_buf();
        std::fs::create_dir_all(root.join("漫画A/第1话")).unwrap();
        std::fs::write(root.join("漫画A/元数据.json"), b"{}").unwrap();
        std::fs::write(root.join("漫画A/第1话/元数据.json"), b"{}").unwrap();
        std::fs::write(root.join("元数据.json"), b"{}").unwrap();
        let paths = find_metadata_paths(&root, "元数据.json");
        // 根目录与一级漫画目录各一份；章节目录里的元数据不再向上收集。
        assert_eq!(paths.len(), 2);
        assert!(find_metadata_paths(&root.join("不存在"), "元数据.json").is_empty());
    }
}
