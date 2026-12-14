use parking_lot::RwLock;

use crate::{
    app::AppHandle, config::Config, downloader::download_manager::DownloadManager,
    export::ComicExportLock, jm_client::JmClient,
};

pub trait EyreReportToMessage {
    fn to_message(&self) -> String;
}

impl EyreReportToMessage for eyre::Report {
    fn to_message(&self) -> String {
        format!("{self:?}")
    }
}

pub trait PathIsImg {
    /// 判断路径是否为图片(jpg/png/webp/gif)
    fn is_img(&self) -> bool;

    /// 判断路径是否为普通图片(jpg/png/webp)
    fn is_common_img(&self) -> bool;
}

impl PathIsImg for std::path::Path {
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

pub trait AppHandleExt {
    fn get_config(&self) -> &RwLock<Config>;
    fn get_jm_client(&self) -> &JmClient;
    fn get_download_manager(&self) -> &DownloadManager;
    fn get_export_lock(&self) -> &ComicExportLock;
}

impl AppHandleExt for AppHandle {
    fn get_config(&self) -> &RwLock<Config> {
        self.config_ref()
    }
    fn get_jm_client(&self) -> &JmClient {
        self.jm_client_ref()
    }
    fn get_download_manager(&self) -> &DownloadManager {
        self.download_manager_ref()
    }
    fn get_export_lock(&self) -> &ComicExportLock {
        self.export_lock_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::AppHandleExt;
    use std::path::Path;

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

    #[test]
    fn 普通图片排除_gif() {
        assert!(Path::new("a.jpg").is_common_img());
        assert!(Path::new("a.PNG").is_common_img());
        assert!(Path::new("a.webp").is_common_img());
        assert!(!Path::new("a.gif").is_common_img());
        assert!(!Path::new("a.bmp").is_common_img());
    }

    #[test]
    fn eyre_report_转为多行文本() {
        let report = eyre::eyre!("外层").wrap_err("内层");
        let message = report.to_message();
        assert!(message.contains("内层"));
        assert!(message.contains("外层"));
    }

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
