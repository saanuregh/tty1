//! Exports static extension HTML shells, theme bootstrap, and MV3 manifests from
//! the Rust single source of truth (`src/config.rs`, `src/render/`, `Cargo.toml`).

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Value, json};

use crate::{config, render};

const EXTENSION_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' https: http:; object-src 'none'; base-uri 'none'; form-action 'none'";

fn manifest_for(firefox: bool, version: &str) -> io::Result<Value> {
    let valid_ver = version.split('.').count() == 3
        && version
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    if !valid_ver {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid extension version: {version}"),
        ));
    }
    let default_host = format!(
        "{}/*",
        config::EXTENSION_DEFAULT_SERVER.trim_end_matches('/')
    );
    let png_icons = json!({
        "16": "icons/icon-16.png",
        "32": "icons/icon-32.png",
        "48": "icons/icon-48.png",
        "128": "icons/icon-128.png",
    });

    let mut manifest = json!({
        "manifest_version": 3,
        "name": "tty1",
        "version": version,
        "description": render::APP_DESCRIPTION,
        "homepage_url": config::REPO_URL,
        "permissions": ["storage"],
        "host_permissions": [default_host],
        "optional_host_permissions": ["https://*/*", "http://*/*"],
        "chrome_url_overrides": { "newtab": "newtab.html" },
        "options_ui": { "page": "settings.html", "open_in_tab": true },
        "content_security_policy": { "extension_pages": EXTENSION_CSP },
    });

    let obj = manifest.as_object_mut().expect("manifest is an object");
    if firefox {
        // Firefox separates Homepage/new windows from New Tab; Chrome rejects
        // relative URLs in `chrome_settings_overrides.homepage`.
        obj.insert(
            "chrome_settings_overrides".into(),
            json!({ "homepage": "newtab.html" }),
        );
        obj.insert("background".into(), json!({ "scripts": ["background.js"] }));
        obj.insert(
            "browser_specific_settings".into(),
            json!({
                "gecko": {
                    "id": "tty1@sregh.dev",
                    "strict_min_version": "142.0",
                    "data_collection_permissions": { "required": ["none"] },
                }
            }),
        );
        obj.insert(
            "icons".into(),
            json!({
                "16": "icons/icon-16.png",
                "32": "icons/icon-32.png",
                "48": "icons/icon-48.png",
                "96": "icons/favicon.svg",
                "128": "icons/icon-128.png",
            }),
        );
        obj.insert(
            "action".into(),
            json!({
                "default_title": "tty1",
                "default_icon": {
                    "16": "icons/icon-16.png",
                    "32": "icons/icon-32.png",
                    "48": "icons/favicon.svg",
                }
            }),
        );
    } else {
        obj.insert(
            "background".into(),
            json!({ "service_worker": "background.js" }),
        );
        obj.insert("minimum_chrome_version".into(), json!("120"));
        obj.insert("icons".into(), png_icons.clone());
        obj.insert(
            "action".into(),
            json!({ "default_title": "tty1", "default_icon": png_icons }),
        );
    }
    Ok(manifest)
}

