mod dashboard;
mod items;
mod settings;
mod shell;
mod utils;

pub use dashboard::{
    View, lang_display, render_extension_dashboard, render_page, valid_hn, valid_lang,
    valid_period, valid_sub,
};
pub use items::{
    render_gh_custom_fragment, render_gh_fragment, render_hn_fragment,
    render_reddit_custom_fragment, render_reddit_fragment,
};
pub use settings::{render_extension_settings, render_settings_page};
pub use shell::{APP_DESCRIPTION, SW_REGISTER, THEME_BOOTSTRAP, render_loading_page};
pub use utils::format_time_ago;

// Built by `build.rs` with Bun; `csp` hashes the exact text of every inline
// <script>.
pub const DASHBOARD_JS: &str = include_str!(concat!(env!("OUT_DIR"), "/dashboard.bundle.js"));
pub const SETTINGS_JS: &str = include_str!(concat!(env!("OUT_DIR"), "/settings.bundle.js"));
pub const DASHBOARD_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/dashboard.bundle.css"));
pub const SETTINGS_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/settings.bundle.css"));
