use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::cache::unix_now;
use crate::cache::{
    DataSnapshot, FragmentSnapshot, HtmlSnapshot, Provider, SharedData, SharedFragments,
    SharedHtml, gh_key, hn_key, reddit_key,
};
use crate::client::Client;
use crate::config;
use crate::list_age;
use crate::merge::{merge_github, merge_keyed, merge_reddit, ok_keys};
use crate::providers::reddit_auth::RedditSession;
use crate::providers::{github, hackernews, reddit};
use crate::render::View;
use crate::state::StateStore;

/// Each provider loop holds this across load-merge-store-save so none
/// overwrites another's update. Never held across an await.
static SNAPSHOT_WRITE_LOCK: Mutex<()> = Mutex::new(());

fn lock_writes() -> std::sync::MutexGuard<'static, ()> {
    SNAPSHOT_WRITE_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// HN's API is fast and unlimited, so it refreshes far more often than GitHub.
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

/// Slow loop: Trending changes a few times a day and GitHub blocks heavy
/// scraping.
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
        // A failed full cycle leaves the saved time unchanged, so the next
        // cycle retries every period.
        let full = due(data.load().gh_full_fetched, slow_interval, unix_now());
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

/// Each pass fetches a random subset, so a short interval keeps every
/// subreddit fresh while spreading the requests.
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
    wait_for_first_cycle("reddit", data.load().reddit_fetched, interval).await;
    loop {
        if fetch_and_update_reddit(&data, &client, &mut session, &store).await {
            rebuild_snapshots(&data, &html, &fragments).await;
        }
        let sleep_dur = jittered_interval(interval, config::REDDIT_SCRAPE_JITTER_SECS);
        tracing::debug!(sleep_secs = sleep_dur.as_secs(), "next reddit scrape");
        tokio::time::sleep(sleep_dur).await;
    }
}

/// Restored data is still fresh, so the first cycle waits out the rest of its
/// interval.
async fn wait_for_first_cycle(provider: &str, fetched: i64, interval: Duration) {
    let now = unix_now();
    if due(fetched, interval, now) {
        return;
    }
    let wait = remaining(fetched, interval, now);
    if !wait.is_zero() {
        tracing::info!(
            provider,
            wait_secs = wait.as_secs(),
            "restored data is fresh, delaying first scrape"
        );
        tokio::time::sleep(wait).await;
    }
}

/// Time left of `interval` since `since`. A future time (clock moved back)
/// counts as now, so the wait never exceeds `interval`.
fn remaining(since: i64, interval: Duration, now: i64) -> Duration {
    let age = Duration::from_secs(u64::try_from(now.saturating_sub(since)).unwrap_or(0));
    interval.saturating_sub(age)
}

/// A future `since` (clock moved back) counts as due, so a bad saved time
/// cannot block a refresh.
fn due(since: i64, interval: Duration, now: i64) -> bool {
    since > now || remaining(since, interval, now).is_zero()
}

/// `interval` ± `jitter_secs`, uniform.
fn jittered_interval(interval: Duration, jitter_secs: u64) -> Duration {
    let jitter = Duration::from_secs(fastrand::u64(0..=jitter_secs * 2));
    interval.saturating_sub(Duration::from_secs(jitter_secs)) + jitter
}

/// Re-renders the shell every minute so server-rendered relative times stay
/// fresh for no-JS and first-paint clients. Fragments are immutable per data
/// version; the browser refreshes their times.
pub async fn run_html_refresher(
    data: SharedData,
    html: SharedHtml,
    fragments: SharedFragments,
    interval: Duration,
) {
    loop {
        tokio::time::sleep(interval).await;
        if data.load().last_fetched > 0 {
            rebuild_shell(&data, &html, &fragments).await;
        }
    }
}

/// Fragments swap before the shell, so a poll that sees the new shell version
/// can already fetch matching fragments.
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
            let _write = lock_writes();
            if !Arc::ptr_eq(&data.load_full(), &check) {
                tracing::debug!("snapshots superseded, keeping newer data");
                return;
            }
            fragments.store(Arc::new(fragments_snapshot));
            html.store(Arc::new(html_snapshot));
        }
        Ok((fragments_snapshot, None)) => {
            tracing::error!("failed to build HTML snapshot, keeping previous");
            let _write = lock_writes();
            if Arc::ptr_eq(&data.load_full(), &check) {
                fragments.store(Arc::new(fragments_snapshot));
            }
        }
        Err(e) => {
            tracing::error!(error = %e, "HTML rebuild task panicked, keeping previous");
        }
    }
}

