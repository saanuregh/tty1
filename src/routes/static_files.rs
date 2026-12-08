//! Icons, the web app manifest, and the service worker, compiled in.

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::Response;

pub(super) async fn favicon() -> Response {
    static_response(
        include_str!("../static/icons/favicon.svg"),
        "image/svg+xml",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn app_icon_192() -> Response {
    static_bytes_response(
        include_bytes!("../static/icons/icon-192.png"),
        "image/png",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn app_icon_512() -> Response {
    static_bytes_response(
        include_bytes!("../static/icons/icon-512.png"),
        "image/png",
        "public, max-age=31536000, immutable",
    )
}

pub(super) async fn apple_touch_icon() -> Response {
    static_bytes_response(
        include_bytes!("../static/icons/apple-touch-icon.png"),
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

pub(super) async fn sw() -> Response {
    static_response(
        include_str!("../static/sw.js"),
        "application/javascript",
        "no-cache",
    )
}

fn static_response(
    body: &'static str,
    content_type: &'static str,
    cache_control: &'static str,
) -> Response {
    Response::builder()
        .header(CONTENT_TYPE, content_type)
        .header(CACHE_CONTROL, cache_control)
        .body(Body::from(body))
        .expect("valid response")
}

fn static_bytes_response(
    body: &'static [u8],
    content_type: &'static str,
    cache_control: &'static str,
) -> Response {
    Response::builder()
        .header(CONTENT_TYPE, content_type)
        .header(CACHE_CONTROL, cache_control)
        .body(Body::from(body))
        .expect("valid response")
}
