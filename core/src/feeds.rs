//! The official launcher's public feeds: world status, banners and news.

use std::time::Duration;

use reqwest::blocking::Client;
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use url::Url;

use crate::region::Region;

const TAIWAN_WORLDS_URL: &str = "https://user-cdn.ffxiv.com.tw/news/260409/world.json";
const TAIWAN_NEWS_URL: &str = "https://user-cdn.ffxiv.com.tw/news/251115/launcher_left.html";

#[derive(Debug, Error)]
pub enum FeedError {
    #[error("unsupported region")]
    UnsupportedRegion,
    #[error("network error: {0}")]
    Network(String),
    #[error("unrecognized feed: {0}")]
    Parse(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct World {
    pub name: String,
    /// 0 maintenance, 1 normal, 2 special, 3 preferred, 4 congested; other values are kept as is.
    pub status: i64,
    pub can_create: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NewsCategory {
    Event,
    Update,
    Maint,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Banner {
    pub image: String,
    pub link: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewsItem {
    pub title: String,
    pub date: String,
    pub category: NewsCategory,
    pub link: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct News {
    pub banners: Vec<Banner>,
    pub items: Vec<NewsItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegionLinks {
    pub member: &'static str,
    pub store: &'static str,
    pub upgrade: &'static str,
    pub news: &'static str,
}

pub fn region_links(region: Region) -> Option<RegionLinks> {
    match region {
        Region::Taiwan => Some(RegionLinks {
            member: "https://www.ffxiv.com.tw/web/member/account.aspx",
            store: "https://www.ffxiv.com.tw/web/store/index.aspx",
            upgrade: "https://www.ffxiv.com.tw/web/store/main.aspx?suid=launcher",
            news: "https://www.ffxiv.com.tw/web/news/",
        }),
        _ => None,
    }
}

pub fn fetch_worlds(region: Region) -> Result<Vec<World>, FeedError> {
    match region {
        Region::Taiwan => parse_worlds(&get_text(TAIWAN_WORLDS_URL)?),
        _ => Err(FeedError::UnsupportedRegion),
    }
}

pub fn fetch_news(region: Region) -> Result<News, FeedError> {
    match region {
        Region::Taiwan => parse_news(&get_text(TAIWAN_NEWS_URL)?, TAIWAN_NEWS_URL),
        _ => Err(FeedError::UnsupportedRegion),
    }
}

fn get_text(url: &str) -> Result<String, FeedError> {
    let network = |e: reqwest::Error| FeedError::Network(e.to_string());
    Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(network)?
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(network)
}

/// `[{name, status, chara}]`; entries without a name are skipped, and status 4 never allows
/// creating a character.
pub fn parse_worlds(text: &str) -> Result<Vec<World>, FeedError> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| FeedError::Parse("world list is not JSON"))?;
    let entries = value
        .as_array()
        .ok_or(FeedError::Parse("world list is not an array"))?;
    let worlds: Vec<World> = entries
        .iter()
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?.trim();
            let status = number(entry.get("status")?)?;
            let chara = entry.get("chara").and_then(number) == Some(1);
            Some(World {
                name: name.to_string(),
                status,
                can_create: chara && status != 4,
            })
        })
        .filter(|w| !w.name.is_empty())
        .collect();
    if worlds.is_empty() && !entries.is_empty() {
        return Err(FeedError::Parse("no world entries recognized"));
    }
    Ok(worlds)
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// Scans the launcher's left pane. The page has one "latest" list plus one list per category;
/// items are merged by link, so a pinned flag on any list counts.
pub fn parse_news(html: &str, base: &str) -> Result<News, FeedError> {
    let base = Url::parse(base).map_err(|_| FeedError::Parse("bad base URL"))?;
    let lower = html.to_ascii_lowercase();
    let resolve = |raw: &str| {
        base.join(raw.trim())
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(String::from)
    };

    let banners: Vec<Banner> = sections(&lower, "class=\"swiper-slide\"")
        .into_iter()
        .filter_map(|(start, end)| {
            let (slide, slide_lower) = (&html[start..end], &lower[start..end]);
            let link = attr(open_tag(slide, slide_lower, "<a")?, "href")?;
            let image = attr(open_tag(slide, slide_lower, "<img")?, "src")?;
            Some(Banner {
                image: resolve(&image)?,
                link: resolve(&link)?,
            })
        })
        .collect();

    let mut items: Vec<NewsItem> = Vec::new();
    for (start, end) in sections(&lower, "class=\"list news_list") {
        let (list, list_lower) = (&html[start..end], &lower[start..end]);
        for (s, e) in sections(list_lower, "class=\"item\"") {
            let (item, item_lower) = (&list[s..e], &list_lower[s..e]);
            let Some(parsed) = parse_item(item, item_lower, &resolve) else {
                continue;
            };
            match items.iter_mut().find(|i| i.link == parsed.link) {
                Some(seen) => seen.pinned |= parsed.pinned,
                None => items.push(parsed),
            }
        }
    }

    if banners.is_empty() && items.is_empty() {
        return Err(FeedError::Parse("no banners or news items found"));
    }
    Ok(News { banners, items })
}

fn parse_item(
    item: &str,
    lower: &str,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> Option<NewsItem> {
    let date = text_after(item, lower, "class=\"publish_date\"")?;
    let kind = lower.find("class=\"type ").map(|i| {
        let rest = &lower[i + "class=\"type ".len()..];
        rest.split(['"', ' ']).next().unwrap_or_default()
    });
    let title_at = lower.find("class=\"title")?;
    let (title_html, title_lower) = (&item[title_at..], &lower[title_at..]);
    let anchor = open_tag(title_html, title_lower, "<a")?;
    let link = resolve(&attr(anchor, "href")?)?;
    let anchor_at = title_lower.find("<a")?;
    let body_start = anchor_at + title_lower[anchor_at..].find('>')? + 1;
    let body_end = body_start + title_lower[body_start..].find("</a")?;
    let title = clean_text(&title_html[body_start..body_end]);
    if title.is_empty() {
        return None;
    }
    Some(NewsItem {
        title,
        date,
        category: match kind {
            Some("event") => NewsCategory::Event,
            Some("update") => NewsCategory::Update,
            Some("maintain" | "maint") => NewsCategory::Maint,
            _ => NewsCategory::Other,
        },
        link,
        pinned: lower.contains("badge top"),
    })
}

/// Byte ranges that start at each `marker` and end at the next one (or the end of the text).
fn sections(lower: &str, marker: &str) -> Vec<(usize, usize)> {
    let starts: Vec<usize> = lower.match_indices(marker).map(|(i, _)| i).collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &s)| (s, starts.get(n + 1).copied().unwrap_or(lower.len())))
        .collect()
}

/// The text of the first opening tag named `name` (like `<a`), without the closing `>`.
fn open_tag<'a>(text: &'a str, lower: &str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        let after = lower.as_bytes().get(at + name.len()).copied();
        if matches!(after, Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')) {
            let end = lower[at..].find('>')? + at;
            return Some(&text[at..end]);
        }
        from = at + name.len();
    }
    None
}

/// An attribute value; tolerates spaces around `=` and quoted or bare values.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before = lower[..at].chars().next_back();
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let value = match rest.chars().next()? {
            q @ ('"' | '\'') => rest[1..].split(q).next()?,
            _ => rest.split(char::is_whitespace).next()?,
        };
        return Some(decode_entities(value));
    }
    None
}

