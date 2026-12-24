use maud::{Html, html};

use super::utils::SEP;
use crate::config;

/// Shared page and extension description.
pub const APP_DESCRIPTION: &str = "Tech news dashboard · HN, GitHub Trending, Reddit";

/// Runs before first paint to avoid a flash of the wrong theme.
pub const THEME_BOOTSTRAP: &str = "document.documentElement.className='js';try{var t=JSON.parse(localStorage.getItem('tty1')||'{}').theme||(matchMedia('(prefers-color-scheme:light)').matches?'light':'dark');document.documentElement.dataset.theme=t;var m=document.querySelector('meta[name=theme-color]');if(m)m.setAttribute('content',t==='light'?'#f5f5f5':'#0a0a0a')}catch(e){}";

pub const SW_REGISTER: &str =
    "if('serviceWorker' in navigator){navigator.serviceWorker.register('/sw.js')}";

pub fn page_shell(page_css: &'static str, content: Html) -> Html {
    html! {
        (maud::DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="theme-color" content="#0a0a0a";
                meta name="description" content=(APP_DESCRIPTION);
                meta name="apple-mobile-web-app-capable" content="yes";
                meta name="apple-mobile-web-app-status-bar-style" content="black-translucent";
                title { (config::PAGE_TITLE) }
                link rel="icon" type="image/svg+xml" href="/favicon.svg";
                link rel="apple-touch-icon" sizes="180x180" href="/apple-touch-icon.png";
                link rel="manifest" href="/manifest.json";
                script { (Html::from_already_escaped_const(THEME_BOOTSTRAP)) }
                style { (Html::from_already_escaped_const(page_css)) }
            }
            body {
                a.skip-link href="#main-content" { "Skip to content" }
                (content)
                script { (Html::from_already_escaped_const(SW_REGISTER)) }
            }
        }
    }
}

/// Extension page shell: external stylesheet and blocking `bootstrap.js`, no
/// inline scripts/styles (MV3 CSP), and no service worker registration.
pub fn extension_page_shell(css_href: &str, content: Html) -> Html {
    html! {
        (maud::DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="dark light";
                meta name="theme-color" content="#0a0a0a";
                meta name="description" content=(APP_DESCRIPTION);
                title { (config::PAGE_TITLE) }
                link rel="icon" type="image/svg+xml" href="favicon.svg";
                link rel="stylesheet" href=(css_href);
                script src="bootstrap.js" {}
            }
            body {
                a.skip-link href="#main-content" { "Skip to content" }
                (content)
            }
        }
    }
}

pub fn render_loading_page() -> String {
    page_shell(
        super::DASHBOARD_CSS,
        html! {
            .loading {
                .loading-spinner {}
                .loading-text { "fetching sources" }
                .loading-sources {
                    span { "hacker news" }
                    span.loading-sep { (SEP) }
                    span { "github" }
                    span.loading-sep { (SEP) }
                    span { "reddit" }
                }
            }
        },
    )
    .into_string()
}
