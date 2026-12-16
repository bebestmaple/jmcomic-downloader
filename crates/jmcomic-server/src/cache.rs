//! 上游只读浏览接口的短 TTL 内存缓存。
//!
//! 搜索、推荐、排行、漫画详情等接口每次都会访问 JM 站点。缓存成功响应一段时间，
//! 可以避免用户在页面间来回切换时重复打上游，缓解站点压力，也降低 NAS 的等待时间。
//! 缓存只保存在进程内存中，重启即清空；失败响应不会写入缓存。

use std::{
    collections::HashMap,
    sync::RwLock,
    time::{Duration, Instant},
};

use axum::body::Bytes;

/// 默认缓存时间：60 秒。足够覆盖一次浏览会话里的重复请求，又不会让数据明显过期。
pub const DEFAULT_UPSTREAM_CACHE_TTL_SEC: u64 = 60;

/// 单进程最多缓存的响应条目数，防止长时间运行时内存无限增长。
const MAX_CACHE_ENTRIES: usize = 512;

/// 一条缓存响应：到期时间与序列化后的 JSON 字节。
struct CacheEntry {
    expires_at: Instant,
    body: Bytes,
}

/// 上游只读响应的进程内 TTL 缓存。
pub struct ResponseCache {
    ttl: Duration,
    max_entries: usize,
    entries: RwLock<HashMap<String, CacheEntry>>,
}

impl ResponseCache {
    /// 使用指定 TTL 创建缓存；`Duration::ZERO` 表示禁用缓存。
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            max_entries: MAX_CACHE_ENTRIES,
            entries: RwLock::new(HashMap::new()),
        }
    }

    /// 从环境变量 `UPSTREAM_CACHE_TTL_SEC` 读取缓存秒数，未设置或非法时使用默认 60 秒。
    pub fn from_env() -> Self {
        let ttl_sec = std::env::var("UPSTREAM_CACHE_TTL_SEC")
            .ok()
            .and_then(|value| parse_ttl_sec(Some(&value)))
            .unwrap_or(DEFAULT_UPSTREAM_CACHE_TTL_SEC);
        Self::new(Duration::from_secs(ttl_sec))
    }

    /// 缓存是否已禁用（TTL 为 0）。
    pub fn is_disabled(&self) -> bool {
        self.ttl.is_zero()
    }

    /// 读取缓存；命中且未过期时返回响应字节，过期条目会被顺手移除。
    pub fn get(&self, key: &str) -> Option<Bytes> {
        if self.is_disabled() {
            return None;
        }
        let now = Instant::now();
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match entries.get(key) {
            Some(entry) if entry.expires_at > now => Some(entry.body.clone()),
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    /// 写入缓存；空间不足时先清理过期条目，再按任意顺序淘汰最旧写入的条目。
    pub fn insert(&self, key: String, body: Bytes) {
        if self.is_disabled() {
            return;
        }
        let now = Instant::now();
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if entries.len() >= self.max_entries && !entries.contains_key(&key) {
            entries.retain(|_, entry| entry.expires_at > now);
            if entries.len() >= self.max_entries {
                if let Some(first_key) = entries.keys().next().cloned() {
                    entries.remove(&first_key);
                }
            }
        }
        entries.insert(
            key,
            CacheEntry {
                expires_at: now + self.ttl,
                body,
            },
        );
    }

    /// 清空全部缓存；登录状态、收藏夹或网络配置变化后调用，避免返回旧账号的数据。
    pub fn clear(&self) {
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.clear();
    }

    /// 当前缓存是否为空。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 当前缓存条目数，用于测试与诊断。
    pub fn len(&self) -> usize {
        self.entries
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

/// 解析缓存秒数字符串；超过一天的配置会被截断，避免误设成长期陈旧缓存。
fn parse_ttl_sec(value: Option<&str>) -> Option<u64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    let seconds = raw.parse::<u64>().ok()?;
    Some(seconds.min(86_400))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// 测试用例：未过期条目命中，过期条目被清除。
    #[test]
    fn 缓存命中与过期() {
        let cache = ResponseCache::new(Duration::from_millis(30));
        assert!(!cache.is_disabled());
        cache.insert("k".to_string(), Bytes::from_static(b"v"));
        assert_eq!(cache.get("k").as_deref(), Some(&b"v"[..]));
        assert_eq!(cache.len(), 1);
        std::thread::sleep(Duration::from_millis(45));
        assert!(cache.get("k").is_none());
        assert_eq!(cache.len(), 0);
        assert!(cache.get("not-found").is_none());
    }

    /// 测试用例：TTL 为 0 时完全禁用缓存，读写都是空操作。
    #[test]
    fn 禁用缓存不保存条目() {
        let cache = ResponseCache::new(Duration::ZERO);
        assert!(cache.is_disabled());
        cache.insert("k".to_string(), Bytes::from_static(b"v"));
        assert!(cache.get("k").is_none());
        assert_eq!(cache.len(), 0);
    }

    /// 测试用例：达到容量上限时清理过期条目，仍然满员则淘汰一个旧条目。
    #[test]
    fn 容量上限会淘汰旧条目并支持清空() {
        let mut cache = ResponseCache::new(Duration::from_secs(30));
        cache.max_entries = 2;
        cache.insert("a".to_string(), Bytes::from_static(b"1"));
        cache.insert("a".to_string(), Bytes::from_static(b"2"));
        assert_eq!(cache.get("a").as_deref(), Some(&b"2"[..]));
        cache.insert("b".to_string(), Bytes::from_static(b"3"));
        cache.insert("c".to_string(), Bytes::from_static(b"4"));
        assert_eq!(cache.len(), 2);
        assert!(cache.get("c").is_some());
        cache.clear();
        assert_eq!(cache.len(), 0);
        assert!(cache.is_empty());

        // 过期条目优先被清理，无需淘汰未过期条目。
        let mut expiring = ResponseCache::new(Duration::from_millis(1));
        expiring.max_entries = 1;
        expiring.insert("old".to_string(), Bytes::from_static(b"x"));
        std::thread::sleep(Duration::from_millis(10));
        expiring.insert("new".to_string(), Bytes::from_static(b"y"));
        assert_eq!(expiring.len(), 1);
        assert!(expiring.get("new").is_some());
    }

    /// 测试用例：解析 TTL 覆盖缺省、空白、非法值、正常值与上限截断。
    #[test]
    fn 解析缓存秒数() {
        assert_eq!(parse_ttl_sec(None), None);
        assert_eq!(parse_ttl_sec(Some("  ")), None);
        assert_eq!(parse_ttl_sec(Some("abc")), None);
        assert_eq!(parse_ttl_sec(Some("-1")), None);
        assert_eq!(parse_ttl_sec(Some(" 0 ")), Some(0));
        assert_eq!(parse_ttl_sec(Some("120")), Some(120));
        assert_eq!(parse_ttl_sec(Some("999999")), Some(86_400));
    }

    /// 测试用例：环境变量未设置时使用默认 TTL，并发读写不会异常。
    #[test]
    fn 默认构造与并发访问() {
        let cache = Arc::new(ResponseCache::new(Duration::from_secs(
            DEFAULT_UPSTREAM_CACHE_TTL_SEC,
        )));
        let mut handles = Vec::new();
        for index in 0..4 {
            let cache = Arc::clone(&cache);
            handles.push(std::thread::spawn(move || {
                let key = format!("k{}", index % 2);
                cache.insert(key.clone(), Bytes::from_static(b"v"));
                let _ = cache.get(&key);
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        assert!(cache.len() <= 2);
    }
}