/// The trimmed text between the `>` that ends the tag at `marker` and the next `<`.
fn text_after(text: &str, lower: &str, marker: &str) -> Option<String> {
    let at = lower.find(marker)?;
    let start = at + lower[at..].find('>')? + 1;
    let end = start + text[start..].find('<')?;
    let value = clean_text(&text[start..end]);
    (!value.is_empty()).then_some(value)
}

fn clean_text(raw: &str) -> String {
    let mut plain = String::new();
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => plain.push(c),
            _ => {}
        }
    }
    decode_entities(&plain)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&n| n <= 10).and_then(|n| {
            let ch = match &rest[1..n] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                e => {
                    let digits = e.strip_prefix('#')?;
                    let code = match digits.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => digits.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((ch, n + 1))
        });
        match decoded {
            Some((ch, used)) => {
                out.push(ch);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/launcher_left.html");

    fn news() -> News {
        parse_news(FIXTURE, TAIWAN_NEWS_URL).unwrap()
    }

    #[test]
    fn maps_world_status_and_forces_congested_worlds_closed() {
        let text = r#"[
            {"name":"伊弗利特","status":1,"chara":1},
            {"name":"迦樓羅","status":4,"chara":1},
            {"name":"泰坦","status":0,"chara":0},
            {"name":"奇美拉","status":9,"chara":1},
            {"name":"利維坦","status":"2"},
            {"status":1,"chara":1}
        ]"#;
        let worlds = parse_worlds(text).unwrap();
        let view: Vec<_> = worlds
            .iter()
            .map(|w| (w.name.as_str(), w.status, w.can_create))
            .collect();
        assert_eq!(
            view,
            [
                ("伊弗利特", 1, true),
                ("迦樓羅", 4, false),
                ("泰坦", 0, false),
                ("奇美拉", 9, true),
                ("利維坦", 2, false),
            ]
        );
        assert_eq!(parse_worlds("\u{feff}[]").unwrap(), []);
    }

    #[test]
    fn rejects_malformed_world_lists() {
        assert!(parse_worlds("not json").is_err());
        assert!(parse_worlds(r#"{"name":"x"}"#).is_err());
        assert!(parse_worlds(r#"[1,2]"#).is_err());
    }

    #[test]
    fn extracts_banners_from_the_fixture() {
        let news = news();
        assert_eq!(news.banners.len(), 3);
        assert_eq!(
            news.banners[0],
            Banner {
                image: "https://file.ffxiv.com.tw//banner/FF14_BANNER_20261123092243649.jpg".into(),
                link: "https://www.ffxiv.com.tw/web/store/index.aspx#new".into(),
            }
        );
    }

    #[test]
    fn merges_news_lists_and_maps_categories() {
        let items = news().items;
        let by_title = |t: &str| items.iter().find(|i| i.title == t).unwrap();
        // Nine distinct stories; duplicates across lists collapse into one.
        assert_eq!(items.len(), 9);
        assert_eq!(items[0].title, "反詐騙宣導與公平遊戲提醒");
        assert!(items[0].pinned);
        assert_eq!(items[0].date, "2026-09-08");
        assert_eq!(items[0].category, NewsCategory::Other);
        assert!(!by_title("週年展排隊情況").pinned);
        assert_eq!(
            by_title("週年同慶 訂閱抽好禮").category,
            NewsCategory::Event
        );
        assert_eq!(by_title("7.3更新筆記").category, NewsCategory::Update);
        assert_eq!(by_title("12/8 官網維護作業").category, NewsCategory::Maint);
        assert_eq!(
            by_title("7.3更新筆記").link,
            "https://www.ffxiv.com.tw/web/special/patchnote_log/patch_7.3_notes.html"
        );
    }

    #[test]
    fn tolerates_attribute_style_and_skips_broken_entries() {
        let html = r#"<DIV CLASS="swiper-slide"><A HREF='/a?x=1&amp;y=2'><IMG SRC=/b.jpg></A></div>
            <div class="swiper-slide"><a href="javascript:void(0)"><img src="/c.jpg"></a></div>
            <div class="swiper-slide"><span>no link</span></div>
            <div class="list news_list show">
              <div class="item"><div class="publish_date"> 2026-01-02 </div><div class="type weird ">
              </div><div class="title"><a href="/n1">A &amp; <b>B</b></a></div></div>
              <div class="item"><div class="publish_date">2026-01-03</div>
              <div class="title"><a href="/n2"></a></div></div>
              <div class="item"><div class="publish_date">2026-01-04</div></div>
            </div>"#;
        let news = parse_news(html, "https://example.com/news/launcher.html").unwrap();
        assert_eq!(
            news.banners,
            [Banner {
                image: "https://example.com/b.jpg".into(),
                link: "https://example.com/a?x=1&y=2".into(),
            }]
        );
        assert_eq!(news.items.len(), 1);
        assert_eq!(news.items[0].title, "A & B");
        assert_eq!(news.items[0].date, "2026-01-02");
        assert_eq!(news.items[0].category, NewsCategory::Other);
        assert_eq!(news.items[0].link, "https://example.com/n1");
    }

    #[test]
    fn decodes_entities_in_urls_exactly_once() {
        let html = r#"<div class="swiper-slide"><a href="https://example.com/?q=&amp;lt;"><img src="/i.jpg?a=1&amp;amp;b=2"></a></div>"#;
        let banner = &parse_news(html, TAIWAN_NEWS_URL).unwrap().banners[0];
        assert_eq!(banner.link, "https://example.com/?q=&lt;");
        assert_eq!(
            banner.image,
            "https://user-cdn.ffxiv.com.tw/i.jpg?a=1&amp;b=2"
        );
    }

    #[test]
    fn unrecognized_pages_are_errors_not_empty_results() {
        assert!(parse_news("", TAIWAN_NEWS_URL).is_err());
        assert!(parse_news("<html><body>maintenance</body></html>", TAIWAN_NEWS_URL).is_err());
        assert!(parse_news("<div class=\"list news_list\"></div>", TAIWAN_NEWS_URL).is_err());
        assert!(parse_news("\u{0}\u{1}<<<&&&", TAIWAN_NEWS_URL).is_err());
    }

    #[test]
    fn only_taiwan_has_feeds_and_links() {
        assert!(
            region_links(Region::Taiwan)
                .unwrap()
                .news
                .ends_with("/web/news/")
        );
        for region in [Region::Global, Region::Korea, Region::China] {
            assert_eq!(region_links(region), None);
            assert!(matches!(
                fetch_worlds(region),
                Err(FeedError::UnsupportedRegion)
            ));
            assert!(matches!(
                fetch_news(region),
                Err(FeedError::UnsupportedRegion)
            ));
        }
    }
}
