use super::*;

/// 直接返回原图响应。
pub(super) async fn serve_plain_image(path: PathBuf, headers: HeaderMap) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(AppError::not_found("图片不存在"));
    }
    let version = source_version(&metadata);
    let content_type = mime_guess::from_path(&path)
        .first_or_octet_stream()
        .to_string();
    let etag = format!("\"{version}-o\"");
    serve_file(
        &path,
        &headers,
        &etag,
        &content_type,
        CACHE_CONTROL_SHORT,
        false,
    )
    .await
}

/// 图片转码目标格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageTarget {
    Jpeg,
    Webp,
    Png,
}

impl ImageTarget {
    /// 返回转码目标格式的扩展名。
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Png => "png",
        }
    }

    /// 返回转码目标格式的 MIME。
    pub(super) fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Png => "image/png",
        }
    }

    /// 返回用于 ETag 的格式后缀。
    pub(super) fn etag_suffix(self) -> &'static str {
        match self {
            Self::Jpeg => "j",
            Self::Webp => "w",
            Self::Png => "p",
        }
    }
}

/// 根据配置和 Accept 头选择图片输出格式。
pub(super) fn choose_target(
    config: &Config,
    headers: &HeaderMap,
    source: &Path,
) -> Option<ImageTarget> {
    if !config.reader_image_transcode_enabled {
        return None;
    }
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("*/*");
    let explicit = match config.reader_image_transcode_format {
        ReaderImageTranscodeFormat::Auto => None,
        ReaderImageTranscodeFormat::Jpeg => Some(ImageTarget::Jpeg),
        ReaderImageTranscodeFormat::Webp => Some(ImageTarget::Webp),
        ReaderImageTranscodeFormat::Png => Some(ImageTarget::Png),
    };
    let target = explicit.unwrap_or_else(|| auto_target(source, accept));
    if !accepts_image(accept, target.mime()) {
        return None;
    }
    // 源文件已经是目标格式时不再重新编码：JPEG 再压一次只会掉画质，其他格式也没有收益。
    if source_extension(source) == target.extension() {
        return None;
    }
    Some(target)
}

/// 根据源图透明通道和客户端支持自动选择格式。
pub(super) fn auto_target(source: &Path, accept: &str) -> ImageTarget {
    let extension = source_extension(source);
    let accepts_webp = accepts_image(accept, "image/webp");
    let accepts_jpeg = accepts_image(accept, "image/jpeg");
    let accepts_png = accepts_image(accept, "image/png");
    // PNG/GIF/BMP 常带透明或大色块，优先无损 WebP；其余情况 JPEG 编码最快，适合低配设备。
    if matches!(extension.as_str(), "png" | "gif" | "bmp") && accepts_webp {
        return ImageTarget::Webp;
    }
    if accepts_jpeg {
        return ImageTarget::Jpeg;
    }
    if accepts_webp {
        return ImageTarget::Webp;
    }
    if accepts_png {
        return ImageTarget::Png;
    }
    ImageTarget::Png
}

/// 判断 Accept 头是否接受指定 MIME。
pub(super) fn accepts_image(accept: &str, mime: &str) -> bool {
    accept.split(',').any(|part| {
        let mut pieces = part.split(';');
        let media = pieces.next().unwrap_or("").trim();
        if media != mime && media != "image/*" && media != "*/*" {
            return false;
        }
        let mut quality = 1.0_f32;
        for parameter in pieces {
            let Some((name, value)) = parameter.trim().split_once('=') else {
                continue;
            };
            if name.eq_ignore_ascii_case("q") {
                quality = value.trim().parse().unwrap_or(0.0);
            } // coverage-exclude: 图片响应缓存头的块尾
        }
        quality > 0.0
    })
}

