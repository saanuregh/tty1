//! Request parsing and conditional-response helpers shared by the handlers.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::header::{
    ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_TYPE, COOKIE, ETAG, IF_NONE_MATCH,
    REFRESH, VARY,
};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use bytes::Bytes;

use crate::render::{self, View};

/// Query params win over cookies; invalid values fall through to the next
/// source. `personalized` is true when a cookie supplied a valid value.
pub(super) fn select_view(
    query: &HashMap<String, String>,
    cookies: &HashMap<String, String>,
) -> (View, bool) {
    let default = View::default();
    let (hn, hn_cookie) = pick(
        query.get("hn").map(String::as_str),
        cookies.get("tty1_hn").map(String::as_str),
        render::valid_hn,
    );
    let (period, period_cookie) = pick(
        query.get("period").map(String::as_str),
        cookies.get("tty1_period").map(String::as_str),
        render::valid_period,
    );
    let (lang, lang_cookie) = pick(
        query.get("lang").map(String::as_str),
        cookies.get("tty1_lang").map(String::as_str),
        render::valid_lang,
    );
    let (sub, sub_cookie) = pick(
        query.get("sub").map(String::as_str),
        cookies.get("tty1_sub").map(String::as_str),
        render::valid_sub,
    );

    let view = View {
        hn: hn.unwrap_or(&default.hn).to_string(),
        period: period.unwrap_or(&default.period).to_string(),
        lang: lang.unwrap_or(&default.lang).to_string(),
        sub: sub.unwrap_or(&default.sub).to_string(),
    }
    .normalized();

    (
        view,
        hn_cookie || period_cookie || lang_cookie || sub_cookie,
    )
}

fn pick<'a>(
    query: Option<&'a str>,
    cookie: Option<&'a str>,
    valid: fn(&str) -> bool,
) -> (Option<&'a str>, bool) {
    if let Some(value) = query.filter(|value| valid(value)) {
        return (Some(value), false);
    }
    if let Some(value) = cookie.filter(|value| valid(value)) {
        return (Some(value), true);
    }
    (None, false)
}

const VIEW_QUERY_KEYS: &[&str] = &["hn", "period", "lang", "sub"];
const VIEW_COOKIE_KEYS: &[&str] = &["tty1_hn", "tty1_period", "tty1_lang", "tty1_sub"];

/// First value wins for repeated keys, so a hand-edited or doubled query
/// parameter cannot turn the dashboard into a 400. Only known view keys are
/// stored so arbitrary query params cannot allocate unboundedly.
pub(super) fn parse_query(raw: Option<&str>) -> HashMap<String, String> {
    let mut query = HashMap::new();
    for (name, value) in form_urlencoded::parse(raw.unwrap_or("").as_bytes()) {
        if VIEW_QUERY_KEYS.contains(&name.as_ref()) {
            query
                .entry(name.into_owned())
                .or_insert_with(|| value.into_owned());
        }
    }
    query
}

/// Looks up a single query parameter without allocating a map. First value wins.
pub(super) fn query_param(raw: Option<&str>, key: &str) -> Option<String> {
    form_urlencoded::parse(raw?.as_bytes())
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.into_owned())
}

pub(super) fn parse_cookies(headers: &HeaderMap) -> HashMap<String, String> {
    let mut cookies = HashMap::new();
    for header in headers.get_all(COOKIE) {
        let Ok(value) = header.to_str() else {
            continue;
        };
        for pair in value.split(';') {
            let Some((name, raw)) = pair.trim().split_once('=') else {
                continue;
            };
            let name = name.trim();
            if !VIEW_COOKIE_KEYS.contains(&name) {
                continue;
            }
            let value = percent_encoding::percent_decode_str(raw.trim()).decode_utf8_lossy();
            cookies.insert(name.to_string(), value.into_owned());
        }
    }
    cookies
}

/// 304 when If-None-Match matches the ETag, including multi-value headers
/// and `*`.
pub(super) fn not_modified(
    headers: &HeaderMap,
    etag: &str,
    cache_control: &str,
    vary: &str,
) -> Option<Response> {
    let matched = headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|candidate| {
            let candidate = candidate.trim();
            if candidate == "*" {
                return true;
            }
            candidate.strip_prefix("W/").unwrap_or(candidate)
                == etag.strip_prefix("W/").unwrap_or(etag)
        });
    if !matched {
        return None;
    }
    Some(
        Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(VARY, vary)
            .header(ETAG, etag)
            .header(CACHE_CONTROL, cache_control)
            .body(Body::empty())
            .expect("valid response"),
    )
}

fn encoding_quality(accept: &str, encoding: &str) -> f64 {
    let mut wildcard = None;
    for part in accept.split(',') {
        let mut pieces = part.trim().split(';');
        let name = pieces.next().unwrap_or("").trim();
        let quality = pieces
            .filter_map(|parameter| {
                parameter
                    .trim()
                    .strip_prefix("q=")
                    .and_then(|value| value.trim().parse::<f64>().ok())
            })
            .next()
            .unwrap_or(1.0);
        if name.eq_ignore_ascii_case(encoding) {
            return quality;
        }
        if name == "*" {
            wildcard = Some(quality);
        }
    }
    wildcard.unwrap_or(0.0)
}

fn preferred_encoding(accept: &str) -> Option<&'static str> {
    let zstd = encoding_quality(accept, "zstd");
    let gzip = encoding_quality(accept, "gzip");
    if zstd > 0.0 && zstd >= gzip {
        Some("zstd")
    } else if gzip > 0.0 {
        Some("gzip")
    } else {
        None
    }
}

