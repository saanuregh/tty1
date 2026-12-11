use maud::{Markup, html};

use super::dashboard::lang_display;
use super::utils::{fmt_num, fmt_short, format_time_ago_at};
use crate::list_age::ListAge;
use crate::providers::github::{GhTrending, TrendingRepo};
use crate::providers::hackernews::HnStory;
use crate::providers::reddit::{RedditFeed, RedditPost};

fn safe_http_url(url: &str) -> Option<&str> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    (!rest.is_empty()
        && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !url.chars().any(char::is_control))
    .then_some(url)
}

fn is_subreddit_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    matches!(bytes.len(), 4 | 7)
        && bytes.first() == Some(&b'#')
        && bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit())
}

// ── Item renderers ──────────────────────────────────────────────────

fn render_hn_story(story: &HnStory, now: u64) -> Markup {
    let hn_url = safe_http_url(&story.hn_url).unwrap_or("#");
    let link_url = story
        .url
        .as_deref()
        .and_then(safe_http_url)
        .or_else(|| safe_http_url(&story.hn_url))
        .unwrap_or("#");

    html! {
        span.story-title {
            a href=(link_url) target="_blank" rel="noopener" { (story.title) }
        }
        div.story-meta {
            span.points { (story.score) " pts" }
            a.comments href=(hn_url) target="_blank" rel="noopener" {
                (story.comment_count) " comments"
            }
            time.time-ago data-ts=(story.created_at) { (format_time_ago_at(story.created_at, now)) }
            @if let Some(domain) = &story.domain {
                span.story-domain { (domain) }
            }
            span.author { (story.author) }
        }
    }
}

/// A count shown in full on wide screens and short on phones.
fn count(prefix: &str, n: u64, suffix: &str) -> Markup {
    html! {
        span.n-long { (prefix) (fmt_num(n)) (suffix) }
        span.n-short { (prefix) (fmt_short(n)) (suffix) }
    }
}

fn render_gh_repo(repo: &TrendingRepo) -> Markup {
    let repo_url = safe_http_url(&repo.url).unwrap_or("#");
    html! {
        span.repo-title {
            a href=(repo_url) target="_blank" rel="noopener" {
                span.repo-author { (&repo.author) "/" }
                (&repo.name)
            }
        }
        @if !repo.description.is_empty() {
            details.repo-desc {
                summary { (&repo.description) }
            }
        }
        div.repo-meta {
            @if !repo.period_stars.is_empty() {
                span.period-stars { (&repo.period_stars) }
            }
            @if let Some(lang) = &repo.language {
                span.lang {
                    @if let Some(color) = repo
                        .language_color
                        .as_deref()
                        .filter(|color| is_hex_color(color))
                    {
                        svg.lang-dot viewBox="0 0 8 8" aria-hidden="true" {
                            circle cx="4" cy="4" r="4" fill=(color) {}
                        }
                    }
                    span.repo-lang { (lang) }
                }
            }
            span.repo-stars { (count("\u{2605} ", repo.stars, "")) }
            span.repo-forks { (count("", repo.forks, " forks")) }
        }
    }
}

fn render_reddit_post(post: &RedditPost, now: u64) -> Markup {
    let created_ts = post.created_at as u64;
    let permalink = safe_http_url(&post.permalink).unwrap_or("#");
    let link_url = safe_http_url(&post.url)
        .or_else(|| safe_http_url(&post.permalink))
        .unwrap_or("#");
    html! {
        span.reddit-post-title {
            a href=(link_url) target="_blank" rel="noopener" { (post.title) }
        }
        div.reddit-post-meta {
            span.reddit-score { (post.score) " pts" }
            a.comments href=(permalink) target="_blank" rel="noopener" {
                (post.comment_count) " comments"
            }
            // A name from the feed becomes a URL path only when it is a
            // plain subreddit name.
            @if is_subreddit_name(&post.subreddit) {
                a.reddit-sub href=(format!("https://www.reddit.com/r/{}/", post.subreddit))
                    target="_blank" rel="noopener" { "r/" (post.subreddit) }
            } @else {
                span.reddit-sub { "r/" (post.subreddit) }
            }
            time.time-ago data-ts=(created_ts) { (format_time_ago_at(created_ts, now)) }
            @if !post.is_self {
                span.reddit-domain { (post.domain) }
            }
            span.author { (post.author) }
        }
    }
}