/// 返回源文件的小写扩展名。
pub(super) fn source_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// 按需转码并返回阅读图片。
pub(super) async fn serve_image(
    source_path: &Path,
    source_name: &str,
    source_version: &str,
    headers: &HeaderMap,
    config: &Config,
    cache_dir: &Path,
    query: &PageImageQuery,
) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(source_path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() {
        return Err(AppError::not_found("图片不存在"));
    }
    let source_len = metadata.len();
    if source_len == 0 {
        return Err(AppError::not_found("图片为空"));
    }
    let media_token = reader_media_token(config);
    let versioned = query.v.as_deref() == Some(source_version)
        && query.m.as_deref() == Some(media_token.as_str());
    let cache_control = if versioned {
        CACHE_CONTROL_IMMUTABLE
    } else {
        CACHE_CONTROL_SHORT
    };
    let source_name_path = Path::new(source_name);
    let target = choose_target(config, headers, source_name_path);

    let mut served_path = source_path.to_path_buf();
    let mut content_type = mime_guess::from_path(source_name_path)
        .first_or_octet_stream()
        .to_string();
    let mut etag = format!("\"{source_version}-o\"");

    if let Some(target) = target {
        let cache_path = transcode_cache_path(
            cache_dir,
            source_path,
            source_version,
            target,
            config.reader_image_quality,
            &media_token,
        );
        if cache_is_fresh(&cache_path, config.reader_image_cache_ttl_hours).await {
            touch_cache(&cache_path);
            served_path = cache_path;
            content_type = target.mime().to_string();
            etag = format!("\"{source_version}-{}\"", target.etag_suffix());
        } else {
            let converted = transcode_to_cache(
                source_path,
                &cache_path,
                target,
                config.reader_image_quality,
                config.reader_image_max_pixels_megapixels,
            )
            .await;
            if converted.is_some() {
                served_path = cache_path;
                content_type = target.mime().to_string();
                etag = format!("\"{source_version}-{}\"", target.etag_suffix());
            } else {
                let _ = tokio::fs::remove_file(&cache_path).await;
            }
        }
    }

    serve_file(
        &served_path,
        headers,
        &etag,
        &content_type,
        cache_control,
        config.reader_image_transcode_enabled,
    )
    .await
}

/// 把归档中的单页流式解压到缓存。缓存键包含归档版本、条目下标和 CRC，归档被替换后不会串页。
pub(super) async fn materialize_archive_page(
    page: &PageFile,
    cache_dir: &Path,
    cache_ttl_hours: u64,
) -> ApiResult<PathBuf> {
    let extension = source_extension(Path::new(&page.filename));
    if extension.is_empty() {
        return Err(AppError::not_found("归档页面格式不支持"));
    }
    let cache_path = archive_entry_cache_path(cache_dir, page, &extension);
    if cache_is_fresh(&cache_path, cache_ttl_hours).await {
        touch_cache(&cache_path);
        return Ok(cache_path);
    }
    let Ok(_permit) = ARCHIVE_LIMITER
        .get_or_init(|| Semaphore::new(transcode_max_concurrency()))
        .acquire()
        .await
    else {
        return Err(AppError::internal("归档解压并发控制已关闭")); // coverage-exclude: 全局解压信号量不会关闭，此分支不可达
    };

    let page = page.clone();
    let target = cache_path.clone();
    tokio::task::spawn_blocking(move || extract_archive_entry(&page, &target))
        .await
        .map_err(AppError::internal)?
        .map_err(|err| AppError::from_eyre("解压归档页面失败", err))?;
    Ok(cache_path)
}

/// 生成归档内页面的缓存路径。
pub(super) fn archive_entry_cache_path(
    cache_dir: &Path,
    page: &PageFile,
    extension: &str,
) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(b"archive-entry");
    hasher.update([0]);
    hasher.update(page.path.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(page.version.as_bytes());
    hasher.update([0]);
    hasher.update(
        page.archive_index
            .unwrap_or_default()
            .to_string()
            .as_bytes(),
    );
    hasher.update([0]);
    hasher.update(page.filename.as_bytes());
    let key = URL_SAFE_NO_PAD.encode(hasher.finalize());
    cache_dir.join(format!("{key}.{extension}"))
}