/// Fragments are immutable per data version, so only the shell needs new
/// relative times. Never stores a shell ahead of the fragment store.
async fn rebuild_shell(data: &SharedData, html: &SharedHtml, fragments: &SharedFragments) {
    let snap = data.load_full();
    let check = snap.clone();
    let start = Instant::now();
    // Maud rendering is CPU-bound and would block the async runtime.
    match tokio::task::spawn_blocking(move || HtmlSnapshot::from_data(&snap, &View::default()))
        .await
    {
        Ok(Some(new_html)) => {
            tracing::debug!(elapsed_ms = start.elapsed().as_millis(), "html rendered");
            let _write = lock_writes();
            let current_fragments = fragments.load();
            let fragments_ready = Provider::ALL
                .iter()
                .all(|&p| current_fragments.version(p) == p.version(&check));
            if Arc::ptr_eq(&data.load_full(), &check) && fragments_ready {
                html.store(Arc::new(new_html));
            }
        }
        Ok(None) => tracing::error!("failed to build HTML snapshot, keeping previous"),
        Err(e) => tracing::error!(error = %e, "HTML rebuild task panicked, keeping previous"),
    }
}

/// Strictly increasing, so two publishes in one wall-clock second still get
/// distinct versions and ETags.
fn next_fetched(current: i64) -> i64 {
    let now = unix_now();
    if now > current {
        now
    } else {
        current.saturating_add(1)
    }
}

fn commit_snapshot(
    data: &SharedData,
    next: Arc<DataSnapshot>,
    store: &StateStore,
    provider: Provider,
) {
    data.store(next.clone());
    warn_stale(&next, provider);
    store.save_feed(next);
}

fn publish_hn(data: &SharedData, fresh: hackernews::HnFetch, store: &StateStore) -> bool {
    let _write = lock_writes();
    let current = data.load();
    let fresh_lists = ok_keys(&fresh, |page| hn_key(page));
    let (hn_pages, hn_ok) = merge_keyed(fresh, &current.hn_pages, "hn");

    if hn_ok == 0 {
        if !hn_pages.is_empty() {
            tracing::error!(provider = "hn", keys = hn_pages.len(), "every key failed");
        }
        return false;
    }

    tracing::info!(
        hn_fresh = hn_ok,
        hn_stale = hn_pages.len() - hn_ok,
        "hn cache updated"
    );
    let last_fetched = next_fetched(current.last_fetched);

    let next = Arc::new(DataSnapshot {
        hn_pages: Arc::new(hn_pages),
        gh_trending: current.gh_trending.clone(),
        reddit_feed: current.reddit_feed.clone(),
        hn_fetched: last_fetched,
        gh_fetched: current.gh_fetched,
        reddit_fetched: current.reddit_fetched,
        gh_full_fetched: current.gh_full_fetched,
        last_fetched,
        list_fetched: list_age::stamp(&current.list_fetched, fresh_lists, last_fetched, false),
    });
    commit_snapshot(data, next, store, Provider::Hn);
    true
}

/// `full` means this cycle fetched every period, which restarts the slow-period timer.
fn publish_gh(data: &SharedData, fresh: github::GhFetch, full: bool, store: &StateStore) -> bool {
    let _write = lock_writes();
    let current = data.load();
    let fresh_lists = ok_keys(&fresh, |(period, language)| gh_key(period, language));
    let (gh_trending, gh_ok) = merge_github(fresh, &current.gh_trending);

    if gh_ok == 0 {
        if !gh_trending.is_empty() {
            tracing::error!(
                provider = "github",
                keys = gh_trending.len(),
                "every key failed"
            );
        }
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
        gh_trending: Arc::new(gh_trending),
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
        list_fetched: list_age::stamp(&current.list_fetched, fresh_lists, last_fetched, false),
    });
    commit_snapshot(data, next, store, Provider::Gh);
    true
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
    let updated = publish_reddit(data, fresh, start.elapsed(), store);
    store.save_reddit_session(session);
    updated
}

