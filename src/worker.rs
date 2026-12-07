use std::collections::hash_map::Entry;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::cache::{
    DataSnapshot, FragmentSnapshot, HtmlSnapshot, SharedData, SharedFragments, SharedHtml,
};
use crate::client::Client;
use crate::config;
use crate::providers::reddit::{RedditFeed, RedditFetch};
use crate::providers::reddit_auth::RedditSession;
use crate::providers::{FetchError, error_chain, github, hackernews, reddit};
use crate::render::View;
use crate::state::StateStore;

/// Each provider loop (HN, GitHub, Reddit) writes the shared snapshot. Each
/// holds this across load-merge-store-save so none overwrites another's update.
/// Held only for synchronous work, never across an await.
static SNAPSHOT_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// HN on its own loop: the API is fast and unlimited, so it refreshes far more
/// often than GitHub.
pub async fn run_hn_scraper(
    data: SharedData,
    html: SharedHtml,
    fragments: SharedFragments,
    client: Client,
    story_count: usize,
    store: StateStore,
) {
    let interval = Duration::from_secs(config::HN_SCRAPE_INTERVAL_SECS);
    wait_for_first_cycle("hn", data.load().hn_fetched, interval).await;
    loop {
        let fresh = hackernews::fetch_all_pages(&client, story_count).await;
        if publish_hn(&data, fresh, &store) {
            rebuild_snapshots(&data, &html, &fragments).await;
        }
        let sleep_dur = jittered_interval(interval, config::HN_SCRAPE_JITTER_SECS);
        tracing::debug!(sleep_secs = sleep_dur.as_secs(), "next hn scrape");
        tokio::time::sleep(sleep_dur).await;
    }
}

/// GitHub on its own, slower loop: Trending changes a few times a day and
/// GitHub blocks heavy scraping.
pub async fn run_github_scraper(
    data: SharedData,
    html: SharedHtml,
    fragments: SharedFragments,
    client: Client,
    store: StateStore,
) {
    let interval = Duration::from_secs(config::GITHUB_SCRAPE_INTERVAL_SECS);
    let slow_interval = Duration::from_secs(config::GITHUB_SLOW_PERIODS_INTERVAL_SECS);
    wait_for_first_cycle("github", data.load().gh_fetched, interval).await;
    loop {
        // The saved time survives restarts; a failed full cycle leaves it
        // unchanged, so the next cycle tries every period again.
        let full = due(data.load().gh_full_fetched, slow_interval, Utc::now());
        let periods = if full {
            config::GITHUB_PERIODS
        } else {
            config::GITHUB_FREQUENT_PERIODS
        };
        let fresh = github::fetch_all_trending(&client, periods).await;
        if publish_gh(&data, fresh, full, &store) {
            rebuild_snapshots(&data, &html, &fragments).await;
        }
        let sleep_dur = jittered_interval(interval, config::GITHUB_SCRAPE_JITTER_SECS);
        tracing::debug!(sleep_secs = sleep_dur.as_secs(), "next github scrape");
        tokio::time::sleep(sleep_dur).await;
    }
}

/// Reddit on its own, shorter cycle: each pass fetches a random subset, so a
/// shorter interval keeps every subreddit fresh while spreading the requests.
pub async fn run_reddit_scraper(
    data: SharedData,
    html: SharedHtml,
    fragments: SharedFragments,
    client: Client,
    store: StateStore,
) {
    let mut session = match store.load_reddit_session() {
        Some(persisted) => RedditSession::restore(persisted).unwrap_or_else(|| {
            tracing::info!("reddit: persisted session expired, starting fresh");
            RedditSession::new()
        }),
        None => RedditSession::new(),
    };
    let interval = Duration::from_secs(config::REDDIT_SCRAPE_INTERVAL_SECS);
    loop {
        if fetch_and_update_reddit(&data, &client, &mut session, &store).await {
            rebuild_snapshots(&data, &html, &fragments).await;
        }
        let sleep_dur = jittered_interval(interval, config::REDDIT_SCRAPE_JITTER_SECS);
        tracing::debug!(sleep_secs = sleep_dur.as_secs(), "next reddit scrape");
        tokio::time::sleep(sleep_dur).await;
    }
}