/// 把归档中的单页解压到缓存路径。
pub(super) fn extract_archive_entry(page: &PageFile, cache_path: &Path) -> eyre::Result<()> {
    let index = page
        .archive_index
        .ok_or_else(|| eyre::eyre!("归档页面缺少条目下标"))?;
    let file = std::fs::File::open(&page.path)
        .wrap_err_with(|| format!("打开归档 `{}` 失败", page.path.display()))?;
    let mut archive = ZipArchive::new(file)
        .wrap_err_with(|| format!("解析归档 `{}` 失败", page.path.display()))?;
    let mut entry = archive
        .by_index(index)
        .wrap_err_with(|| format!("读取归档 `{}` 第 {index} 项失败", page.path.display()))?;
    if entry.is_dir() || entry.encrypted() {
        return Err(eyre::eyre!("归档条目不可读"));
    }
    if entry.name().replace('\\', "/") != page.filename {
        return Err(eyre::eyre!("归档条目已变化，请重新打开章节"));
    }
    if entry.size() == 0 || entry.size() > MAX_ARCHIVE_ENTRY_BYTES {
        return Err(eyre::eyre!("归档条目大小异常（{} 字节）", entry.size()));
    }

    let parent = cache_path
        .parent()
        .ok_or_else(|| eyre::eyre!("缓存路径没有父目录"))?;
    std::fs::create_dir_all(parent)
        .wrap_err_with(|| format!("创建缓存目录 `{}` 失败", parent.display()))?;
    let name = cache_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| eyre::eyre!("缓存文件名不是有效 UTF-8"))?;
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".{name}.tmp-{}-{sequence}", std::process::id()));

    let result = (|| -> eyre::Result<u64> {
        let output = std::fs::File::create(&temp_path)
            .wrap_err_with(|| format!("创建临时文件 `{}` 失败", temp_path.display()))?; // coverage-exclude: 缓存临时文件创建失败的 IO 防御分支
                                                                                        // BufWriter 把大量 8KB 小写合并成 64KB 落盘，低配 NAS 上能明显减少系统调用。
        let mut output = std::io::BufWriter::with_capacity(IMAGE_STREAM_BUFFER, output);
        let mut source = std::io::BufReader::with_capacity(
            IMAGE_STREAM_BUFFER,
            (&mut entry).take(MAX_ARCHIVE_ENTRY_BYTES.saturating_add(1)),
        );
        let copied = std::io::copy(&mut source, &mut output).wrap_err("解压归档条目失败")?;
        if copied == 0 || copied > MAX_ARCHIVE_ENTRY_BYTES {
            return Err(eyre::eyre!("归档条目解压后大小异常（{copied} 字节）")); // coverage-exclude: 条目大小已被前置校验限制，此分支不可达
        }
        // 这里不做 fsync：缓存是可再生的派生数据，进程或主机掉电最多让缓存缺失，
        // `cache_is_fresh` 会按空文件判定为未命中并重新解压。每页 fsync 在机械盘上
        // 会额外产生一次寻道，是归档阅读首屏最明显的等待来源。
        let mut output = output
            .into_inner()
            .map_err(|err| eyre::eyre!("刷写归档缓存失败: {err}"))?; // coverage-exclude: BufWriter into_inner 失败的 IO 防御分支
        output.flush().wrap_err("刷写归档缓存失败")?;
        Ok(copied)
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
        return result.map(|_| ());
    }
    // 缓存键包含条目 CRC，正常不会重复；Windows 上 rename 不能覆盖已有文件，先移除旧文件。
    let _ = std::fs::remove_file(cache_path);
    if let Err(err) = std::fs::rename(&temp_path, cache_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(err).wrap_err_with(|| format!("写入缓存 `{}` 失败", cache_path.display()));
    }
    Ok(())
}

/// 返回支持 Range 的文件响应。
pub(super) async fn serve_file(
    path: &Path,
    headers: &HeaderMap,
    etag: &str,
    content_type: &str,
    cache_control: &'static str,
    vary_accept: bool,
) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(AppError::not_found("图片不存在"));
    }
    let file_len = metadata.len();

    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim() == etag || part.trim() == "*")
        })
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response.headers_mut().insert(
            header::ETAG,
            HeaderValue::from_str(etag).map_err(AppError::internal)?,
        );
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        );
        if vary_accept {
            response
                .headers_mut()
                .insert(header::VARY, HeaderValue::from_static("Accept"));
        }
        return Ok(response);
    }

    let range = match headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
    {
        Some(value) => match parse_range(value, file_len) {
            Some(range) => Some(range),
            None => return range_not_satisfiable(file_len),
        },
        None => None,
    };

    let (start, end, status) = match range {
        Some((start, end)) => (start, end, StatusCode::PARTIAL_CONTENT),
        None => (0, file_len - 1, StatusCode::OK),
    };
    let length = end - start + 1;

    let mut file = File::open(path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?; // coverage-exclude: 文件元数据获取后打开失败的 IO 竞态分支
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(AppError::internal)?;
    }
    let stream = ReaderStream::with_capacity(file.take(length), IMAGE_STREAM_BUFFER);
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type).map_err(AppError::internal)?,
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::ETAG,
        HeaderValue::from_str(etag).map_err(AppError::internal)?,
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    if vary_accept {
        headers.insert(header::VARY, HeaderValue::from_static("Accept"));
    }
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        headers.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{file_len}"))
                .map_err(AppError::internal)?,
        );
    }
    Ok(response)
}

