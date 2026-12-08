//! HTTP routes. Handlers live in modules by concern; this module holds the
//! router, the security headers, the small API, and state shared between
//! handlers (render slots and the bounded caches).

mod fragments;
mod pages;
mod request;
mod static_files;

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::error_handling::HandleErrorLayer;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_TYPE, HeaderName, HeaderValue, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
    X_FRAME_OPTIONS,
};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::ServiceBuilder;
use tower::timeout::TimeoutLayer;
use tower_http::compression::CompressionLayer;

use crate::cache::{self, AppState, Provider};
use crate::config;
use crate::list_age;
use crate::render;

const X_DATA_VERSION: &str = "x-data-version";

static RENDER_SLOTS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(config::MAX_CONCURRENT_RENDERS)));

pub(super) fn try_render_slot() -> Option<OwnedSemaphorePermit> {
    RENDER_SLOTS.clone().try_acquire_owned().ok()
}

struct CacheState<K, V> {
    values: HashMap<K, Arc<V>>,
    order: VecDeque<K>,
}

pub(super) struct BoundedCache<K, V> {
    capacity: usize,
    state: Mutex<CacheState<K, V>>,
}

impl<K, V> BoundedCache<K, V>
where
    K: Eq + Hash + Clone,
{
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            state: Mutex::new(CacheState {
                values: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }

    pub(super) fn get(&self, key: &K) -> Option<Arc<V>> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values
            .get(key)
            .cloned()
    }

    pub(super) fn insert(&self, key: K, value: Arc<V>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = state.values.get_mut(&key) {
            *slot = value;
            return;
        }
        if state.values.len() >= self.capacity
            && let Some(oldest) = state.order.pop_front()
        {
            state.values.remove(&oldest);
        }
        state.order.push_back(key.clone());
        state.values.insert(key, value);
    }
}

// ── Router ──────────────────────────────────────────────────────────

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(pages::index))
        .route("/settings", get(pages::settings))
        .route("/api/health", get(api_health))
        .route("/api/version", get(api_version))
        .route("/f/hn/{page}", get(fragments::fragment_hn))
        .route("/f/gh/{period}/{lang}", get(fragments::fragment_gh))
        .route("/f/reddit/{sub}", get(fragments::fragment_reddit))
        .route("/favicon.svg", get(static_files::favicon))
        .route("/icon-192.png", get(static_files::app_icon_192))
        .route("/icon-512.png", get(static_files::app_icon_512))
        .route("/apple-touch-icon.png", get(static_files::apple_touch_icon))
        .route("/manifest.json", get(static_files::manifest))
        .route("/sw.js", get(static_files::sw))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
        .layer(
            ServiceBuilder::new()
                .layer(HandleErrorLayer::new(|_: tower::BoxError| async {
                    StatusCode::REQUEST_TIMEOUT
                }))
                .layer(TimeoutLayer::new(Duration::from_secs(
                    config::HANDLER_TIMEOUT_SECS,
                )))
                .layer(CompressionLayer::new()),
        )
}

// ── Security middleware ─────────────────────────────────────────────

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    h.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    h.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_str(&crate::csp::CSP_HEADER).expect("valid CSP header"),
    );
    response
}

// ── API ─────────────────────────────────────────────────────────────

async fn api_health(State(state): State<AppState>) -> Response {
    let (status, body) = health(&state.data.load(), chrono::Utc::now().timestamp());
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from(body))
        .expect("valid response")
}

/// `ok` once data is loaded, then one `stale <key> <age>` line per stale list.
/// Stale lists keep the `200`: a monitor must not restart a server over one
/// dead subreddit.
fn health(data: &cache::DataSnapshot, now: i64) -> (StatusCode, String) {
    if data.last_fetched.timestamp() <= 0 {
        return (StatusCode::SERVICE_UNAVAILABLE, "loading".to_string());
    }
    let mut body = "ok".to_string();
    for (key, age) in list_age::stale_lists(data, now) {
        let age = if age.fetched > 0 {
            render::format_time_ago(age.fetched as u64)
        } else {
            "never".to_string()
        };
        body.push_str(&format!("\nstale {key} {age}"));
    }
    (StatusCode::OK, body)
}

/// Cheap poll target for the dashboard's auto-update. About 40 bytes, so a tab
/// can check every minute without refetching the page.
async fn api_version(State(state): State<AppState>) -> Response {
    let html = state.html.load();
    let fragments = state.fragments.load();
    let versions: serde_json::Map<String, serde_json::Value> = Provider::ALL
        .into_iter()
        .map(|provider| {
            (
                provider.slug().to_string(),
                fragments.version(provider).into(),
            )
        })
        .collect();
    let body = serde_json::json!({
        "last_fetched": html.version,
        "etag": html.etag,
        "versions": versions,
    })
    .to_string();

    Response::builder()
        .header(CONTENT_TYPE, "application/json")
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from(body))
        .expect("valid response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_lists_stale_lists() {
        let now = chrono::Utc::now();
        let mut data = cache::DataSnapshot::empty();
        assert_eq!(
            health(&data, now.timestamp()).0,
            StatusCode::SERVICE_UNAVAILABLE
        );

        data.last_fetched = now;
        data.hn_fetched = now;
        data.gh_fetched = now;
        data.reddit_fetched = now;
        list_age::backfill(&mut data);
        assert_eq!(
            health(&data, now.timestamp()),
            (StatusCode::OK, "ok".to_string())
        );

        data.list_fetched
            .insert(cache::reddit_key("zig"), now - chrono::TimeDelta::hours(9));
        assert_eq!(
            health(&data, now.timestamp()),
            (StatusCode::OK, "ok\nstale reddit:zig 9h".to_string())
        );
    }
}
