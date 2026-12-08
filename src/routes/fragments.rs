//! Per-list fragments (`/f/...`): shared pre-rendered lists and private
//! custom lists combined from several sources.

use std::sync::{Arc, LazyLock};
use std::time::Instant;

use axum::body::Body;
use axum::extract::{Path, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_ENCODING, CONTENT_TYPE, ETAG, VARY};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use super::request::{accepted_encoding, not_modified, parse_query};
use super::{BoundedCache, X_DATA_VERSION, try_render_slot};
use crate::cache::{self, AppState, Fragment, Provider};
use crate::config;
use crate::list_age;
use crate::render;

const X_CUSTOM_FRAGMENT: &str = "x-tty1-custom";

static CUSTOM_FRAGMENTS: LazyLock<BoundedCache<String, cache::EncodedFragment>> =
    LazyLock::new(|| BoundedCache::new(config::CUSTOM_FRAGMENT_CACHE_ENTRIES));

pub(super) async fn fragment_hn(
    State(state): State<AppState>,
    Path(page): Path<String>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response {
    fragment_response(&state, &cache::hn_key(&page), &headers, &raw)
}

pub(super) async fn fragment_gh(
    State(state): State<AppState>,
    Path((period, lang)): Path<(String, String)>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = parse_query(raw.as_deref());
    if lang == "mine" {
        return custom_gh_fragment(&state, &period, query.get("langs"), &headers).await;
    }
    fragment_response(&state, &cache::gh_key(&period, &lang), &headers, &raw)
}

pub(super) async fn fragment_reddit(
    State(state): State<AppState>,
    Path(sub): Path<String>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response {
    let query = parse_query(raw.as_deref());
    if sub == config::FILTER_ALL && query.contains_key("subs") {
        return custom_reddit_fragment(&state, query.get("subs"), &headers).await;
    }
    fragment_response(&state, &cache::reddit_key(&sub), &headers, &raw)
}

fn custom_subs(raw: Option<&String>) -> Vec<String> {
    let mut subs: Vec<String> = raw
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(|sub| sub.trim().to_lowercase())
        .filter(|sub| {
            config::REDDIT_SUBREDDITS
                .iter()
                .any(|configured| configured.eq_ignore_ascii_case(sub))
        })
        .collect();
    subs.sort_unstable();
    subs.dedup();
    subs
}

fn custom_langs(raw: Option<&String>) -> Vec<String> {
    let mut langs: Vec<String> = raw
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(|lang| lang.trim().to_lowercase())
        .filter(|lang| lang != config::FILTER_ALL && render::valid_lang(lang))
        .collect();
    langs.sort_unstable();
    langs.dedup();
    langs
}

/// Private list built from the selected subreddits; never shared or cached
/// beyond this server's bounded per-version cache.
async fn custom_reddit_fragment(
    state: &AppState,
    raw_subs: Option<&String>,
    headers: &HeaderMap,
) -> Response {
    let subs = custom_subs(raw_subs);
    if subs.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let data = state.data.load_full();
    let version = Provider::Reddit.version(&data);
    let key = format!("reddit:all:{}", subs.join(","));
    custom_fragment(headers, "reddit", version, key, move |attr_version| {
        let age = list_age::newest_age(&data, subs.iter().map(|sub| cache::reddit_key(sub)));
        let mut posts = Vec::new();
        for sub in &subs {
            if let Some(items) = data.reddit_feed.get(sub) {
                posts.extend(items.iter().cloned());
            }
        }
        posts.sort_by_key(|post| std::cmp::Reverse(post.score));
        posts.truncate(config::CUSTOM_LIST_LIMIT);
        let html = render::render_reddit_custom_fragment(&posts, attr_version, age).into_string();
        (html, posts.len())
    })
    .await
}

/// Private list built from the selected languages for one period.
async fn custom_gh_fragment(
    state: &AppState,
    period: &str,
    raw_langs: Option<&String>,
    headers: &HeaderMap,
) -> Response {
    if !render::valid_period(period) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let langs = custom_langs(raw_langs);
    if langs.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let data = state.data.load_full();
    let version = Provider::Gh.version(&data);
    let key = format!("gh:{period}:mine:{}", langs.join(","));
    let period = period.to_string();
    custom_fragment(headers, "github", version, key, move |attr_version| {
        let mut repos = Vec::new();
        for lang in &langs {
            let Some(display) = render::lang_display(lang) else {
                continue;
            };
            if let Some(items) = data.gh_trending.get(&(period.clone(), display.to_string())) {
                repos.extend(items.iter().cloned());
            }
        }
        repos.sort_by_key(|repo| std::cmp::Reverse(repo.stars));
        repos.truncate(config::CUSTOM_LIST_LIMIT);
        let age =
            list_age::newest_age(&data, langs.iter().map(|lang| cache::gh_key(&period, lang)));
        let html = render::render_gh_custom_fragment(&repos, attr_version, age).into_string();
        (html, repos.len())
    })
    .await
}

/// Serves a custom list from the per-version cache, or renders it with
/// `render` (given the list version, returning the HTML and item count) on a
/// blocking thread: Maud rendering and compression are CPU-bound.
async fn custom_fragment(
    headers: &HeaderMap,
    provider: &'static str,
    version: i64,
    key: String,
    render: impl FnOnce(u64) -> (String, usize) + Send + 'static,
) -> Response {
    let selected = accepted_encoding(headers);
    let accept_zstd = selected == Some("zstd");
    let accept_gzip = selected == Some("gzip");
    let cache_key = format!("{version}:{accept_zstd}:{accept_gzip}:{key}");
    if let Some(fragment) = CUSTOM_FRAGMENTS.get(&cache_key) {
        return custom_fragment_response((*fragment).clone(), version);
    }
    let Some(permit) = try_render_slot() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let started = Instant::now();
        let (html, items) = render(version.max(0) as u64);
        let fragment = cache::encode_custom_fragment(html, version, accept_zstd, accept_gzip)?;
        CUSTOM_FRAGMENTS.insert(cache_key, Arc::new(fragment.clone()));
        tracing::debug!(
            provider,
            items,
            elapsed_ms = started.elapsed().as_millis(),
            "custom fragment rendered"
        );
        Some(fragment)
    })
    .await;

    match result {
        Ok(Some(fragment)) => custom_fragment_response(fragment, version),
        Ok(None) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Err(error) => {
            tracing::error!(provider, error = %error, "custom fragment task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn custom_fragment_response(fragment: cache::EncodedFragment, version: i64) -> Response {
    let mut builder = Response::builder()
        .header(VARY, "Accept-Encoding")
        .header(ETAG, fragment.etag)
        .header(CACHE_CONTROL, "private, no-store")
        .header(X_DATA_VERSION, version.to_string())
        .header(X_CUSTOM_FRAGMENT, "1")
        .header(CONTENT_TYPE, "text/html; charset=utf-8");
    if let Some(encoding) = fragment.encoding {
        builder = builder.header(CONTENT_ENCODING, encoding);
    }
    builder
        .body(Body::from(fragment.body))
        .expect("valid custom fragment response")
}

fn fragment_response(
    state: &AppState,
    key: &str,
    headers: &HeaderMap,
    raw_query: &Option<String>,
) -> Response {
    let snapshot = state.fragments.load();
    let Some(fragment) = snapshot.get(key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let query = parse_query(raw_query.as_deref());
    let shell_version = state.html.load().version;
    let (version_matches, version) = match query.get("v") {
        Some(requested) if *requested == fragment.version.to_string() => (true, fragment.version),
        // A page loaded before per-provider versions asks for every list at the
        // shell's version and rejects any other `x-data-version`.
        Some(requested) if *requested == shell_version.to_string() => (true, shell_version),
        Some(_) => (false, fragment.version),
        None => (true, fragment.version),
    };
    fragment_body(fragment, version, headers, version_matches)
}

fn fragment_body(
    fragment: &Fragment,
    version: i64,
    headers: &HeaderMap,
    version_matches: bool,
) -> Response {
    // A client can briefly hold a newer shell than the fragment store. Do not
    // let that response be cached under the requested version.
    let cache_control = if version_matches {
        "public, max-age=60"
    } else {
        "no-store"
    };
    if version_matches
        && let Some(r) = not_modified(headers, &fragment.etag, cache_control, "Accept-Encoding")
    {
        return r;
    }

    let (body, encoding) = match accepted_encoding(headers) {
        Some("zstd") => (fragment.zstd.clone(), Some("zstd")),
        Some("gzip") => (fragment.gzip.clone(), Some("gzip")),
        _ => (fragment.html.clone(), None),
    };

    let mut builder = Response::builder()
        .header(VARY, "Accept-Encoding")
        .header(ETAG, &*fragment.etag)
        .header(CACHE_CONTROL, cache_control)
        .header(X_DATA_VERSION, version.to_string())
        .header(CONTENT_TYPE, "text/html; charset=utf-8");

    if let Some(enc) = encoding {
        builder = builder.header(CONTENT_ENCODING, enc);
    }
    builder.body(Body::from(body)).expect("valid response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_subs_filter_sort_and_dedupe() {
        let raw = "Docker,rust,docker,bogus".to_string();
        assert_eq!(custom_subs(Some(&raw)), vec!["docker", "rust"]);
    }

    #[test]
    fn custom_subs_accept_configured_mixed_case_names() {
        let raw = "ClaudeAI,NixOS,OpenAI,docker".to_string();
        assert_eq!(
            custom_subs(Some(&raw)),
            vec!["claudeai", "docker", "nixos", "openai"]
        );
    }

    #[test]
    fn custom_langs_normalize_and_filter() {
        let raw = "Rust,go,rust,bogus,all".to_string();
        assert_eq!(custom_langs(Some(&raw)), vec!["go", "rust"]);
    }
}