/// Data restored from disk is still fresh after a restart, so the first cycle
/// waits out the rest of its interval instead of fetching at once.
async fn wait_for_first_cycle(provider: &str, fetched: chrono::DateTime<Utc>, interval: Duration) {
    let wait = remaining(fetched, interval, Utc::now());
    if !wait.is_zero() {
        tracing::info!(
            provider,
            wait_secs = wait.as_secs(),
            "restored data is fresh, delaying first scrape"
        );
        tokio::time::sleep(wait).await;
    }
}

/// How much of `interval` is left since `since`. A time in the future (clock
/// moved back) counts as just now, so the wait never exceeds `interval`.
fn remaining(
    since: chrono::DateTime<Utc>,
    interval: Duration,
    now: chrono::DateTime<Utc>,
) -> Duration {
    let age = (now - since).to_std().unwrap_or(Duration::ZERO);
    interval.saturating_sub(age)
}

/// Whether `interval` has passed since `since`. A time in the future (the clock
/// moved back) counts as due, so a bad saved time cannot block a refresh.
fn due(since: chrono::DateTime<Utc>, interval: Duration, now: chrono::DateTime<Utc>) -> bool {
    since > now || remaining(since, interval, now).is_zero()
}

/// `interval` ± `jitter_secs`, uniform.
fn jittered_interval(interval: Duration, jitter_secs: u64) -> Duration {
    let jitter = Duration::from_secs(fastrand::u64(0..=jitter_secs * 2));
    interval - Duration::from_secs(jitter_secs) + jitter
}

/// Separate from scraper: re-renders the shell every minute so server-rendered
/// relative timestamps stay fresh for no-JS/first-paint clients. Fragments are
/// immutable per data version and are refreshed in the browser after insertion.
pub async fn run_html_refresher(data: SharedData, html: SharedHtml, interval: Duration) {
    loop {
        tokio::time::sleep(interval).await;
        if data.load().last_fetched.timestamp() > 0 {
            rebuild_shell(&data, &html).await;
        }
    }
}

/// Data changes rebuild both stores; fragments swap first so a poll that sees
/// the new shell version can already fetch matching fragments.
async fn rebuild_snapshots(data: &SharedData, html: &SharedHtml, fragments: &SharedFragments) {
    let snap = data.load_full();
    let check = snap.clone();
    let previous = fragments.load_full();
    let start = Instant::now();
    let built = tokio::task::spawn_blocking(move || {
        let fragments = FragmentSnapshot::update(&previous, &snap);
        let html = HtmlSnapshot::from_data(&snap, &View::default());
        (fragments, html)
    })
    .await;

    match built {
        Ok((fragments_snapshot, Some(html_snapshot))) => {
            tracing::debug!(
                elapsed_ms = start.elapsed().as_millis(),
                fragments = fragments_snapshot.fragments.len(),
                "html and fragments rendered"
            );
            let _write = SNAPSHOT_WRITE_LOCK
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !Arc::ptr_eq(&data.load_full(), &check) {
                tracing::debug!("snapshots superseded, keeping newer data");
                return;
            }
            fragments.store(Arc::new(fragments_snapshot));
            html.store(Arc::new(html_snapshot));
        }
        Ok((fragments_snapshot, None)) => {
            tracing::error!("failed to build HTML snapshot, keeping previous");
            let _write = SNAPSHOT_WRITE_LOCK
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if Arc::ptr_eq(&data.load_full(), &check) {
                fragments.store(Arc::new(fragments_snapshot));
            }
        }
        Err(e) => {
            tracing::error!(error = %e, "HTML rebuild task panicked, keeping previous");
        }
    }
}

/// Time-only refresh: fragments are immutable per data version, so only the
/// shell needs new relative timestamps.
async fn rebuild_shell(data: &SharedData, html: &SharedHtml) {
    let snap = data.load_full();
    let check = snap.clone();
    let start = Instant::now();
    // spawn_blocking: Maud rendering is CPU-bound and would block the async runtime.
    match tokio::task::spawn_blocking(move || HtmlSnapshot::from_data(&snap, &View::default()))
        .await
    {
        Ok(Some(new_html)) => {
            tracing::debug!(elapsed_ms = start.elapsed().as_millis(), "html rendered");
            let _write = SNAPSHOT_WRITE_LOCK
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if Arc::ptr_eq(&data.load_full(), &check) {
                html.store(Arc::new(new_html));
            }
        }
        Ok(None) => tracing::error!("failed to build HTML snapshot, keeping previous"),
        Err(e) => tracing::error!(error = %e, "HTML rebuild task panicked, keeping previous"),
    }
}