/// The post id from a permalink such as `…/r/rust/comments/1abc2d/title/`;
/// a permalink without `/comments/` is its own id.
fn reddit_post_id(permalink: &str) -> &str {
    permalink
        .split_once("/comments/")
        .and_then(|(_, rest)| rest.split('/').next())
        .filter(|id| !id.is_empty())
        .unwrap_or(permalink)
}

// ── Fragment renderers ──────────────────────────────────────────────
// Each returns a complete <ol> the client swaps in.

pub fn render_hn_fragment(
    name: &str,
    stories: Option<&[HnStory]>,
    version: u64,
    age: ListAge,
    now: u64,
) -> Markup {
    html! {
        ol.stories data-for-page=(name) data-loaded="true" data-version=(version)
            data-fetched=(age.fetched) data-stale-after=(age.stale_after) {
            li.empty-state { "no stories" }
            @for story in stories.unwrap_or_default() {
                li.story data-id=(story.id()) { (render_hn_story(story, now)) }
            }
        }
    }
}

fn render_gh_list<'a>(
    lang: &str,
    custom: bool,
    repos: impl IntoIterator<Item = &'a TrendingRepo>,
    version: u64,
    age: ListAge,
) -> Markup {
    html! {
        ol.repos data-for-lang=(lang) data-loaded="true" data-custom=[custom.then_some("true")]
            data-version=(version) data-fetched=(age.fetched) data-stale-after=(age.stale_after) {
            li.empty-state { "no repos" }
            @for repo in repos {
                li.repo data-id={ (repo.author) "/" (repo.name) } { (render_gh_repo(repo)) }
            }
        }
    }
}

pub fn render_gh_fragment(
    trending: &GhTrending,
    period: &str,
    lang: &str,
    version: u64,
    age: ListAge,
) -> Option<Markup> {
    let display = lang_display(lang)?;
    let lookup = (period.to_string(), display.to_string());
    let repos = trending.get(&lookup).map(Vec::as_slice).unwrap_or_default();
    Some(render_gh_list(lang, false, repos, version, age))
}

fn render_reddit_list<'a>(
    sub: &str,
    custom: bool,
    posts: impl IntoIterator<Item = &'a RedditPost>,
    version: u64,
    age: ListAge,
    now: u64,
) -> Markup {
    html! {
        ol.reddit-posts data-for-sub=(sub) data-loaded="true" data-custom=[custom.then_some("true")]
            data-version=(version) data-fetched=(age.fetched) data-stale-after=(age.stale_after) {
            li.empty-state { "no posts" }
            @for post in posts {
                li.reddit-post data-id=(reddit_post_id(&post.permalink)) { (render_reddit_post(post, now)) }
            }
        }
    }
}

pub fn render_reddit_fragment(
    feed: &RedditFeed,
    sub: &str,
    version: u64,
    age: ListAge,
    now: u64,
) -> Markup {
    let lookup = sub.to_lowercase();
    let posts = feed
        .get(lookup.as_str())
        .map(Vec::as_slice)
        .unwrap_or_default();
    render_reddit_list(sub, false, posts, version, age, now)
}

pub fn render_gh_custom_fragment(repos: &[&TrendingRepo], version: u64, age: ListAge) -> Markup {
    render_gh_list("mine", true, repos.iter().copied(), version, age)
}

