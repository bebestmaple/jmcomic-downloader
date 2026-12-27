//! 章节图片清单与打散还原：下载落盘和在线阅读共用同一套上游规则。

use std::path::Path;

use eyre::{eyre, WrapErr};
use image::{ImageFormat, RgbImage};

use crate::{
    jm_client::{image_base, JmClient},
    utils,
};

/// 单个章节图片的描述：上游地址、原始文件名与打散分块数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterImageSpec {
    /// 上游图片地址。
    pub url: String,
    /// 上游返回的图片文件名。
    pub filename: String,
    /// 打散分块数；GIF 或未打散图片为 0。
    pub block_num: u32,
}

/// 同时请求章节图片清单和打散模板，返回按显示顺序排列的图片描述。
pub async fn fetch_chapter_image_specs(
    client: &JmClient,
    chapter_id: i64,
) -> eyre::Result<Vec<ChapterImageSpec>> {
    let (scramble_id, chapter) = tokio::try_join!(
        client.get_scramble_id(chapter_id),
        client.get_chapter(chapter_id)
    )?;
    Ok(build_chapter_image_specs(
        chapter_id,
        &chapter.images,
        scramble_id,
    ))
}

/// 按下载器既有规则过滤图片、拼接地址并计算分块数。
///
/// 只接受 `.gif` 与 `.webp`，其他文件（如说明文本）会被忽略；GIF 不参与打散。
pub fn build_chapter_image_specs(
    chapter_id: i64,
    images: &[String],
    scramble_id: i64,
) -> Vec<ChapterImageSpec> {
    let image_base = image_base();
    images
        .iter()
        .filter_map(|filename| {
            let file_path = Path::new(filename);
            let extension = file_path.extension()?.to_str()?;
            let url = format!("{image_base}/media/photos/{chapter_id}/{filename}");
            if extension.eq_ignore_ascii_case("gif") {
                return Some(ChapterImageSpec {
                    url,
                    filename: filename.clone(),
                    block_num: 0,
                });
            }
            if !extension.eq_ignore_ascii_case("webp") {
                return None;
            }
            let filename_without_ext = file_path.file_stem()?.to_str()?;
            let block_num = calculate_block_num(scramble_id, chapter_id, filename_without_ext);
            Some(ChapterImageSpec {
                url,
                filename: filename.clone(),
                block_num,
            })
        })
        .collect()
}

/// 按打散 ID、图片 ID 和文件名计算分块数量。
pub fn calculate_block_num(scramble_id: i64, id: i64, filename: &str) -> u32 {
    if id < scramble_id {
        0
    } else if id < 268_850 {
        10
    } else {
        let x = if id < 421_926 { 10 } else { 8 };
        let s = format!("{id}{filename}");
        let s = utils::md5_hex(&s);
        // md5十六进制字符串一定非空且只包含ASCII字符，直接取最后一个字节即可。
        let mut block_num = u32::from(*s.as_bytes().last().unwrap());
        block_num %= x;
        block_num = block_num * 2 + 2;
        block_num
    }
}

/// 解码图片并按分块数还原为 RGB 图像；调用方负责跳过 GIF 和未打散图片。
pub fn restore_image_rgb(
    data: &[u8],
    format: ImageFormat,
    block_num: u32,
) -> eyre::Result<RgbImage> {
    if format == ImageFormat::Gif {
        return Err(eyre!("GIF 不参与分块还原"));
    }
    let mut image = image::load_from_memory_with_format(data, format)
        .wrap_err("解码图片失败")?
        .into_rgb8();
    if block_num != 0 {
        stitch_img_in_place(&mut image, block_num);
    }
    Ok(image)
}

/// 原地按原来的“从最后一块到第一块”的顺序重排图片。
///
/// 原实现为每个块计算源/目标行区间并复制到一张新图；这里先整图上下翻转，
/// 再把每个块内部翻转，结果与原实现逐字节一致，但只需要一行交换缓冲。
fn stitch_img_in_place(src_img: &mut RgbImage, block_num: u32) {
    let (width, height) = src_img.dimensions();
    if block_num <= 1 || width == 0 || height == 0 {
        return;
    }

    let remainder_height = height % block_num;
    let block_height = height / block_num;
    let row_bytes = width as usize * 3;
    let data = src_img.as_mut();

    reverse_rows(data, 0, height, row_bytes);

    let mut y = 0;
    for i in 0..block_num {
        let rows = if i == 0 {
            block_height + remainder_height
        } else {
            block_height
        };
        reverse_rows(data, y, rows, row_bytes);
        y += rows;
    }
}

