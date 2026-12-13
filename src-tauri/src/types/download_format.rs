use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Default, Copy, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum DownloadFormat {
    #[default]
    Jpeg,
    Png,
    Webp,
}

impl DownloadFormat {
    pub fn extension(self) -> &'static str {
        match self {
            DownloadFormat::Jpeg => "jpg",
            DownloadFormat::Png => "png",
            DownloadFormat::Webp => "webp",
        }
    }

    pub fn to_image_format(self) -> image::ImageFormat {
        match self {
            DownloadFormat::Jpeg => image::ImageFormat::Jpeg,
            DownloadFormat::Png => image::ImageFormat::Png,
            DownloadFormat::Webp => image::ImageFormat::WebP,
        }
    }
}