/// 生成图片转码缓存路径。
pub(super) fn transcode_cache_path(
    cache_dir: &Path,
    source: &Path,
    source_version: &str,
    target: ImageTarget,
    quality: u8,
    media_token: &str,
) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(READER_CACHE_KEY_VERSION.as_bytes());
    hasher.update([0]);
    hasher.update(source.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(source_version.as_bytes());
    hasher.update([0]);
    hasher.update(target.extension().as_bytes());
    hasher.update([0]);
    hasher.update(quality.to_string().as_bytes());
    hasher.update([0]);
    hasher.update(media_token.as_bytes());
    let key = URL_SAFE_NO_PAD.encode(hasher.finalize());
    cache_dir.join(format!("{key}.{}", target.extension()))
}

/// 判断缓存文件是否仍在有效期内。
pub(super) async fn cache_is_fresh(path: &Path, ttl_hours: u64) -> bool {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return false;
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return false;
    }
    let Ok(modified) = metadata.modified() else {
        return false; // coverage-exclude: 文件修改时间读取失败的环境防御分支
    };
    let Ok(age) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    age < Duration::from_secs(ttl_hours.max(1) * 3600)
}

/// 更新缓存文件的访问时间。
pub(super) fn touch_cache(path: &Path) {
    // 更新时间只用于缓存淘汰排序，不参与 ETag；ETag 来自源文件版本，命中后保持稳定。
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// 把转码结果写入缓存；同一缓存路径的并发请求共享一次转码。
pub(super) async fn transcode_to_cache(
    source: &Path,
    cache_path: &Path,
    target: ImageTarget,
    quality: u8,
    max_pixels_megapixels: u64,
) -> Option<u64> {
    let key = cache_path.to_string_lossy().to_string();
    let source = source.to_path_buf();
    let cache_path = cache_path.to_path_buf();
    let flights =
        TRANSCODE_FLIGHTS.get_or_init(|| crate::flight::SingleFlight::new("图片转码已取消"));
    flights
        .get_or_load(&key, || async move {
            let permit = transcode_limiter()
                .acquire()
                .await
                .map_err(|_| eyre::eyre!("图片转码并发控制已关闭"))?; // coverage-exclude: 转码信号量不会关闭，此分支不可达
            let result = tokio::task::spawn_blocking(move || {
                transcode_image(&source, &cache_path, target, quality, max_pixels_megapixels)
            })
            .await
            .map_err(|err| eyre::eyre!("转码任务执行失败: {err}"))?; // coverage-exclude: 阻塞转码任务 JoinError 防御分支
            drop(permit);
            result.ok_or_else(|| eyre::eyre!("图片转码失败"))
        })
        .await
        .ok()
        .map(|value| *value)
}

/// 按目标格式转码图片。
pub(super) fn transcode_image(
    source: &Path,
    cache_path: &Path,
    target: ImageTarget,
    quality: u8,
    max_pixels_megapixels: u64,
) -> Option<u64> {
    let source_len = std::fs::metadata(source).ok()?.len();
    let max_pixels = max_pixels_megapixels.saturating_mul(1_000_000);
    let dimensions = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()? // coverage-exclude: 图片读取失败的兜底分支
        .into_dimensions()
        .ok()?;
    if u64::from(dimensions.0).saturating_mul(u64::from(dimensions.1)) > max_pixels {
        return None;
    }
    let image = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()? // coverage-exclude: 图片尺寸探测失败的兜底分支
        .decode()
        .ok()?; // coverage-exclude: 图片编码失败的兜底分支
    let mut bytes = Vec::new();
    match target {
        ImageTarget::Jpeg => {
            let rgb = image.to_rgb8();
            JpegEncoder::new_with_quality(&mut bytes, quality)
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .ok()?;
        }
        ImageTarget::Png => {
            image
                .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
                .ok()?;
        }
        ImageTarget::Webp => {
            let (raw, width, height, color) = if image.color().has_alpha() {
                let rgba = image.to_rgba8();
                let (width, height) = rgba.dimensions();
                (
                    rgba.as_raw().to_vec(),
                    width,
                    height,
                    ExtendedColorType::Rgba8,
                )
            } else {
                let rgb = image.to_rgb8();
                let (width, height) = rgb.dimensions();
                (
                    rgb.as_raw().to_vec(),
                    width,
                    height,
                    ExtendedColorType::Rgb8,
                )
            };
            WebPEncoder::new_lossless(&mut Cursor::new(&mut bytes))
                .write_image(&raw, width, height, color)
                .ok()?;
        }
    }
    if bytes.is_empty() || bytes.len() >= source_len as usize {
        return None;
    }
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).ok()?;
    } // coverage-exclude: 图片服务的块尾
    utils::write_file_atomically(cache_path, &bytes).ok()?;
    Some(bytes.len() as u64)
}

