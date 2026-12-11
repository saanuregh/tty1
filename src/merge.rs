//! Merging a fetch into the previous snapshot: fresh data per key where the
//! fetch succeeded, the previous value where it failed or was skipped.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use crate::config;
use crate::providers::reddit::{RedditFeed, RedditFetch};
use crate::providers::{FetchError, error_chain, github, reddit};

/// Fresh data where the fetch succeeded, the previous value where it errored.
/// An empty `Ok` is real data. The result holds exactly the keys of `fresh`,
/// so a key removed from config drops its data.
///
/// Returns the merged map and the number of fresh keys.
pub fn merge_keyed<K, V>(
    fresh: HashMap<K, Result<Vec<V>, FetchError>>,
    current: &HashMap<K, Vec<V>>,
    label: &str,
) -> (HashMap<K, Vec<V>>, usize)
where
    K: std::hash::Hash + Eq + Clone + std::fmt::Debug,
    V: Clone,
{
    let mut merged = HashMap::with_capacity(fresh.len());
    let mut fresh_count = 0;

    for (key, result) in fresh {
        match result {
            Ok(items) => {
                fresh_count += 1;
                merged.insert(key, items);
            }
            Err(e) => {
                let retained = current.get(&key).cloned().unwrap_or_default();
                tracing::warn!(
                    provider = label,
                    key = ?key,
                    error = %error_chain(&e),
                    retained = retained.len(),
                    "fetch failed, keeping previous"
                );
                merged.insert(key, retained);
            }
        }
    }

    (merged, fresh_count)
}

/// Fragment keys of the lists this fetch updated.
pub fn ok_keys<K, V>(
    fresh: &HashMap<K, Result<V, FetchError>>,
    fragment_key: impl Fn(&K) -> String,
) -> Vec<String> {
    fresh
        .iter()
        .filter(|(_, result)| result.is_ok())
        .map(|(key, _)| fragment_key(key))
        .collect()
}

/// Like `merge_keyed`, but a configured list skipped this cycle (a slow
/// period) keeps its previous repos instead of being dropped.
pub fn merge_github(
    fresh: github::GhFetch,
    current: &HashMap<(String, String), Vec<github::TrendingRepo>>,
) -> (HashMap<(String, String), Vec<github::TrendingRepo>>, usize) {
    let (mut merged, fresh_count) = merge_keyed(fresh, current, "github");
    let expected = (config::GITHUB_LANGUAGES.len() + 1) * config::GITHUB_PERIODS.len();
    merged.reserve(expected.saturating_sub(merged.len()));
    let languages = std::iter::once(config::FILTER_ALL)
        .chain(config::GITHUB_LANGUAGES.iter().map(|&(name, _)| name));
    for language in languages {
        for &period in config::GITHUB_PERIODS {
            let key = (period.to_string(), language.to_string());
            if let Entry::Vacant(slot) = merged.entry(key) {
                let previous = current.get(slot.key()).cloned().unwrap_or_default();
                slot.insert(previous);
            }
        }
    }
    (merged, fresh_count)
}

