use maud::{Html, html};

use super::items::{render_gh_fragment, render_hn_fragment, render_reddit_fragment};
use super::shell::{extension_page_shell, page_shell};
use super::utils::{SEP, format_time_ago_at};
use crate::cache::unix_now;
use crate::cache::{DataSnapshot, Provider, gh_key, hn_key, reddit_key};
use crate::config;
use crate::list_age::{ListAge, list_age};

/// The first-paint selection. Values match the dashboard's select/radio
/// values (GH language lowercased).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub hn: String,
    pub period: String,
    pub lang: String,
    pub sub: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            hn: config::HN_PAGES[0].0.to_string(),
            period: config::GITHUB_PERIODS[0].to_string(),
            lang: config::FILTER_ALL.to_string(),
            sub: config::FILTER_ALL.to_string(),
        }
    }
}

impl View {
    /// Falls back per field when a query or cookie carries an unknown value.
    pub fn normalized(self) -> Self {
        let default = Self::default();
        Self {
            hn: if valid_hn(&self.hn) {
                self.hn
            } else {
                default.hn
            },
            period: if valid_period(&self.period) {
                self.period
            } else {
                default.period
            },
            lang: if valid_lang(&self.lang) {
                self.lang
            } else {
                default.lang
            },
            sub: if valid_sub(&self.sub) {
                self.sub
            } else {
                default.sub
            },
        }
    }
}

pub fn valid_hn(value: &str) -> bool {
    config::HN_PAGES.iter().any(|&(name, _)| name == value)
}

pub fn valid_period(value: &str) -> bool {
    config::GITHUB_PERIODS.contains(&value)
}

pub fn valid_lang(value: &str) -> bool {
    lang_display(value).is_some()
}

pub fn valid_sub(value: &str) -> bool {
    value == config::FILTER_ALL || config::REDDIT_SUBREDDITS.contains(&value)
}

/// GitHub keys use the display name (`Rust`), the DOM lowercase (`rust`).
/// `all` is the same in both.
pub fn lang_display(value: &str) -> Option<&'static str> {
    if value == config::FILTER_ALL {
        return Some(config::FILTER_ALL);
    }
    config::GITHUB_LANGUAGES
        .iter()
        .find(|&&(name, _)| name.eq_ignore_ascii_case(value))
        .map(|&(name, _)| name)
}

pub fn render_page(data: &DataSnapshot, view: &View) -> String {
    page_shell(
        super::DASHBOARD_CSS,
        html! {
            (dashboard_body(Some(data), view, "/settings", None))
            script { (Html::from_already_escaped_const(super::DASHBOARD_JS)) }
        },
    )
    .into_string()
}

/// Extension New Tab page: identical dashboard skeleton with placeholder lists,
/// a compact notice if server access is revoked, `settings.html` link, and
/// external `newtab.js`.
pub fn render_extension_dashboard() -> String {
    let view = View::default();
    extension_page_shell(
        "newtab.css",
        html! {
            div #setup-notice .setup-notice role="main" hidden aria-label="Server access required" {
                h1.visually-hidden { (config::PAGE_TITLE) }
                p {
                    span.setup-notice-text { "server access needed · " }
                    a href="settings.html" { "open settings" }
                }
            }
            (dashboard_body(None, &view, "settings.html", Some(config::EXTENSION_DEFAULT_SERVER)))
            script src="newtab.js" {}
        },
    )
    .into_string()
}