pub(super) fn accepted_encoding(headers: &HeaderMap) -> Option<&'static str> {
    let mut values = headers
        .get_all(ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok());
    let first = values.next()?;
    if let Some(second) = values.next() {
        let mut combined = String::with_capacity(first.len() + 2 + second.len());
        combined.push_str(first);
        combined.push_str(", ");
        combined.push_str(second);
        for extra in values {
            combined.push_str(", ");
            combined.push_str(extra);
        }
        preferred_encoding(&combined)
    } else {
        preferred_encoding(first)
    }
}

/// Picks the pre-compressed copy the request accepts, with its `Content-Encoding`.
pub(super) fn negotiated_body(
    headers: &HeaderMap,
    html: &Bytes,
    gzip: &Bytes,
    zstd: &Bytes,
) -> (Bytes, Option<&'static str>) {
    match accepted_encoding(headers) {
        Some("zstd") => (zstd.clone(), Some("zstd")),
        Some("gzip") => (gzip.clone(), Some("gzip")),
        _ => (html.clone(), None),
    }
}

/// Builds a negotiated `text/html` response with shared caching/encoding headers.
pub(super) fn html_response(
    body: Bytes,
    encoding: Option<&'static str>,
    etag: &str,
    cache_control: &str,
    vary: &str,
    version: Option<i64>,
    refresh_secs: Option<&str>,
) -> Response {
    let mut builder = Response::builder()
        .header(VARY, vary)
        .header(ETAG, etag)
        .header(CACHE_CONTROL, cache_control)
        .header(CONTENT_TYPE, "text/html; charset=utf-8");
    if let Some(version) = version {
        builder = builder.header(super::X_DATA_VERSION, version.to_string());
    }
    if let Some(enc) = encoding {
        builder = builder.header(CONTENT_ENCODING, enc);
    }
    if let Some(secs) = refresh_secs {
        builder = builder.header(REFRESH, secs);
    }
    builder.body(Body::from(body)).expect("valid response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_modified_reads_every_header_line() {
        let mut headers = HeaderMap::new();
        headers.append(
            IF_NONE_MATCH,
            axum::http::HeaderValue::from_static("\"other\""),
        );
        headers.append(
            IF_NONE_MATCH,
            axum::http::HeaderValue::from_static("\"etag\""),
        );

        let response = not_modified(
            &headers,
            "\"etag\"",
            "public, max-age=60",
            "Accept-Encoding",
        )
        .expect("matching validator");

        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(
            response
                .headers()
                .get(VARY)
                .and_then(|value| value.to_str().ok()),
            Some("Accept-Encoding")
        );
    }

    #[test]
    fn preferred_encoding_respects_quality() {
        assert_eq!(preferred_encoding("gzip;q=1, zstd;q=0.5"), Some("gzip"));
        assert_eq!(preferred_encoding("gzip;q=0, *;q=1"), Some("zstd"));
        assert_eq!(preferred_encoding("br"), None);
    }

    #[test]
    fn not_modified_uses_weak_comparison() {
        let mut headers = HeaderMap::new();
        headers.insert(
            IF_NONE_MATCH,
            axum::http::HeaderValue::from_static("\"opaque-tag\""),
        );

        let response = not_modified(
            &headers,
            "W/\"opaque-tag\"",
            "public, max-age=60",
            "Accept-Encoding",
        );

        assert_eq!(
            response.map(|response| response.status()),
            Some(StatusCode::NOT_MODIFIED)
        );
    }

    #[test]
    fn cookie_view_wins_when_query_is_absent() {
        let query = HashMap::new();
        let cookies = HashMap::from([
            ("tty1_hn".to_string(), "newest".to_string()),
            ("tty1_lang".to_string(), "c++".to_string()),
            ("tty1_sub".to_string(), "NixOS".to_string()),
        ]);

        let (view, personalized) = select_view(&query, &cookies);

        assert!(personalized);
        assert_eq!(view.hn, "newest");
        assert_eq!(view.lang, "c++");
        assert_eq!(view.sub, "NixOS");
    }

    #[test]
    fn query_overrides_cookie_and_clears_personalized() {
        let query = HashMap::from([("hn".to_string(), "show".to_string())]);
        let cookies = HashMap::from([("tty1_hn".to_string(), "newest".to_string())]);

        let (view, personalized) = select_view(&query, &cookies);

        assert!(!personalized);
        assert_eq!(view.hn, "show");
    }

    #[test]
    fn invalid_cookie_values_fall_back() {
        let query = HashMap::new();
        let cookies = HashMap::from([
            ("tty1_hn".to_string(), "bogus".to_string()),
            ("tty1_lang".to_string(), "bogus".to_string()),
            ("tty1_sub".to_string(), "bogus".to_string()),
        ]);

        let (view, personalized) = select_view(&query, &cookies);

        assert!(!personalized);
        assert_eq!(view, View::default());
    }

    #[test]
    fn duplicate_query_params_keep_the_first_value() {
        let query = parse_query(Some("hn=top&hn=show&lang=c%2B%2B"));

        assert_eq!(query.get("hn").map(String::as_str), Some("top"));
        assert_eq!(query.get("lang").map(String::as_str), Some("c++"));
    }

    #[test]
    fn query_decoding_handles_plus_and_percent() {
        let query = parse_query(Some("sub=hello+world&lang=c%2B%2B"));

        assert_eq!(query.get("sub").map(String::as_str), Some("hello world"));
        assert_eq!(query.get("lang").map(String::as_str), Some("c++"));
    }
}