/// `merge_keyed`, plus previous posts for configured subreddits skipped this
/// cycle. Unconfigured keys drop. The "all" view is rebuilt last so it uses
/// retained data too.
pub fn merge_reddit(
    fresh: RedditFetch,
    current: &RedditFeed,
    configured: &[&str],
) -> (RedditFeed, usize) {
    let (mut merged, fresh_count) = merge_keyed(fresh, current, "reddit");
    merged.reserve((configured.len() + 1).saturating_sub(merged.len()));
    for sub in configured {
        if let Entry::Vacant(slot) = merged.entry(sub.to_lowercase()) {
            let previous = current.get(slot.key()).cloned().unwrap_or_default();
            slot.insert(previous);
        }
    }
    let all = reddit::build_all_view(&merged);
    merged.insert(config::FILTER_ALL.to_string(), all);
    (merged, fresh_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current() -> HashMap<&'static str, Vec<u8>> {
        HashMap::from([("a", vec![1, 2]), ("b", vec![3])])
    }

    #[test]
    fn fresh_data_wins() {
        let fresh = HashMap::from([("a", Ok(vec![9]))]);
        let (merged, ok) = merge_keyed(fresh, &current(), "t");
        assert_eq!(merged["a"], vec![9]);
        assert_eq!(ok, 1);
    }

    #[test]
    fn empty_ok_is_accepted() {
        let fresh = HashMap::from([("a", Ok(Vec::new()))]);
        let (merged, ok) = merge_keyed(fresh, &current(), "t");
        assert!(merged["a"].is_empty());
        assert_eq!(ok, 1);
    }

    #[test]
    fn error_keeps_previous() {
        let fresh = HashMap::from([("a", Err(FetchError::EmptyPage))]);
        let (merged, ok) = merge_keyed(fresh, &current(), "t");
        assert_eq!(merged["a"], vec![1, 2]);
        assert_eq!(ok, 0);
    }

    #[test]
    fn error_on_unknown_key_yields_empty() {
        let fresh = HashMap::from([("z", Err(FetchError::EmptyPage))]);
        let (merged, _) = merge_keyed(fresh, &current(), "t");
        assert!(merged["z"].is_empty());
    }

    fn posts(subreddit: &str, score: i64) -> Vec<reddit::RedditPost> {
        vec![reddit::RedditPost {
            title: "t".into(),
            url: String::new(),
            permalink: String::new(),
            subreddit: subreddit.into(),
            score,
            author: "a".into(),
            created_at: 0.0,
            comment_count: 0,
            domain: String::new(),
            is_self: false,
            stickied: false,
        }]
    }

    fn previous_feed() -> RedditFeed {
        RedditFeed::from([
            ("rust".to_string(), posts("rust", 1)),
            ("zig".to_string(), posts("zig", 2)),
            ("removed".to_string(), posts("removed", 3)),
            ("all".to_string(), posts("stale", 9999)),
        ])
    }

    #[test]
    fn reddit_merge_keeps_skipped_keys() {
        let fresh = RedditFetch::from([("rust".to_string(), Ok(posts("rust", 10)))]);
        let (merged, ok) = merge_reddit(fresh, &previous_feed(), &["rust", "zig", "go"]);
        assert_eq!(ok, 1);
        assert_eq!(merged["rust"][0].score, 10);
        assert_eq!(
            merged["zig"][0].score, 2,
            "skipped key keeps previous posts"
        );
        assert!(
            merged["go"].is_empty(),
            "never-fetched key is present and empty"
        );
    }

    #[test]
    fn reddit_merge_drops_unconfigured() {
        let fresh = RedditFetch::new();
        let (merged, _) = merge_reddit(fresh, &previous_feed(), &["rust"]);
        assert!(!merged.contains_key("removed"));
        assert!(!merged.contains_key("zig"));
    }

    #[test]
    fn reddit_merge_rebuilds_all_view() {
        let fresh = RedditFetch::from([("rust".to_string(), Ok(posts("rust", 10)))]);
        let (merged, _) = merge_reddit(fresh, &previous_feed(), &["rust", "zig"]);
        let scores: Vec<i64> = merged["all"].iter().map(|p| p.score).collect();
        assert_eq!(scores, vec![10, 2]);
    }

    fn repos(name: &str) -> Vec<github::TrendingRepo> {
        vec![github::TrendingRepo {
            author: "a".into(),
            name: name.into(),
            url: String::new(),
            description: String::new(),
            language: None,
            language_color: None,
            stars: 1,
            forks: 0,
            period_stars: String::new(),
        }]
    }

    fn gh_key(period: &str, language: &str) -> (String, String) {
        (period.to_string(), language.to_string())
    }

    #[test]
    fn github_merge_keeps_skipped_periods() {
        let previous = HashMap::from([
            (gh_key("daily", "Rust"), repos("old-daily")),
            (gh_key("weekly", "Rust"), repos("old-weekly")),
            (gh_key("weekly", "Removed"), repos("gone")),
        ]);
        let fresh = github::GhFetch::from([(gh_key("daily", "Rust"), Ok(repos("new-daily")))]);
        let (merged, ok) = merge_github(fresh, &previous);
        assert_eq!(ok, 1);
        assert_eq!(merged[&gh_key("daily", "Rust")][0].name, "new-daily");
        assert_eq!(
            merged[&gh_key("weekly", "Rust")][0].name,
            "old-weekly",
            "skipped period keeps previous repos"
        );
        assert!(merged[&gh_key("monthly", "Rust")].is_empty());
        assert!(!merged.contains_key(&gh_key("weekly", "Removed")));
    }

    #[test]
    fn removed_key_disappears() {
        let fresh = HashMap::from([("a", Ok(vec![9]))]);
        let (merged, _) = merge_keyed(fresh, &current(), "t");
        assert!(!merged.contains_key("b"));
    }
}