fn dashboard_body(
    data: Option<&DataSnapshot>,
    view: &View,
    settings_href: &str,
    default_server: Option<&str>,
) -> Html {
    // The stale note describes the list on screen; the client re-checks it on every
    // list switch, fragment swap, and time refresh.
    let now = data.map_or(0, |_| unix_now());
    let now_u64 = now.max(0) as u64;
    let note = |key: String| match data {
        Some(data) => stale_note(list_age(data, &key), now),
        None => html! { span.stale-text hidden {} },
    };

    html! {
        main #main-content .dashboard data-default-server=[default_server] {
            h1.visually-hidden { "tty1 tech news dashboard" }
            span.visually-hidden.keyboard-status role="status" aria-live="polite" aria-atomic="true" {}
            section.panel.hn-panel aria-label="Hacker News" {
                (panel_header(
                    include_str!("../static/icons/hn.svg"),
                    "hn-link",
                    "Hacker News",
                    "https://news.ycombinator.com/",
                    note(hn_key(&view.hn)),
                    html! {
                        .segments.hn-page role="group" aria-label="HN page" {
                            @for &(name, _) in config::HN_PAGES {
                                input id=(format!("hn-page-{name}"))
                                      type="radio" name="hn-page" value=(name)
                                      checked[name == view.hn];
                                label .active[name == view.hn]
                                      for=(format!("hn-page-{name}")) { (name) }
                            }
                        }
                    },
                ))
                (render_hn_pages(data, view, now_u64))
            }
            section.panel.gh-panel aria-label="GitHub Trending" {
                (panel_header(
                    include_str!("../static/icons/github.svg"),
                    "gh-link",
                    "GitHub",
                    "https://github.com/trending",
                    note(gh_key(&view.period, &view.lang)),
                    html! {
                        .segments.gh-period role="group" aria-label="Trending period" {
                            @for &period in config::GITHUB_PERIODS {
                                // The label's text shrinks to one letter in a
                                // narrow panel; the name stays the full word.
                                input id=(format!("gh-tab-{period}"))
                                      type="radio" name="gh-tab" aria-label=(period)
                                      checked[period == view.period];
                                label .active[period == view.period]
                                      for=(format!("gh-tab-{period}")) {
                                    span.p-long { (period) }
                                    span.p-short { (&period[..1]) }
                                }
                            }
                        }
                        select.lang-select aria-label="Programming language" {
                            option value=(config::FILTER_ALL) selected[view.lang == config::FILTER_ALL] { (config::FILTER_ALL) }
                            @for &(name, _) in config::GITHUB_LANGUAGES {
                                @let lower = name.to_lowercase();
                                option value=(lower) selected[name.eq_ignore_ascii_case(&view.lang)] { (name) }
                            }
                        }
                    },
                ))
                .gh-tabs {
                    @for &period in config::GITHUB_PERIODS {
                        .tab-content .active[period == view.period]
                            id=(format!("gh-{period}"))
                        {
                            (render_gh_trending(data, period, view))
                        }
                    }
                }
            }
            section.panel.reddit-panel aria-label="Reddit" {
                (panel_header(
                    include_str!("../static/icons/reddit.svg"),
                    "reddit-link",
                    "Reddit",
                    "https://www.reddit.com",
                    note(reddit_key(&view.sub)),
                    html! {
                        select.subreddit-select aria-label="Subreddit" {
                            option value=(config::FILTER_ALL) selected[view.sub == config::FILTER_ALL] { (config::FILTER_ALL) }
                            @for sub in config::REDDIT_SUBREDDITS {
                                option value=(sub) selected[*sub == view.sub] { "r/" (sub) }
                            }
                        }
                    },
                ))
                (render_reddit_feed(data, view, now_u64))
            }
        }
        nav.swipe-dots aria-label="Panel navigation" {
            button.swipe-dot.dot-hn.active type="button" aria-label="Hacker News" {}
            button.swipe-dot.dot-gh type="button" aria-label="GitHub" {}
            button.swipe-dot.dot-reddit type="button" aria-label="Reddit" {}
        }
        footer.last-updated {
            span.hints {
                @for (index, (key, action)) in KEY_HINTS.iter().enumerate() {
                    @if index > 0 { span.sep { (SEP) } }
                    kbd { (key) } " " (action)
                }
            }
            span.offline-text role="status" aria-live="polite" hidden title="offline \u{00b7} showing cached content" { "offline" }
            span.last-updated-label { "updated " }
            @for (index, provider) in Provider::ALL.into_iter().enumerate() {
                @if index > 0 { span.sep { (SEP) } }
                (provider_age(provider, data.map_or(0, |d| provider.fetched(d)), now_u64))
            }
            span.sep { (SEP) }
            a.settings-link href=(settings_href) { "settings" }
        }
    }
}

/// The status line's key hints; the settings page lists every key.
const KEY_HINTS: &[(&str, &str)] = &[
    ("h/l", "panel"),
    ("j/k", "item"),
    ("enter", "open"),
    ("c", "comments"),
    ("f", "filter"),
];

