use std::time::{SystemTime, UNIX_EPOCH};

use maud::Html;

pub const SEP: Html = Html::from_already_escaped_const("\u{00b7}");

pub fn fmt_num(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(c);
    }
    result
}

/// A count in at most four digits for narrow screens: 914, 5.3k, 62.6k, 1.3m.
pub fn fmt_short(n: u64) -> String {
    let (tenths, suffix) = match n {
        0..1_000 => return n.to_string(),
        // 999,950 and up would round to "1000.0k".
        1_000..999_950 => ((n + 50) / 100, "k"),
        _ => ((n + 50_000) / 100_000, "m"),
    };
    match tenths % 10 {
        0 => format!("{}{suffix}", tenths / 10),
        digit => format!("{}.{digit}{suffix}", tenths / 10),
    }
}

// Mirrored in src/static/js/common.ts; keep both in sync.
const TIME_UNITS: &[(u64, &str)] = &[
    (31536000, "y"),
    (2592000, "mo"),
    (604800, "w"),
    (86400, "d"),
    (3600, "h"),
    (60, "m"),
];

pub fn format_time_ago(unix_time: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format_time_ago_at(unix_time, now)
}

pub fn format_time_ago_at(unix_time: u64, now: u64) -> String {
    let elapsed = now.saturating_sub(unix_time);

    for &(secs, suffix) in TIME_UNITS {
        let count = elapsed / secs;
        if count > 0 {
            return format!("{count}{suffix}");
        }
    }
    "0m".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_counts() {
        for (n, short) in [
            (0, "0"),
            (914, "914"),
            (999, "999"),
            (1_000, "1k"),
            (5_277, "5.3k"),
            (62_646, "62.6k"),
            (999_949, "999.9k"),
            (999_950, "1m"),
            (1_250_000, "1.3m"),
        ] {
            assert_eq!(fmt_short(n), short, "{n}");
        }
    }
}