pub fn render_reddit_custom_fragment(
    posts: &[&RedditPost],
    version: u64,
    age: ListAge,
    now: u64,
) -> Markup {
    render_reddit_list("all", true, posts.iter().copied(), version, age, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::hackernews::test_story;

    fn post(subreddit: &str, title: &str) -> RedditPost {
        RedditPost {
            title: title.into(),
            url: "https://example.com".into(),
            permalink: "https://reddit.com/r/example".into(),
            subreddit: subreddit.into(),
            score: 1,
            author: "author".into(),
            created_at: 0.0,
            comment_count: 0,
            domain: "example.com".into(),
            is_self: false,
            stickied: false,
        }
    }

    const AGE: ListAge = ListAge {
        fetched: 1_700_000_000,
        stale_after: 1_800,
    };

    const NOW: u64 = 1_700_003_600;

    #[test]
    fn fragment_carries_list_age() {
        let markup = render_hn_fragment("top", None, 1, AGE, NOW).into_string();
        assert!(markup.contains(r#"data-fetched="1700000000""#));
        assert!(markup.contains(r#"data-stale-after="1800""#));
    }

    #[test]
    fn language_colors_must_be_hex() {
        for valid in ["#fff", "#dea584", "#00ADD8"] {
            assert!(is_hex_color(valid), "{valid}");
        }
        for invalid in ["", "fff", "#xyz", "#12345", "red", "#1234567"] {
            assert!(!is_hex_color(invalid), "{invalid}");
        }
    }

    #[test]
    fn mixed_case_subreddit_renders_posts() {
        let feed = RedditFeed::from([(
            "claudeai".to_string(),
            vec![post("ClaudeAI", "hello from claude")],
        )]);

        let markup = render_reddit_fragment(&feed, "ClaudeAI", 1, AGE, NOW).into_string();

        assert!(markup.contains("hello from claude"));
        assert!(markup.contains(r#"data-for-sub="ClaudeAI""#));
    }

    #[test]
    fn unsafe_story_url_falls_back_to_hn() {
        let mut story = crate::providers::hackernews::test_story("unsafe");
        story.url = Some("javascript:alert(1)".into());

        let markup = render_hn_fragment("top", Some(&[story]), 1, AGE, NOW).into_string();

        assert!(markup.contains("https://news.ycombinator.com/item?id=1"));
        assert!(!markup.contains("javascript:"));
    }

    #[test]
    fn unsafe_reddit_url_falls_back_to_permalink() {
        let mut item = post("rust", "unsafe");
        item.url = "data:text/html,boom".into();

        let markup = render_reddit_fragment(
            &RedditFeed::from([("rust".to_string(), vec![item])]),
            "rust",
            1,
            AGE,
            NOW,
        )
        .into_string();

        assert!(markup.contains("https://reddit.com/r/example"));
        assert!(!markup.contains("data:text/html"));
    }

    fn repo() -> TrendingRepo {
        TrendingRepo {
            author: "rust-lang".into(),
            name: "rust".into(),
            url: "https://github.com/rust-lang/rust".into(),
            description: String::new(),
            language: None,
            language_color: None,
            stars: 1,
            forks: 1,
            period_stars: String::new(),
        }
    }

    fn reddit_with_permalink() -> RedditPost {
        RedditPost {
            permalink: "https://www.reddit.com/r/rust/comments/1abc2d/a_title/".into(),
            ..post("rust", "a title")
        }
    }

    #[test]
    fn row_ids_identify_items() {
        let hn = render_hn_fragment("top", Some(&[test_story("a")]), 1, AGE, NOW).into_string();
        assert!(hn.contains(r#"<li class="story" data-id="1">"#), "{hn}");

        let item = repo();
        let gh = render_gh_custom_fragment(&[&item], 1, AGE).into_string();
        assert!(
            gh.contains(r#"<li class="repo" data-id="rust-lang/rust">"#),
            "{gh}"
        );

        let rpost = reddit_with_permalink();
        let reddit = render_reddit_custom_fragment(&[&rpost], 1, AGE, NOW).into_string();
        assert!(
            reddit.contains(r#"<li class="reddit-post" data-id="1abc2d">"#),
            "{reddit}"
        );
    }

    #[test]
    fn comments_link_has_class() {
        let hn = render_hn_fragment("top", Some(&[test_story("a")]), 1, AGE, NOW).into_string();
        assert!(
            hn.contains(r#"<a class="comments" href="https://news.ycombinator.com/item?id=1""#),
            "{hn}"
        );
        let rpost = reddit_with_permalink();
        let reddit = render_reddit_custom_fragment(&[&rpost], 1, AGE, NOW).into_string();
        assert!(reddit.contains(r#"<a class="comments" href="https://www.reddit.com/r/rust/comments/1abc2d/a_title/""#), "{reddit}");
    }

    #[test]
    fn item_links_open_new_tab() {
        let hn = render_hn_fragment("top", Some(&[test_story("a")]), 1, AGE, NOW).into_string();
        let item = repo();
        let gh = render_gh_custom_fragment(&[&item], 1, AGE).into_string();
        let rpost = reddit_with_permalink();
        let reddit = render_reddit_custom_fragment(&[&rpost], 1, AGE, NOW).into_string();
        for markup in [hn, gh, reddit] {
            let links = markup.matches("<a ").count();
            let new_tab = markup.matches(r#"target="_blank" rel="noopener""#).count();
            assert!(links > 0);
            assert_eq!(links, new_tab, "{markup}");
        }
    }

    /// Asserts each marker appears, in this order, inside `markup`.
    fn assert_in_order(markup: &str, markers: &[&str]) {
        let mut from = 0;
        for marker in markers {
            let at = markup[from..]
                .find(marker)
                .unwrap_or_else(|| panic!("{marker} missing or out of order in {markup}"));
            from += at + marker.len();
        }
    }

    #[test]
    fn meta_order_hn() {
        let hn = render_hn_fragment("top", Some(&[test_story("a")]), 1, AGE, NOW).into_string();
        assert_in_order(
            &hn,
            &[
                r#"<div class="story-meta">"#,
                r#"<span class="points">10 pts</span>"#,
                r#"class="comments""#,
                r#"class="time-ago""#,
                r#"<span class="story-domain">example.com</span>"#,
                r#"<span class="author">alice</span>"#,
            ],
        );
        assert!(!hn.contains(r#"class="sep""#), "separators come from CSS");
    }

    #[test]
    fn meta_order_reddit() {
        let rpost = reddit_with_permalink();
        let reddit = render_reddit_custom_fragment(&[&rpost], 1, AGE, NOW).into_string();
        assert_in_order(
            &reddit,
            &[
                r#"<div class="reddit-post-meta">"#,
                r#"<span class="reddit-score">1 pts</span>"#,
                r#"class="comments""#,
                r#"<a class="reddit-sub" href="https://www.reddit.com/r/rust/" target="_blank" rel="noopener">r/rust</a>"#,
                r#"class="time-ago""#,
                r#"<span class="reddit-domain">example.com</span>"#,
                r#"<span class="author">author</span>"#,
            ],
        );
        assert!(
            !reddit.contains(r#"class="sep""#),
            "separators come from CSS"
        );
    }

    #[test]
    fn repo_meta_has_short_counts() {
        let repo = TrendingRepo {
            stars: 62_646,
            forks: 5_277,
            ..repo()
        };
        let gh = render_gh_custom_fragment(&[&repo], 1, AGE).into_string();
        assert!(
            gh.contains(
                r#"<span class="n-long">★ 62,646</span><span class="n-short">★ 62.6k</span>"#
            ),
            "{gh}"
        );
        assert!(
            gh.contains(
                r#"<span class="n-long">5,277 forks</span><span class="n-short">5.3k forks</span>"#
            ),
            "{gh}"
        );
    }

    #[test]
    fn reddit_post_id_from_permalink() {
        assert_eq!(
            reddit_post_id("https://www.reddit.com/r/rust/comments/1abc2d/a_title/"),
            "1abc2d"
        );
        assert_eq!(
            reddit_post_id("https://www.reddit.com/r/rust/comments/1abc2d"),
            "1abc2d"
        );
        assert_eq!(
            reddit_post_id("https://reddit.com/r/example"),
            "https://reddit.com/r/example"
        );
        assert_eq!(
            reddit_post_id("https://reddit.com/comments//x"),
            "https://reddit.com/comments//x"
        );
    }

    #[test]
    fn odd_subreddit_name_is_not_a_link() {
        let odd = RedditPost {
            subreddit: "../x".into(),
            ..post("rust", "odd")
        };
        let reddit = render_reddit_custom_fragment(&[&odd], 1, AGE, NOW).into_string();
        assert!(
            reddit.contains(r#"<span class="reddit-sub">r/../x</span>"#),
            "{reddit}"
        );
    }

    #[test]
    fn safe_http_url_requires_scheme_separator_and_guards_gh_repo() {
        assert_eq!(safe_http_url("https:relative"), None);
        assert_eq!(safe_http_url("https://"), None);
        assert_eq!(
            safe_http_url("HTTPS://example.com/a"),
            Some("HTTPS://example.com/a")
        );

        let unsafe_repo = TrendingRepo {
            url: "javascript:alert(1)".into(),
            ..repo()
        };
        let gh = render_gh_custom_fragment(&[&unsafe_repo], 1, AGE).into_string();
        assert!(gh.contains(r##"href="#""##), "{gh}");
        assert!(!gh.contains("javascript:"), "{gh}");
    }
}
