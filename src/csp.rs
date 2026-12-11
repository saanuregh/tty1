use std::sync::LazyLock;

use crate::render;

/// Built once at startup: inline scripts are `include_str!` constants, so the
/// hashes never change.
pub static CSP_HEADER: LazyLock<String> = LazyLock::new(build_header);

fn build_header() -> String {
    // Every inline script is one bundle or one constant, so the hash input is
    // exactly the string Maud emits.
    let inline_scripts = [
        render::THEME_BOOTSTRAP,
        render::SW_REGISTER,
        render::DASHBOARD_JS,
        render::SETTINGS_JS,
    ];

    let hashes: Vec<String> = inline_scripts.iter().map(|s| hash(s)).collect();
    let style_hashes: Vec<String> = [render::DASHBOARD_CSS, render::SETTINGS_CSS]
        .iter()
        .map(|s| hash(s))
        .collect();

    format!(
        "default-src 'self'; \
         script-src 'self' {}; \
         style-src 'self' {}; \
         img-src 'self' data:; \
         connect-src 'self'; \
         manifest-src 'self'; \
         frame-ancestors 'none'; \
         base-uri 'none'; \
         form-action 'none'; \
         object-src 'none'",
        hashes.join(" "),
        style_hashes.join(" ")
    )
}

fn hash(value: &str) -> String {
    let digest = openssl::sha::sha256(value.as_bytes());
    format!("'sha256-{}'", openssl::base64::encode_block(&digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_hashes_every_inline_script() {
        assert_eq!(CSP_HEADER.matches("'sha256-").count(), 6);
    }

    #[test]
    fn style_src_uses_hashes_without_unsafe_inline() {
        let style = CSP_HEADER
            .split(';')
            .find(|d| d.trim().starts_with("style-src"))
            .expect("style-src directive");
        assert!(!style.contains("'unsafe-inline'"));
        assert_eq!(style.matches("'sha256-").count(), 2);
    }
}