/// One provider's age in the footer: when it last updated any list. `data-ts`
/// doubles as the client's data version for that provider.
fn provider_age(provider: Provider, fetched: i64, now: u64) -> Html {
    let (label, title) = match provider {
        Provider::Hn => (
            "HN",
            format!(
                "Hacker News refreshes every {}",
                format_duration(config::HN_SCRAPE_INTERVAL_SECS)
            ),
        ),
        Provider::Gh => (
            "GH",
            format!(
                "GitHub daily lists refresh every {}, weekly and monthly every {}",
                format_duration(config::GITHUB_SCRAPE_INTERVAL_SECS),
                format_duration(config::GITHUB_SLOW_PERIODS_INTERVAL_SECS)
            ),
        ),
        Provider::Reddit => (
            "Reddit",
            format!(
                "Reddit refreshes about every {}",
                format_duration(config::REDDIT_SCRAPE_INTERVAL_SECS)
            ),
        ),
    };
    let ts = fetched.max(0) as u64;
    html! {
        span.provider-age data-provider=(provider.slug()) data-ts=(ts) title=(title) {
            (label) " "
            time { @if ts == 0 { "never" } @else { (format_time_ago_at(ts, now)) } }
        }
    }
}

/// "10 min", "3 h": whole units, for interval descriptions.
fn format_duration(secs: u64) -> String {
    if secs >= 3600 && secs.is_multiple_of(3600) {
        format!("{} h", secs / 3600)
    } else {
        format!("{} min", secs / 60)
    }
}

fn panel_header(
    icon: &'static str,
    link_class: &'static str,
    name: &'static str,
    href: &'static str,
    notes: Html,
    controls: Html,
) -> Html {
    let link_class = format!("source-name {link_class}");
    html! {
        header.panel-header {
            span.source-icon aria-hidden="true" { (Html::from_already_escaped_const(icon)) }
            a class=(link_class) href=(href) target="_blank" rel="noopener" { (name) }
            span.panel-notes {
                (notes)
                span.new-count hidden {}
            }
            (controls)
        }
    }
}

/// "stale 1d" beside the panel name while the shown list is stale. The client
/// rewrites it on every list switch, fragment swap, and time refresh.
fn stale_note(age: ListAge, now: i64) -> Html {
    let fetched = age.fetched.max(0) as u64;
    let now_u64 = now.max(0) as u64;
    let title = if fetched == 0 {
        "Stale: never updated".to_string()
    } else {
        format!(
            "Stale: updated {} ago",
            format_time_ago_at(fetched, now_u64)
        )
    };
    html! {
        span.stale-text hidden[!age.is_stale(now)] title=(title) {
            "stale"
            @if fetched > 0 { span.stale-age { " " (format_time_ago_at(fetched, now_u64)) } }
        }
    }
}

// ── Collection renderers ────────────────────────────────────────────

/// Selected list first, so the no-JS `:first-of-type` rule matches the server
/// render even when a cookie selects a non-default page.
fn hn_order(view: &View) -> Vec<&'static str> {
    let mut pages: Vec<&'static str> = config::HN_PAGES.iter().map(|&(name, _)| name).collect();
    pages.sort_by_key(|name| (*name != view.hn.as_str()) as u8);
    pages
}

fn lang_order(view: &View) -> Vec<(&'static str, String)> {
    let mut langs: Vec<(&'static str, String)> =
        std::iter::once((config::FILTER_ALL, config::FILTER_ALL.to_string()))
            .chain(
                config::GITHUB_LANGUAGES
                    .iter()
                    .map(|&(name, _)| (name, name.to_lowercase())),
            )
            .collect();
    langs.sort_by_key(|(_, value)| (value != &view.lang) as u8);
    langs
}

fn sub_order(view: &View) -> Vec<&'static str> {
    let mut subs: Vec<&'static str> = std::iter::once(config::FILTER_ALL)
        .chain(config::REDDIT_SUBREDDITS.iter().copied())
        .collect();
    subs.sort_by_key(|sub| (*sub != view.sub.as_str()) as u8);
    subs
}

fn render_hn_pages(data: Option<&DataSnapshot>, view: &View, now: u64) -> Html {
    let version = data.map_or(0, |d| Provider::Hn.version(d).max(0) as u64);
    html! {
        @for name in hn_order(view) {
            @if let Some(data) = data.filter(|_| name == view.hn) {
                (render_hn_fragment(name, data.hn_pages.get(name).map(Vec::as_slice), version, list_age(data, &hn_key(name)), now))
            } @else {
                ol.stories data-for-page=(name) {}
            }
        }
    }
}

