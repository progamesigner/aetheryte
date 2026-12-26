//! The official launcher's public feeds: world status, banners and news.

use std::borrow::Cow;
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

    let banners: Vec<Banner> = sections(html, &lower, "class=\"swiper-slide\"")
        .filter_map(|(slide, lower)| {
            let link = attr(slide, lower, "<a", "href")?;
            let image = attr(slide, lower, "<img", "src")?;
            Some(Banner {
                image: resolve(&image)?,
                link: resolve(&link)?,
            })
        })
        .collect();

    let mut items: Vec<NewsItem> = Vec::new();
    for (list, lower) in sections(html, &lower, "class=\"list news_list") {
        for (item, item_lower) in sections(list, lower, "class=\"item\"") {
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
    let date = text_after(item, lower, "class=\"publish_date\"", "<")?;
    let kind = lower
        .split_once("class=\"type ")
        .and_then(|(_, rest)| rest.split(['"', ' ']).next());
    let title_at = lower.find("class=\"title")?;
    let (html, lower_title) = (&item[title_at..], &lower[title_at..]);
    let link = resolve(&attr(html, lower_title, "<a", "href")?)?;
    let title = text_after(html, lower_title, "<a", "</a")?;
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

/// ASCII case folding keeps the byte offsets in both slices identical.
fn sections<'a>(
    html: &'a str,
    lower: &'a str,
    marker: &str,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    let mut starts = lower.match_indices(marker).map(|(i, _)| i).peekable();
    std::iter::from_fn(move || {
        let start = starts.next()?;
        let end = starts.peek().copied().unwrap_or(html.len());
        Some((&html[start..end], &lower[start..end]))
    })
}

/// Only the first matching opening tag counts, even if it lacks this attribute.
fn attr<'a>(html: &'a str, lower: &str, tag: &str, name: &str) -> Option<Cow<'a, str>> {
    let (start, _) = lower.match_indices(tag).find(|(i, _)| {
        matches!(
            lower.as_bytes().get(i + tag.len()),
            Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')
        )
    })?;
    let end = start + lower[start..].find('>')?;
    let text = &html[start..end];
    for (at, _) in lower[start..end].match_indices(name) {
        if !text[..at].ends_with(char::is_whitespace) {
            continue;
        }
        let Some(rest) = text[at + name.len()..].trim_start().strip_prefix('=') else {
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

fn text_after(text: &str, lower: &str, marker: &str, until: &str) -> Option<String> {
    let (_, rest) = lower.split_once(marker)?;
    let (_, body) = rest.split_once('>')?;
    let start = text.len() - body.len();
    let raw = &text[start..start + body.find(until)?];
    clean_text(raw)
}

fn clean_text(raw: &str) -> Option<String> {
    let mut plain;
    let content = if let Some((first, tags)) = raw.split_once('<') {
        plain = String::with_capacity(raw.len());
        plain.push_str(first);
        for tag in tags.split('<') {
            if let Some((_, tail)) = tag.split_once('>') {
                plain.push_str(tail);
            }
        }
        plain.as_str()
    } else {
        raw
    };
    let decoded = decode_entities(content);
    let mut words = decoded.split_whitespace();
    let first = words.next()?;
    let mut value = String::with_capacity(decoded.len());
    value.push_str(first);
    for word in words {
        value.push(' ');
        value.push_str(word);
    }
    Some(value)
}

fn decode_entities(text: &str) -> Cow<'_, str> {
    let Some((prefix, rest)) = text.split_once('&') else {
        return Cow::Borrowed(text);
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(prefix);
    // Split first so stray ampersands never rescan the same suffix for a semicolon.
    for part in rest.split('&') {
        if let Some((name, tail)) = part.split_once(';')
            && name.len() <= 9
            && let Some(ch) = entity(name)
        {
            out.push(ch);
            out.push_str(tail);
        } else {
            out.push('&');
            out.push_str(part);
        }
    }
    Cow::Owned(out)
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let digits = name.strip_prefix('#')?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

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
    fn merges_only_valid_duplicates_in_first_seen_order() {
        let html = r#"<div class="list news_list">
            <div class="item"><i class="publish_date">1</i><i class="type event ">
            <i class="title"><a href="b">B</a>
            <div class="item"><i class="publish_date">2</i><i class="title"><a href="a">A</a>
            <div class="list news_list">
            <div class="item"><i class="publish_date">3</i><i class="badge top">
            <i class="title"><a href="/b">changed</a>
            <div class="item"><i class="publish_date">4</i><i class="badge top">
            <i class="title"><a href="/a"> &nbsp; </a>"#;
        let items = parse_news(html, "https://example.com/").unwrap().items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "B");
        assert_eq!(items[0].date, "1");
        assert_eq!(items[0].category, NewsCategory::Event);
        assert!(items[0].pinned);
        assert_eq!(items[1].title, "A");
        assert!(!items[1].pinned);
    }

    #[test]
    fn keeps_malformed_entities_and_skips_attribute_lookalikes() {
        let html = r#"<div class="list news_list"><div class="item">
            <i class="publish_date"> 日　期 </i><i class="title">
            <article>prefix <A data-href="wrong" hrefx=bad HREF = '/中?x=1&amp;y=2'>
            &&amp; &#xD800; &lt;b&gt; &am<b>p;</b> &#00000065; &#000000065; &未完成</A>"#;
        let item = &parse_news(html, "https://example.com").unwrap().items[0];
        assert_eq!(item.link, "https://example.com/%E4%B8%AD?x=1&y=2");
        assert_eq!(item.date, "日 期");
        assert_eq!(
            item.title,
            "prefix && &#xD800; <b> & A &#000000065; &未完成"
        );
    }

    proptest! {
        #[test]
        fn decodes_each_numeric_reference_once(chars in proptest::collection::vec(any::<char>(), 0..64)) {
            let encoded: String = chars.iter()
                .map(|&c| format!("&&#{0};&#X{0:X};&amp;lt;", c as u32))
                .collect();
            let expected: String = chars.iter().map(|c| format!("&{c}{c}&lt;")).collect();
            prop_assert_eq!(decode_entities(&encoded), expected);
        }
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