/// 原地反转从`start_row`开始的`rows`行，使用`swap_with_slice`逐行交换。
fn reverse_rows(data: &mut [u8], start_row: u32, rows: u32, row_bytes: usize) {
    if rows <= 1 {
        return;
    }

    let mut top = start_row as usize;
    let mut bottom = top + rows as usize - 1;

    while top < bottom {
        let top_start = top * row_bytes;
        let bottom_start = bottom * row_bytes;
        let (left, right) = data.split_at_mut(bottom_start);
        left[top_start..top_start + row_bytes].swap_with_slice(&mut right[..row_bytes]);
        top += 1;
        bottom -= 1;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{Rgb, RgbImage};

    use super::*;

    /// 构造还原后仍可解码的测试图片。
    fn sample_bytes() -> Vec<u8> {
        let mut image = RgbImage::new(2, 6);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            *pixel = Rgb([x as u8, y as u8, 7]);
        }
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .expect("编码测试图片");
        bytes
    }

    /// 清单只保留 gif/webp，并按规则计算分块数。
    #[test]
    fn build_specs_filters_and_calculates_blocks() {
        let images = vec![
            "0001.webp".to_string(),
            "0002.gif".to_string(),
            "说明.txt".to_string(),
            "0003.WEBP".to_string(),
            "坏文件".to_string(),
        ];
        let specs = build_chapter_image_specs(1, &images, 220_980);
        assert_eq!(specs.len(), 3);
        assert!(specs[0].url.ends_with("/media/photos/1/0001.webp"));
        assert_eq!(specs[0].filename, "0001.webp");
        assert_eq!(specs[0].block_num, 0);
        assert_eq!(specs[1].filename, "0002.gif");
        assert_eq!(specs[1].block_num, 0);
        assert_eq!(specs[2].filename, "0003.WEBP");
    }

    /// 分块数量：未混淆、固定 10 块、按 MD5 取模的 10/8 块分支。
    #[test]
    fn calculate_block_num_covers_scramble_ranges() {
        assert_eq!(calculate_block_num(1_000_000, 100, "0001.jpg"), 0);
        assert_eq!(calculate_block_num(0, 268_849, "0001.jpg"), 10);
        let value = calculate_block_num(0, 300_000, "0001.jpg");
        assert!((2..=20).contains(&value) && value.is_multiple_of(2));
        let value = calculate_block_num(0, 500_000, "0001.jpg");
        assert!((2..=16).contains(&value) && value.is_multiple_of(2));
    }

    /// 分块拼接按“整图翻转 + 块内翻转”还原，并忽略非法分块数。
    #[test]
    fn stitch_img_in_place_restores_block_order() {
        let mut img = RgbImage::new(1, 6);
        for y in 0..6 {
            img.put_pixel(0, y, Rgb([y as u8, 0, 0]));
        }
        stitch_img_in_place(&mut img, 3);
        let rows: Vec<u8> = (0..6).map(|y| img.get_pixel(0, y).0[0]).collect();
        assert_eq!(rows, vec![4, 5, 2, 3, 0, 1]);

        let mut untouched = RgbImage::new(1, 4);
        for y in 0..4 {
            untouched.put_pixel(0, y, Rgb([y as u8, 0, 0]));
        }
        stitch_img_in_place(&mut untouched, 1);
        let rows: Vec<u8> = (0..4).map(|y| untouched.get_pixel(0, y).0[0]).collect();
        assert_eq!(rows, vec![0, 1, 2, 3]);

        let mut data = vec![0u8; 6];
        reverse_rows(&mut data, 0, 1, 3);
        assert_eq!(data, vec![0u8; 6]);
    }

    /// 还原函数可以解码并重排真实图片，GIF 会明确拒绝。
    #[test]
    fn restore_image_handles_decodable_and_gif_inputs() {
        let bytes = sample_bytes();
        let restored = restore_image_rgb(&bytes, ImageFormat::Png, 2).expect("还原图片");
        assert_eq!(restored.dimensions(), (2, 6));
        let untouched = restore_image_rgb(&bytes, ImageFormat::Png, 0).expect("原样解码");
        assert_eq!(untouched.dimensions(), (2, 6));
        assert!(restore_image_rgb(b"bad", ImageFormat::Png, 0).is_err());
        assert!(restore_image_rgb(&bytes, ImageFormat::Gif, 0).is_err());
    }
}
