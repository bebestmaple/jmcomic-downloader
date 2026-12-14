use serde::{Deserialize, Serialize};
use specta::Type;

/// 下载图片格式；影响扩展名和编码方式。
#[derive(Debug, Default, Copy, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum DownloadFormat {
    #[default]
    /// JPEG 格式。
    Jpeg,
    /// PNG 格式。
    Png,
    /// WebP 格式。
    Webp,
}

impl DownloadFormat {
    /// 返回该格式对应的文件扩展名。
    pub fn extension(self) -> &'static str {
        match self {
            DownloadFormat::Jpeg => "jpg",
            DownloadFormat::Png => "png",
            DownloadFormat::Webp => "webp",
        }
    }

    /// 转换为 `image` crate 的图片格式。
    pub fn to_image_format(self) -> image::ImageFormat {
        match self {
            DownloadFormat::Jpeg => image::ImageFormat::Jpeg,
            DownloadFormat::Png => image::ImageFormat::Png,
            DownloadFormat::Webp => image::ImageFormat::WebP,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用例：默认格式是 jpeg。
    #[test]
    fn 默认格式是_jpeg() {
        assert_eq!(DownloadFormat::default(), DownloadFormat::Jpeg);
    }

    /// 测试用例：每种格式的扩展名与图片格式对应。
    #[test]
    fn 每种格式的扩展名与图片格式对应() {
        assert_eq!(DownloadFormat::Jpeg.extension(), "jpg");
        assert_eq!(DownloadFormat::Png.extension(), "png");
        assert_eq!(DownloadFormat::Webp.extension(), "webp");

        assert_eq!(
            DownloadFormat::Jpeg.to_image_format(),
            image::ImageFormat::Jpeg
        );
        assert_eq!(
            DownloadFormat::Png.to_image_format(),
            image::ImageFormat::Png
        );
        assert_eq!(
            DownloadFormat::Webp.to_image_format(),
            image::ImageFormat::WebP
        );
    }

    /// 测试用例：序列化使用枚举名。
    #[test]
    fn 序列化使用枚举名() {
        let json = serde_json::to_string(&DownloadFormat::Webp).unwrap();
        assert_eq!(json, "\"Webp\"");
        let parsed: DownloadFormat = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, DownloadFormat::Webp);
    }
}