/// Writes static extension assets derived from Rust (`newtab.html`,
/// `settings.html`, `bootstrap.js`, and Chrome/Firefox MV3 manifests) into `out_dir`.
pub fn export_extension(out_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    fs::write(
        out_dir.join("newtab.html"),
        render::render_extension_dashboard(),
    )?;
    fs::write(
        out_dir.join("settings.html"),
        render::render_extension_settings(),
    )?;
    fs::write(out_dir.join("bootstrap.js"), render::THEME_BOOTSTRAP)?;

    let version = env!("CARGO_PKG_VERSION");
    for (file, firefox) in [
        ("chrome.manifest.json", false),
        ("firefox.manifest.json", true),
    ] {
        let manifest = manifest_for(firefox, version)?;
        let json = serde_json::to_string_pretty(&manifest).map_err(io::Error::other)?;
        fs::write(out_dir.join(file), format!("{json}\n"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::DataSnapshot;
    use crate::render::{self, View};

    #[test]
    fn export_writes_extension_assets_without_inline_scripts_or_styles() {
        let dir = std::env::temp_dir().join(format!(
            "tty1-export-test-{}-{}",
            std::process::id(),
            crate::cache::unix_now()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        export_extension(&dir).expect("export succeeds");

        let newtab = std::fs::read_to_string(dir.join("newtab.html")).expect("newtab.html");
        let settings = std::fs::read_to_string(dir.join("settings.html")).expect("settings.html");
        let bootstrap = std::fs::read_to_string(dir.join("bootstrap.js")).expect("bootstrap.js");
        let chrome_raw =
            std::fs::read_to_string(dir.join("chrome.manifest.json")).expect("chrome manifest");
        let firefox_raw =
            std::fs::read_to_string(dir.join("firefox.manifest.json")).expect("firefox manifest");

        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(bootstrap, render::THEME_BOOTSTRAP);

        let chrome: Value = serde_json::from_str(&chrome_raw).expect("valid chrome manifest");
        let firefox: Value = serde_json::from_str(&firefox_raw).expect("valid firefox manifest");
        assert_eq!(chrome["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(chrome["description"], render::APP_DESCRIPTION);
        assert_eq!(chrome["homepage_url"], config::REPO_URL);
        assert_eq!(firefox["homepage_url"], config::REPO_URL);
        assert_eq!(
            chrome["host_permissions"],
            json!([format!("{}/*", config::EXTENSION_DEFAULT_SERVER)])
        );
        assert_eq!(chrome["chrome_url_overrides"]["newtab"], "newtab.html");
        assert!(chrome.get("chrome_settings_overrides").is_none());
        assert_eq!(chrome["background"]["service_worker"], "background.js");
        assert_eq!(chrome["minimum_chrome_version"], "120");
        assert_eq!(firefox["chrome_url_overrides"]["newtab"], "newtab.html");
        assert_eq!(
            firefox["chrome_settings_overrides"]["homepage"],
            "newtab.html"
        );
        assert_eq!(firefox["background"]["scripts"], json!(["background.js"]));
        assert_eq!(
            firefox["browser_specific_settings"]["gecko"]["id"],
            "tty1@sregh.dev"
        );
        assert_eq!(
            firefox["browser_specific_settings"]["gecko"]["strict_min_version"],
            "142.0"
        );
        assert!(manifest_for(false, "0.1.0-rc1").is_err());

        for (name, html) in [("newtab.html", &newtab), ("settings.html", &settings)] {
            assert!(
                !html.contains("<style>"),
                "{name} must have no inline style"
            );
            assert!(
                !html.contains("<script>"),
                "{name} must have no inline script"
            );
            assert!(
                html.contains(r#"<script src="bootstrap.js"></script>"#),
                "{name} loads external bootstrap.js"
            );
            assert!(
                html.contains(r#"<meta name="color-scheme" content="dark light">"#),
                "{name} declares color-scheme"
            );
            assert!(!html.contains("/sw.js"), "{name} has no service worker");
        }

        // Dashboard shell: external bundles, placeholder lists, settings.html link, default server.
        assert!(newtab.contains(r#"<link rel="stylesheet" href="newtab.css">"#));
        assert!(newtab.contains(r#"<script src="newtab.js"></script>"#));
        assert!(newtab.contains(r#"href="settings.html""#));
        assert!(!newtab.contains(r#"data-loaded="true""#));
        assert!(newtab.contains(r#"class="setup-notice""#));
        assert!(newtab.contains(config::EXTENSION_DEFAULT_SERVER));

        // Settings shell: external bundles, newtab.html back link, Data Source row.
        assert!(settings.contains(r#"<link rel="stylesheet" href="settings.css">"#));
        assert!(settings.contains(r#"<script src="settings.js"></script>"#));
        assert!(settings.contains(r#"href="newtab.html""#));
        assert!(settings.contains(r#"id="source-url""#));
        assert!(settings.contains(r#"id="source-status""#));
    }

    #[test]
    fn server_render_still_uses_inline_bundles_and_web_links() {
        let mut data = DataSnapshot::empty();
        crate::list_age::backfill(&mut data);
        let page = render::render_page(&data, &View::default());
        assert!(page.contains(r#"href="/settings""#));
        assert!(page.contains(render::THEME_BOOTSTRAP));
        assert!(page.contains(render::SW_REGISTER));
        assert!(!page.contains("setup-notice"));

        let settings = render::render_settings_page();
        assert!(settings.contains(r#"href="/""#));
        assert!(settings.contains(render::THEME_BOOTSTRAP));
        assert!(!settings.contains("source-url"));
    }
}
