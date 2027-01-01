use axum::extract::Query;
use http::Uri;

use super::*;

/// 测试辅助：parse search。
fn parse_search(uri: &str) -> Result<SearchParams, String> {
    let uri: Uri = uri.parse().map_err(|err| format!("URI 无效: {err}"))?;
    Query::<SearchParams>::try_from_uri(&uri)
        .map(|Query(params)| params)
        .map_err(|err| err.to_string())
}

/// 测试辅助：parse ranking。
fn parse_ranking(uri: &str) -> Result<RankingParams, String> {
    let uri: Uri = uri.parse().map_err(|err| format!("URI 无效: {err}"))?;
    Query::<RankingParams>::try_from_uri(&uri)
        .map(|Query(params)| params)
        .map_err(|err| err.to_string())
}

/// 测试辅助：search params default to first page and no filters。
#[test]
fn search_params_default_to_first_page_and_no_filters() {
    let params = parse_search("/api/v1/jm/search?keyword=abc").unwrap();

    assert_eq!(params.keyword, "abc");
    assert_eq!(params.page, 1);
    assert!(params.sort.is_none());
    assert!(params.scope.is_none());
    assert!(params.time.is_none());
}

/// 测试辅助：search params parse scope time sort and page。
#[test]
fn search_params_parse_scope_time_sort_and_page() {
    let params =
        parse_search("/api/v1/jm/search?keyword=abc&page=2&sort=View&scope=Author&time=Month")
            .unwrap();

    assert_eq!(params.page, 2);
    assert_eq!(params.sort, Some(SearchSort::View));
    assert_eq!(params.scope, Some(SearchScope::Author));
    assert_eq!(params.time, Some(SearchTime::Month));
}

/// 测试辅助：search params decode chinese keyword。
#[test]
fn search_params_decode_chinese_keyword() {
    let params = parse_search("/api/v1/jm/search?keyword=%E8%8A%B1").unwrap();

    assert_eq!(params.keyword, "花");
}

/// 测试辅助：search params reject unknown scope or time。
#[test]
fn search_params_reject_unknown_scope_or_time() {
    assert!(parse_search("/api/v1/jm/search?keyword=abc&scope=Unknown").is_err());
    assert!(parse_search("/api/v1/jm/search?keyword=abc&time=Year").is_err());
    assert!(parse_search("/api/v1/jm/search?keyword=abc&sort=Hot").is_err());
}

/// 测试辅助：ranking params parse period page and category。
#[test]
fn ranking_params_parse_period_page_and_category() {
    let params =
        parse_ranking("/api/v1/jm/rankings?period=Week&page=2&category=DoujinCosplay").unwrap();

    assert_eq!(params.period, RankingPeriod::Week);
    assert_eq!(params.page, 2);
    assert_eq!(params.category, Some(RankingCategory::DoujinCosplay));
}

/// 测试辅助：ranking params default to first page and all category。
#[test]
fn ranking_params_default_to_first_page_and_all_category() {
    let params = parse_ranking("/api/v1/jm/rankings?period=Day").unwrap();

    assert_eq!(params.page, 1);
    assert_eq!(params.category, None);
    assert_eq!(params.category.unwrap_or_default(), RankingCategory::All);
}

/// 测试辅助：ranking params require period and reject unknown category。
#[test]
fn ranking_params_require_period_and_reject_unknown_category() {
    assert!(parse_ranking("/api/v1/jm/rankings?page=1").is_err());
    assert!(parse_ranking("/api/v1/jm/rankings?period=Day&category=Unknown").is_err());
}
