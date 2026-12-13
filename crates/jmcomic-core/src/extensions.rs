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