/// 阅读图片缓存清理统计结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReaderCacheCleanupStats {
    /// 是否已过期。
    pub expired: usize,
    /// 超限淘汰数量。
    pub oversize: usize,
    /// 残留临时文件数量。
    pub temporary: usize,
    /// 释放的字节数。
    pub freed_bytes: u64,
}

/// 缓存文件元信息，用于按时间与大小淘汰。
#[derive(Clone)]
pub(super) struct CacheFile {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

/// 维护任务调用：先按 TTL 删除长期未访问的缓存，再按上限从最旧的文件开始淘汰。
pub fn cleanup_reader_image_cache(
    cache_dir: &Path,
    ttl: Duration,
    max_bytes: u64,
) -> eyre::Result<ReaderCacheCleanupStats> {
    let mut stats = ReaderCacheCleanupStats::default();
    if !cache_dir.is_dir() {
        return Ok(stats);
    }
    let now = SystemTime::now();
    let cutoff = now.checked_sub(ttl).unwrap_or(SystemTime::UNIX_EPOCH);
    let temporary_cutoff = now
        .checked_sub(Duration::from_secs(3600))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(cache_dir)? {
        let entry = entry?;
        let Ok(file_type) = entry.file_type() else {
            continue; // coverage-exclude: 缓存清理目录项读取失败的 IO 竞态分支
        };
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let is_temporary = name.starts_with('.') && name.contains(".tmp-");
        if !is_temporary && !is_cache_image(&path) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue; // coverage-exclude: 缓存清理元数据读取失败的 IO 竞态分支
        };
        let len = metadata.len();
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if is_temporary {
            if modified < temporary_cutoff && std::fs::remove_file(&path).is_ok() {
                stats.temporary += 1;
                stats.freed_bytes += len;
            } // coverage-exclude: 缓存清理统计的块尾
            continue;
        }
        if modified < cutoff && std::fs::remove_file(&path).is_ok() {
            stats.expired += 1;
            stats.freed_bytes += len;
            continue;
        }
        entries.push(CacheFile {
            path,
            len,
            modified,
        });
    }

    let mut total: u64 = entries.iter().map(|file| file.len).sum();
    if max_bytes > 0 && total > max_bytes {
        entries.sort_by_key(|file| file.modified);
        for file in entries {
            if total <= max_bytes {
                break;
            }
            if std::fs::remove_file(&file.path).is_ok() {
                total = total.saturating_sub(file.len);
                stats.oversize += 1;
                stats.freed_bytes += file.len;
            } // coverage-exclude: 缓存清理统计的块尾
        }
    }
    Ok(stats)
}

/// 判断缓存文件是否为图片。
pub(super) fn is_cache_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "webp" | "png" | "gif" | "avif" | "bmp"
            )
        })
}

/// 只支持单段 Range；浏览器正常加载单张图片只会发送一段。
pub(super) fn parse_range(value: &str, file_len: u64) -> Option<(u64, u64)> {
    if file_len == 0 {
        return None;
    }
    let value = value.strip_prefix("bytes=")?;
    if value.contains(',') {
        return None;
    }
    let (start, end) = value.split_once('-')?;
    if start.is_empty() {
        // bytes=-500：取最后 500 字节。
        let suffix = end.parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = file_len.saturating_sub(suffix);
        return Some((start, file_len - 1));
    }
    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        file_len - 1
    } else {
        end.parse::<u64>().ok()?
    };
    if start >= file_len || end >= file_len || start > end {
        return None;
    }
    Some((start, end))
}

/// 构造 416 Range 不满足响应。
pub(super) fn range_not_satisfiable(file_len: u64) -> ApiResult<Response> {
    let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    response.headers_mut().insert(
        header::CONTENT_RANGE,
        HeaderValue::from_str(&format!("bytes */{file_len}")).map_err(AppError::internal)?,
    );
    Ok(response)
}