fn render_gh_trending(data: Option<&DataSnapshot>, period: &str, view: &View) -> Html {
    let version = data.map_or(0, |d| Provider::Gh.version(d).max(0) as u64);
    html! {
        @for (_, lang) in lang_order(view) {
            @if let Some(data) = data.filter(|_| period == view.period && lang == view.lang) {
                (render_gh_fragment(&data.gh_trending, period, &lang, version, list_age(data, &gh_key(period, &lang)))
                    .unwrap_or_else(|| render_gh_placeholder(&lang)))
            } @else {
                (render_gh_placeholder(&lang))
            }
        }
    }
}

fn render_gh_placeholder(lang: &str) -> Html {
    html! { ol.repos data-for-lang=(lang) {} }
}

fn render_reddit_feed(data: Option<&DataSnapshot>, view: &View, now: u64) -> Html {
    let version = data.map_or(0, |d| Provider::Reddit.version(d).max(0) as u64);
    html! {
        @for sub in sub_order(view) {
            @if let Some(data) = data.filter(|_| sub == view.sub) {
                (render_reddit_fragment(&data.reddit_feed, sub, version, list_age(data, &reddit_key(sub)), now))
            } @else {
                ol.reddit-posts data-for-sub=(sub) {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the panel's stale note renders without `hidden`.
    fn note_shown(page: &str, panel: &str) -> bool {
        let section = page
            .find(&format!(r#"class="panel {panel}""#))
            .expect("panel");
        let note = page[section..]
            .find(r#"<span class="stale-text""#)
            .expect("note")
            + section;
        !page[note..].starts_with(r#"<span class="stale-text" hidden"#)
    }

    #[test]
    fn panel_marked_stale_from_selected_list() {
        let now = unix_now();
        let mut data = DataSnapshot::empty();
        data.hn_fetched = now;
        data.gh_fetched = now;
        data.reddit_fetched = now;
        crate::list_age::backfill(&mut data);
        // The selected weekly list is two days old; the daily one is fresh.
        data.list_fetched
            .insert(gh_key("weekly", "all"), now - 2 * 86_400);
        let view = View {
            period: "weekly".into(),
            ..View::default()
        };

        let page = render_page(&data, &view);

        assert!(note_shown(&page, "gh-panel"), "weekly is stale");
        assert!(!note_shown(&page, "hn-panel"), "hn is fresh");
        let daily = render_page(&data, &View::default());
        assert!(!note_shown(&daily, "gh-panel"), "daily is fresh");
    }

    #[test]
    fn unknown_view_values_fall_back() {
        let view = View {
            hn: "nope".into(),
            period: "yearly".into(),
            lang: "brainfuck".into(),
            sub: "missing".into(),
        }
        .normalized();

        assert_eq!(view, View::default());
    }

    /// The default page without its inlined `<style>` and `<script>` text.
    fn default_page() -> String {
        let mut data = DataSnapshot::empty();
        crate::list_age::backfill(&mut data);
        let mut page = render_page(&data, &View::default());
        for (open, close) in [("<style>", "</style>"), ("<script>", "</script>")] {
            while let Some(start) = page.find(open) {
                let end = page[start..].find(close).expect("closed") + start + close.len();
                page.replace_range(start..end, "");
            }
        }
        page
    }

    #[test]
    fn hn_page_is_radio_group() {
        let page = default_page();
        assert!(!page.contains("hn-select"), "the select is gone");
        assert!(
            page.contains(r#"<div class="segments hn-page" role="group" aria-label="HN page">"#)
        );
        for (name, checked) in [("top", true), ("newest", false), ("show", false)] {
            let input = format!(
                r#"<input id="hn-page-{name}" type="radio" name="hn-page" value="{name}"{}>"#,
                if checked { " checked" } else { "" }
            );
            assert!(page.contains(&input), "{input}");
        }
    }

    #[test]
    fn header_names() {
        let page = default_page();
        for name in [">Hacker News</a>", ">GitHub</a>", ">Reddit</a>"] {
            assert!(page.contains(name), "{name}");
        }
        assert!(page.contains(r#"aria-label="GitHub Trending""#));
        // Each header shows its source icon, hidden from screen readers.
        assert_eq!(
            page.matches(r#"<span class="source-icon" aria-hidden="true"><svg"#)
                .count(),
            3
        );
        assert!(
            !page.contains("offline-indicator"),
            "offline is a word in the status line"
        );
        // The client fills and shows the count of new items.
        assert_eq!(
            page.matches(r#"<span class="new-count" hidden></span>"#)
                .count(),
            3
        );
    }
}