/// Take fresh data where the fetch succeeded, keep the previous snapshot's value
/// where it failed. An empty `Ok` is real data and is accepted: only an error
/// falls back. The merged map holds exactly the keys of `fresh`, so a key
/// removed from config drops its retained data.
///
/// Returns the merged map and the number of keys that came back fresh.
fn merge_keyed<K, V>(
    fresh: std::collections::HashMap<K, Result<Vec<V>, FetchError>>,
    current: &std::collections::HashMap<K, Vec<V>>,
    label: &str,
) -> (std::collections::HashMap<K, Vec<V>>, usize)
where
    K: std::hash::Hash + Eq + Clone + std::fmt::Debug,
    V: Clone,
{
    let mut merged = std::collections::HashMap::with_capacity(fresh.len());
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

/// Strictly increasing, so two publishes in one wall-clock second still get
/// distinct versions and ETags.
fn next_fetched(current: chrono::DateTime<Utc>) -> chrono::DateTime<Utc> {
    let now = Utc::now();
    if now.timestamp() > current.timestamp() {
        now
    } else {
        current + chrono::TimeDelta::seconds(1)
    }
}

fn publish_hn(data: &SharedData, fresh: hackernews::HnFetch, store: &StateStore) -> bool {
    let _write = SNAPSHOT_WRITE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let current = data.load();
    let (hn_pages, hn_ok) = merge_keyed(fresh, &current.hn_pages, "hn");

    if !hn_pages.is_empty() && hn_ok == 0 {
        tracing::error!(provider = "hn", keys = hn_pages.len(), "every key failed");
        return false;
    }

    tracing::info!(
        hn_fresh = hn_ok,
        hn_stale = hn_pages.len() - hn_ok,
        "hn cache updated"
    );
    let last_fetched = next_fetched(current.last_fetched);

    let next = Arc::new(DataSnapshot {
        hn_pages,
        gh_trending: current.gh_trending.clone(),
        reddit_feed: current.reddit_feed.clone(),
        hn_fetched: last_fetched,
        gh_fetched: current.gh_fetched,
        reddit_fetched: current.reddit_fetched,
        gh_full_fetched: current.gh_full_fetched,
        last_fetched,
    });
    data.store(next.clone());
    store.save_feed(&next);
    hn_ok > 0
}

/// `full` means this cycle fetched every period, which restarts the slow-period timer.
fn publish_gh(data: &SharedData, fresh: github::GhFetch, full: bool, store: &StateStore) -> bool {
    let _write = SNAPSHOT_WRITE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let current = data.load();
    let (gh_trending, gh_ok) = merge_github(fresh, &current.gh_trending);

    if !gh_trending.is_empty() && gh_ok == 0 {
        tracing::error!(
            provider = "github",
            keys = gh_trending.len(),
            "every key failed"
        );
        return false;
    }

    tracing::info!(
        gh_fresh = gh_ok,
        gh_stale = gh_trending.len() - gh_ok,
        "github cache updated"
    );
    let last_fetched = next_fetched(current.last_fetched);

    let next = Arc::new(DataSnapshot {
        hn_pages: current.hn_pages.clone(),
        gh_trending,
        reddit_feed: current.reddit_feed.clone(),
        hn_fetched: current.hn_fetched,
        gh_fetched: last_fetched,
        reddit_fetched: current.reddit_fetched,
        gh_full_fetched: if full {
            last_fetched
        } else {
            current.gh_full_fetched
        },
        last_fetched,
    });
    data.store(next.clone());
    store.save_feed(&next);
    gh_ok > 0
}

async fn fetch_and_update_reddit(
    data: &SharedData,
    client: &Client,
    session: &mut RedditSession,
    store: &StateStore,
) -> bool {
    let start = Instant::now();

    let subreddits = reddit::plan_cycle(&data.load().reddit_feed, &mut fastrand::Rng::new());
    let fresh = reddit::fetch_reddit_feed(client, session, &subreddits).await;
    let requested = fresh.len();

    let _write = SNAPSHOT_WRITE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let current = data.load();

    let (reddit_feed, reddit_ok) =
        merge_reddit(fresh, &current.reddit_feed, config::REDDIT_SUBREDDITS);

    if requested > 0 && reddit_ok == 0 {
        tracing::error!(provider = "reddit", keys = requested, "every key failed");
    }

    tracing::info!(
        reddit_fresh = reddit_ok,
        reddit_failed = requested - reddit_ok,
        reddit_skipped = config::REDDIT_SUBREDDITS.len() - requested,
        elapsed_secs = start.elapsed().as_secs(),
        "reddit cache updated"
    );

    if reddit_ok == 0 {
        drop(_write);
        store.save_reddit_session(session);
        return false;
    }
    let last_fetched = next_fetched(current.last_fetched);

    let next = Arc::new(DataSnapshot {
        hn_pages: current.hn_pages.clone(),
        gh_trending: current.gh_trending.clone(),
        reddit_feed,
        hn_fetched: current.hn_fetched,
        gh_fetched: current.gh_fetched,
        reddit_fetched: last_fetched,
        gh_full_fetched: current.gh_full_fetched,
        last_fetched,
    });
    data.store(next.clone());
    store.save_feed(&next);
    drop(_write);
    store.save_reddit_session(session);
    true
}

/// `merge_keyed` over the fetched subreddits, then every configured subreddit
/// this cycle skipped keeps its previous posts. Unconfigured keys drop. The
/// "all" view is rebuilt last so it draws on retained data too.
/// Like `merge_keyed`, but a configured list skipped this cycle (a slow
/// period) keeps its previous repos instead of being dropped.
fn merge_github(
    fresh: github::GhFetch,
    current: &std::collections::HashMap<(String, String), Vec<github::TrendingRepo>>,
) -> (
    std::collections::HashMap<(String, String), Vec<github::TrendingRepo>>,
    usize,
) {
    let (mut merged, fresh_count) = merge_keyed(fresh, current, "github");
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

fn merge_reddit(
    fresh: RedditFetch,
    current: &RedditFeed,
    configured: &[&str],
) -> (RedditFeed, usize) {
    let (mut merged, fresh_count) = merge_keyed(fresh, current, "reddit");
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
    use std::collections::HashMap;

    fn current() -> HashMap<&'static str, Vec<u8>> {
        HashMap::from([("a", vec![1, 2]), ("b", vec![3])])
    }

    #[test]
    fn publish_versions_are_strictly_increasing() {
        let now = Utc::now();
        let next = next_fetched(now);

        assert!(next.timestamp() > now.timestamp());
        assert!(next_fetched(next).timestamp() > next.timestamp());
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

    fn at(seconds: i64) -> chrono::DateTime<Utc> {
        chrono::DateTime::from_timestamp(seconds, 0).unwrap()
    }

    #[test]
    fn remaining_waits_out_the_rest_of_the_interval() {
        let interval = Duration::from_secs(600);
        assert_eq!(
            remaining(at(1_000), interval, at(1_200)),
            Duration::from_secs(400)
        );
    }

    #[test]
    fn remaining_is_zero_once_the_interval_passed() {
        let interval = Duration::from_secs(600);
        assert!(remaining(at(1_000), interval, at(1_600)).is_zero());
        assert!(remaining(at(0), interval, at(1_000_000)).is_zero());
    }

    #[test]
    fn remaining_never_exceeds_the_interval_when_the_clock_moved_back() {
        let interval = Duration::from_secs(600);
        assert_eq!(remaining(at(5_000), interval, at(1_000)), interval);
    }

    #[test]
    fn due_treats_a_future_time_as_due() {
        let interval = Duration::from_secs(600);
        assert!(due(at(5_000), interval, at(1_000)));
        assert!(!due(at(1_000), interval, at(1_200)));
        assert!(due(at(1_000), interval, at(1_600)));
    }

    #[test]
    fn removed_key_disappears() {
        let fresh = HashMap::from([("a", Ok(vec![9]))]);
        let (merged, _) = merge_keyed(fresh, &current(), "t");
        assert!(!merged.contains_key("b"));
    }
}
