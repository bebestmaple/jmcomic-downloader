//! 错误消息、路径图片判断和 AppHandle 扩展 trait。

use parking_lot::RwLock;

use crate::{
    app::AppHandle, config::Config, downloader::download_manager::DownloadManager,
    export::ComicExportLock, jm_client::JmClient,
};

/// 把 `eyre::Report` 转成适合展示的中文错误消息。
pub trait EyreReportToMessage {
    /// 提取错误链中最适合展示的消息。
    fn to_message(&self) -> String;
}

impl EyreReportToMessage for eyre::Report {
    /// 把 eyre 报告转换为多行错误文本。
    fn to_message(&self) -> String {
        format!("{self:?}")
    }
}

/// 判断路径是否指向图片，区分普通图片与可处理图片。
pub trait PathIsImg {
    /// 判断路径是否为图片(jpg/png/webp/gif)
    fn is_img(&self) -> bool;

    /// 判断路径是否为普通图片(jpg/png/webp)
    fn is_common_img(&self) -> bool;
}

impl PathIsImg for std::path::Path {
    /// 判断扩展名是否属于可识别的图片。
    fn is_img(&self) -> bool {
        self.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("jpg")
                    || ext.eq_ignore_ascii_case("png")
                    || ext.eq_ignore_ascii_case("webp")
                    || ext.eq_ignore_ascii_case("gif")
            })
    }

    /// 判断扩展名是否属于常见图片格式（排除 GIF 等）。
    fn is_common_img(&self) -> bool {
        self.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("jpg")
                    || ext.eq_ignore_ascii_case("png")
                    || ext.eq_ignore_ascii_case("webp")
            })
    }
}

/// 为 `AppHandle` 提供快捷访问配置、客户端、下载管理器和导出锁的方法。
pub trait AppHandleExt {
    /// 返回配置读写锁。
    fn get_config(&self) -> &RwLock<Config>;
    /// 返回 JM 客户端。
    fn get_jm_client(&self) -> &JmClient;
    /// 返回下载管理器。
    fn get_download_manager(&self) -> &DownloadManager;
    /// 返回导出互斥锁。
    fn get_export_lock(&self) -> &ComicExportLock;
}

impl AppHandleExt for AppHandle {
    /// 获取全局配置的读写锁。
    fn get_config(&self) -> &RwLock<Config> {
        self.config_ref()
    }
    /// 获取共享的 JM 客户端。
    fn get_jm_client(&self) -> &JmClient {
        self.jm_client_ref()
    }
    /// 获取共享的下载管理器。
    fn get_download_manager(&self) -> &DownloadManager {
        self.download_manager_ref()
    }
    /// 获取漫画导出互斥锁。
    fn get_export_lock(&self) -> &ComicExportLock {
        self.export_lock_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::AppHandleExt;
    use std::path::Path;

    /// 测试用例：识别普通图片扩展名且忽略大小写。
    #[test]
    fn 识别普通图片扩展名且忽略大小写() {
        for name in ["a.jpg", "b.JPG", "d.png", "e.webp", "f.gif"] {
            let _ = name;
            assert!(Path::new(name).is_img(), "{name} 应被识别为图片");
        }
        for name in ["a.txt", "b", "c.jpg.txt", "c.jpeg", ".hidden"] {
            assert!(!Path::new(name).is_img(), "{name} 不应被识别为图片");
        }
    }

    /// 测试用例：普通图片排除 gif。
    #[test]
    fn 普通图片排除_gif() {
        assert!(Path::new("a.jpg").is_common_img());
        assert!(Path::new("a.PNG").is_common_img());
        assert!(Path::new("a.webp").is_common_img());
        assert!(!Path::new("a.gif").is_common_img());
        assert!(!Path::new("a.bmp").is_common_img());
    }

    /// 测试用例：eyre report 转为多行文本。
    #[test]
    fn eyre_report_转为多行文本() {
        let report = eyre::eyre!("外层").wrap_err("内层");
        let message = report.to_message();
        assert!(message.contains("内层"));
        assert!(message.contains("外层"));
    }

    /// 测试用例：扩展 trait 返回同一份配置。
    #[test]
    fn 扩展_trait_返回同一份配置() {
        let app = crate::test_support::TestApp::new();
        assert!(std::ptr::eq(app.app.get_config(), app.app.config_ref()));
        assert!(std::ptr::eq(
            app.app.get_jm_client(),
            app.app.jm_client_ref()
        ));
        assert!(std::ptr::eq(
            app.app.get_download_manager(),
            app.app.download_manager_ref()
        ));
        assert!(std::ptr::eq(
            app.app.get_export_lock(),
            app.app.export_lock_ref()
        ));
    }
}
