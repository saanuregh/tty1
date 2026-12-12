//! Icons, the web app manifest, and the service worker, compiled in.

use std::sync::LazyLock;

use axum::body::Body;
use axum::http::HeaderMap;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, VARY};
use axum::response::Response;

use super::request::not_modified;
use crate::cache;

const SW_JS: &str = include_str!("../static/sw.js");
static SW_ETAG: LazyLock<String> = LazyLock::new(|| cache::compute_etag(SW_JS.as_bytes()));

pub(super) async fn favicon() -> Response {
    static_response(
        include_str!("../static/icons/favicon.svg"),
        "image/svg+xml",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn app_icon_192() -> Response {
    static_response(
        include_bytes!("../static/icons/icon-192.png").as_slice(),
        "image/png",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn app_icon_512() -> Response {
    static_response(
        include_bytes!("../static/icons/icon-512.png").as_slice(),
        "image/png",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn app_icon_maskable_512() -> Response {
    static_response(
        include_bytes!("../static/icons/icon-maskable-512.png").as_slice(),
        "image/png",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn apple_touch_icon() -> Response {
    static_response(
        include_bytes!("../static/icons/apple-touch-icon.png").as_slice(),
        "image/png",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn manifest() -> Response {
    static_response(
        include_str!("../static/manifest.json"),
        "application/manifest+json",
        "public, max-age=3600",
    )
}

pub(super) async fn sw(headers: HeaderMap) -> Response {
    if let Some(r) = not_modified(&headers, &SW_ETAG, "no-cache", "Accept-Encoding") {
        return r;
    }
    Response::builder()
        .header(CONTENT_TYPE, "application/javascript")
        .header(CACHE_CONTROL, "no-cache")
        .header(VARY, "Accept-Encoding")
        .header(ETAG, &*SW_ETAG)
        .body(Body::from(SW_JS))
        .expect("valid response")
}

fn static_response(
    body: impl Into<Body>,
    content_type: &'static str,
    cache_control: &'static str,
) -> Response {
    Response::builder()
        .header(CONTENT_TYPE, content_type)
        .header(CACHE_CONTROL, cache_control)
        .body(body.into())
        .expect("valid response")
}
