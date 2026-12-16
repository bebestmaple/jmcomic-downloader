use serde::{Deserialize, Serialize};
use specta::Type;
use yaserde::{YaDeserialize, YaSerialize};

use super::{ChapterInfo, Comic};

/// <https://wiki.kavitareader.com/guides/metadata/comics>/
/// Kavita 等漫画库识别的 ComicInfo.xml 元数据。
#[derive(
    Default,
    Debug,
    Clone,
    PartialEq,
    Serialize,
    Deserialize,
    Type,
    YaSerialize,
    YaDeserialize, // coverage-exclude: derive 宏展开行，无可执行分支
)]
/// ComicInfo.xml 的漫画元数据文件结构。
#[serde(rename_all = "camelCase")]
pub struct ComicInfo {
    #[yaserde(rename = "Manga")]
    /// 漫画数量。
    pub manga: String,
    /// 漫画名
    #[yaserde(rename = "Series")]
    pub series: String,
    /// 出版社
    #[yaserde(rename = "Publisher")]
    pub publisher: String,
    /// 作者
    #[yaserde(rename = "Writer")]
    pub writer: String,
    /// 漫画标签
    #[yaserde(rename = "Tags")]
    pub tags: String,
    // /// 漫画类型
    // #[yaserde(rename = "Genre")]
    // pub genre: String,
    #[yaserde(rename = "Summary")]
    /// 摘要。
    pub summary: String,
    /// 章节名
    #[yaserde(rename = "Title")]
    pub title: String,
    /// 普通章节序号
    #[yaserde(rename = "Number")]
    pub number: Option<String>,
    // /// 卷序号
    // #[yaserde(rename = "Volume")]
    // pub volume: Option<String>,
    // /// 如果值为Special，则该章节会被Kavita视为特刊
    // #[yaserde(rename = "Format")]
    // pub format: Option<String>,
    // /// 该章节的有多少页
    // #[yaserde(rename = "PageCount")]
    // pub page_count: i64,
    /// 章节总数
    /// - `0` => Ongoing  
    /// - `非零`且与`Number`或`Volume`一致 => Completed  
    /// - `其他非零值` => Ended
    #[yaserde(rename = "Count")]
    pub count: i64,
}
impl ComicInfo {
    /// 从漫画和章节信息构造 ComicInfo。
    #[allow(clippy::cast_possible_wrap)]
    pub fn from(comic: &Comic, chapter_info: &ChapterInfo) -> ComicInfo {
        let number = Some(chapter_info.order.to_string());

        let count = comic.chapter_infos.len() as i64;

        ComicInfo {
            manga: "Yes".to_string(),
            series: comic.name.clone(),
            publisher: "禁漫天堂".to_string(),
            writer: comic.author.join(", "),
            tags: comic.tags.join(", "),
            summary: comic.description.clone(),
            title: chapter_info.chapter_title.clone(),
            number,
            count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：sample comic。
    fn sample_comic() -> Comic {
        Comic {
            id: 7,
            name: "漫画名".to_string(),
            description: "简介".to_string(),
            author: vec!["甲".to_string(), "乙".to_string()],
            tags: vec!["标签1".to_string(), "标签2".to_string()],
            chapter_infos: vec![
                ChapterInfo {
                    chapter_id: 1,
                    chapter_title: "第1话".to_string(),
                    order: 1,
                    ..Default::default()
                },
                ChapterInfo {
                    chapter_id: 2,
                    chapter_title: "第2话".to_string(),
                    order: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    /// 测试用例：从漫画与章节生成 comicinfo。
    #[test]
    fn 从漫画与章节生成_comicinfo() {
        let comic = sample_comic();
        let info = ComicInfo::from(&comic, &comic.chapter_infos[1]);
        assert_eq!(info.manga, "Yes");
        assert_eq!(info.series, "漫画名");
        assert_eq!(info.publisher, "禁漫天堂");
        assert_eq!(info.writer, "甲, 乙");
        assert_eq!(info.tags, "标签1, 标签2");
        assert_eq!(info.summary, "简介");
        assert_eq!(info.title, "第2话");
        assert_eq!(info.number.as_deref(), Some("2"));
        assert_eq!(info.count, 2);
    }

    /// 测试用例：序列化为 kavita 使用的 xml。
    #[test]
    fn 序列化为_kavita_使用的_xml() {
        let comic = sample_comic();
        let info = ComicInfo::from(&comic, &comic.chapter_infos[0]);
        let xml = yaserde::ser::to_string(&info).unwrap();
        assert!(xml.contains("<ComicInfo"));
        assert!(xml.contains("<Series>漫画名</Series>"));
        assert!(xml.contains("<Number>1</Number>"));
        assert!(xml.contains("<Count>2</Count>"));
    }
}
