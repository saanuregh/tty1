//! The dashboard shell (shared or per-view) and the settings page.

use std::sync::{Arc, LazyLock};
use std::time::Instant;

use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;

use super::request::{
    html_response, negotiated_body, not_modified, parse_cookies, parse_query, select_view,
};
use super::{BoundedCache, try_render_slot};
use crate::cache::unix_now;
use crate::cache::{self, AppState, HtmlSnapshot};
use crate::config;
use crate::render::{self, View};

const VARY_PAGE: &str = "Accept-Encoding, Cookie";

struct SettingsPage {
    html: Bytes,
    gzip: Bytes,
    zstd: Bytes,
    etag: String,
}

static SETTINGS_PAGE: LazyLock<SettingsPage> = LazyLock::new(|| {
    let html = render::render_settings_page();
    let etag = cache::compute_etag(html.as_bytes());
    let (html, gzip, zstd) = cache::encode_parts(html).expect("settings page compression failed");
    SettingsPage {
        html,
        gzip,
        zstd,
        etag,
    }
});

static CUSTOM_PAGES: LazyLock<BoundedCache<String, HtmlSnapshot>> =
    LazyLock::new(|| BoundedCache::new(config::CUSTOM_PAGE_CACHE_ENTRIES));

pub(super) async fn index(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response {
    let cookies = parse_cookies(&headers);
    let query = parse_query(raw.as_deref());
    let (view, personalized) = select_view(&query, &cookies);

    let loading = state.html.load().is_loading;
    let snapshot = if loading || view == View::default() {
        state.html.load_full()
    } else {
        let data = state.data.load_full();
        let version = data.last_fetched;
        let time_bucket = unix_now() / config::HTML_REFRESH_SECS as i64;
        let cache_key = format!(
            "{version}:{time_bucket}:{}|{}|{}|{}",
            view.hn, view.period, view.lang, view.sub
        );
        if let Some(snapshot) = CUSTOM_PAGES.get(&cache_key) {
            snapshot
        } else {
            let Some(permit) = try_render_slot() else {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            let request_view = view.clone();
            let started = Instant::now();
            // Maud rendering and compression are CPU-bound; keep them off the
            // Tokio worker that fragment requests need.
            match tokio::task::spawn_blocking(move || {
                let _permit = permit;
                HtmlSnapshot::from_normalized_at(&data, &request_view, time_bucket)
            })
            .await
            {
                Ok(Some(snapshot)) => {
                    tracing::debug!(
                        elapsed_ms = started.elapsed().as_millis(),
                        "custom shell rendered"
                    );
                    let snapshot = Arc::new(snapshot);
                    CUSTOM_PAGES.insert(cache_key, snapshot.clone());
                    snapshot
                }
                _ => state.html.load_full(),
            }
        }
    };

    page_response(&snapshot, &headers, personalized)
}

fn page_response(snapshot: &HtmlSnapshot, headers: &HeaderMap, personalized: bool) -> Response {
    let max_age = snapshot.refresh_secs.to_string();
    // The loading page must never be cached: the service worker would serve it
    // as the first paint long after real data arrived.
    let cache_control = if snapshot.is_loading {
        "no-store".to_string()
    } else if personalized {
        format!("private, max-age={max_age}")
    } else {
        format!("public, max-age={max_age}")
    };

    if !snapshot.is_loading
        && let Some(r) = not_modified(headers, &snapshot.etag, &cache_control, VARY_PAGE)
    {
        return r;
    }

    let (body, encoding) = negotiated_body(headers, &snapshot.html, &snapshot.gzip, &snapshot.zstd);
    html_response(
        body,
        encoding,
        &snapshot.etag,
        &cache_control,
        VARY_PAGE,
        Some(snapshot.version),
        snapshot.is_loading.then_some(max_age.as_str()),
    )
}

pub(super) async fn settings(headers: HeaderMap) -> Response {
    if let Some(response) =
        not_modified(&headers, &SETTINGS_PAGE.etag, "no-cache", "Accept-Encoding")
    {
        return response;
    }
    let page = &*SETTINGS_PAGE;
    let (body, encoding) = negotiated_body(&headers, &page.html, &page.gzip, &page.zstd);
    html_response(
        body,
        encoding,
        &SETTINGS_PAGE.etag,
        "no-cache",
        "Accept-Encoding",
        None,
        None,
    )
}