fn publish_reddit(
    data: &SharedData,
    fresh: reddit::RedditFetch,
    elapsed: Duration,
    store: &StateStore,
) -> bool {
    let requested = fresh.len();
    let _write = lock_writes();
    let current = data.load();
    let fresh_lists = ok_keys(&fresh, |sub: &String| reddit_key(sub));

    let (reddit_feed, reddit_ok) =
        merge_reddit(fresh, &current.reddit_feed, config::REDDIT_SUBREDDITS);

    if requested > 0 && reddit_ok == 0 {
        tracing::error!(provider = "reddit", keys = requested, "every key failed");
    }

    tracing::info!(
        reddit_fresh = reddit_ok,
        reddit_failed = requested - reddit_ok,
        reddit_skipped = config::REDDIT_SUBREDDITS.len() - requested,
        elapsed_secs = elapsed.as_secs(),
        "reddit cache updated"
    );

    if reddit_ok == 0 {
        return false;
    }
    let last_fetched = next_fetched(current.last_fetched);

    let next = Arc::new(DataSnapshot {
        hn_pages: current.hn_pages.clone(),
        gh_trending: current.gh_trending.clone(),
        reddit_feed: Arc::new(reddit_feed),
        hn_fetched: current.hn_fetched,
        gh_fetched: current.gh_fetched,
        reddit_fetched: last_fetched,
        gh_full_fetched: current.gh_full_fetched,
        last_fetched,
        list_fetched: list_age::stamp(&current.list_fetched, fresh_lists, last_fetched, true),
    });
    commit_snapshot(data, next, store, Provider::Reddit);
    true
}

/// Logs a provider's stale lists after its publish, so a list that keeps
/// failing or being skipped shows in the logs, not only as a badge.
fn warn_stale(data: &DataSnapshot, provider: Provider) {
    let now = unix_now();
    let stale: Vec<&str> = list_age::fetched_list_keys()
        .iter()
        .map(String::as_str)
        .filter(|key| provider.owns_key(key) && list_age::list_age(data, key).is_stale(now))
        .collect();
    if !stale.is_empty() {
        tracing::warn!(provider = provider.slug(), lists = ?stale, "stale lists");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn publish_stamps_only_lists_that_updated() {
        let dir = std::env::temp_dir().join(format!("tty1-worker-{}", fastrand::u64(..)));
        std::fs::create_dir_all(&dir).unwrap();
        let store = StateStore::new(dir.clone());
        let mut start = DataSnapshot::empty();
        let old = 1_000;
        start.list_fetched = HashMap::from([
            (crate::cache::gh_key("daily", "go"), old),
            (crate::cache::gh_key("weekly", "rust"), old),
        ]);
        let data: SharedData = Arc::new(arc_swap::ArcSwap::from_pointee(start));

        let fresh = github::GhFetch::from([
            (("daily".to_string(), "Rust".to_string()), Ok(Vec::new())),
            (
                ("daily".to_string(), "Go".to_string()),
                Err(crate::providers::FetchError::EmptyPage),
            ),
        ]);
        assert!(publish_gh(&data, fresh, false, &store));

        let snapshot = data.load();
        assert_eq!(
            snapshot.list_fetched[&crate::cache::gh_key("daily", "rust")],
            snapshot.gh_fetched
        );
        assert_eq!(
            snapshot.list_fetched[&crate::cache::gh_key("daily", "go")],
            old
        );
        assert_eq!(
            snapshot.list_fetched[&crate::cache::gh_key("weekly", "rust")],
            old
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn publish_versions_are_strictly_increasing() {
        let now = unix_now();
        let next = next_fetched(now);

        assert!(next > now);
        assert!(next_fetched(next) > next);
    }

    #[test]
    fn remaining_waits_out_the_rest_of_the_interval() {
        let interval = Duration::from_secs(600);
        assert_eq!(remaining(1_000, interval, 1_200), Duration::from_secs(400));
    }

    #[test]
    fn remaining_is_zero_once_the_interval_passed() {
        let interval = Duration::from_secs(600);
        assert!(remaining(1_000, interval, 1_600).is_zero());
        assert!(remaining(0, interval, 1_000_000).is_zero());
    }

    #[test]
    fn remaining_never_exceeds_the_interval_when_the_clock_moved_back() {
        let interval = Duration::from_secs(600);
        assert_eq!(remaining(5_000, interval, 1_000), interval);
    }

    #[test]
    fn due_treats_a_future_time_as_due() {
        let interval = Duration::from_secs(600);
        assert!(due(5_000, interval, 1_000));
        assert!(!due(1_000, interval, 1_200));
        assert!(due(1_000, interval, 1_600));
    }

    #[test]
    fn extreme_saved_times_do_not_overflow() {
        let interval = Duration::from_secs(600);
        assert!(remaining(i64::MIN, interval, 1_000).is_zero());
        assert_eq!(remaining(i64::MAX, interval, -1_000), interval);
        assert_eq!(next_fetched(i64::MAX), i64::MAX);
    }
}
