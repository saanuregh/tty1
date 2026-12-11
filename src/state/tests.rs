use super::*;
use crate::cache::unix_now;
use crate::providers::github::GhTrending;
use crate::providers::hackernews::{HnPages, test_story};
use crate::providers::reddit::{RedditFeed, test_post};
use std::fs;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tty1-state-{name}-{}", fastrand::u64(..)));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn repo(name: &str) -> TrendingRepo {
    TrendingRepo {
        author: "alice".into(),
        name: name.into(),
        url: format!("https://github.com/alice/{name}"),
        description: "a repo".into(),
        language: Some("Rust".into()),
        language_color: Some("#dea584".into()),
        stars: 10,
        forks: 2,
        period_stars: "5 stars today".into(),
    }
}

fn sample_data() -> DataSnapshot {
    DataSnapshot {
        hn_pages: Arc::new(HnPages::from([(
            "top".to_string(),
            vec![test_story("a story")],
        )])),
        gh_trending: Arc::new(GhTrending::from([(
            ("daily".to_string(), "Rust".to_string()),
            vec![repo("tty1")],
        )])),
        reddit_feed: Arc::new(RedditFeed::from([
            ("rust".to_string(), vec![test_post("rust", 10)]),
            ("all".to_string(), vec![test_post("rust", 10)]),
        ])),
        hn_fetched: 1_699_999_000,
        gh_fetched: 1_699_990_000,
        reddit_fetched: 1_700_000_000,
        gh_full_fetched: 1_699_900_000,
        last_fetched: 1_700_000_000,
        list_fetched: HashMap::from([("reddit:rust".to_string(), 1_699_000_000)]),
    }
}

#[test]
fn provider_times_round_trip() {
    let dir = temp_dir("provider-times");
    let store = StateStore::new(dir.clone());
    store.save_feed(Arc::new(sample_data()));

    let restored = store.load_feed().expect("feed restored");
    let expected = sample_data();
    assert_eq!(restored.hn_fetched, expected.hn_fetched);
    assert_eq!(restored.gh_fetched, expected.gh_fetched);
    assert_eq!(restored.reddit_fetched, expected.reddit_fetched);
    assert_eq!(restored.gh_full_fetched, expected.gh_full_fetched);
    assert_eq!(restored.list_fetched, expected.list_fetched);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn feed_without_provider_times_loads() {
    let dir = temp_dir("old-feed");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(FEED_FILE),
        r#"{"version":1,"last_fetched":1700000000,"hn_pages":{},"gh_trending":[],"reddit_feed":{}}"#,
    )
    .unwrap();

    let restored = StateStore::new(dir.clone())
        .load_feed()
        .expect("old feed loads");
    assert_eq!(restored.hn_fetched, 1_700_000_000);
    assert_eq!(restored.gh_fetched, 0);
    assert_eq!(restored.reddit_fetched, 1_700_000_000);
    assert_eq!(restored.gh_full_fetched, 0);
    // Per-list times come from the provider times; GitHub has none yet.
    assert_eq!(restored.list_fetched["hn:top"], 1_700_000_000);
    assert!(!restored.list_fetched.contains_key("gh:daily:all"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn writer_flushes_queued_feed() {
    let dir = temp_dir("writer-flush");
    let store = StateStore::with_writer(dir.clone());
    store.save_feed(Arc::new(sample_data()));
    store.flush();

    let restored = StateStore::new(dir.clone())
        .load_feed()
        .expect("queued feed restored");
    assert_eq!(restored.last_fetched, sample_data().last_fetched);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn feed_round_trips() {
    let dir = temp_dir("round-trip");
    let store = StateStore::new(dir.clone());
    store.save_feed(Arc::new(sample_data()));

    let restored = store.load_feed().expect("feed restored");

    assert_eq!(restored.last_fetched, sample_data().last_fetched);
    let story = &restored.hn_pages["top"][0];
    assert_eq!(story.title, "a story");
    assert_eq!(story.hn_url, "https://news.ycombinator.com/item?id=1");
    assert_eq!(story.domain.as_deref(), Some("example.com"));

    let repos = &restored.gh_trending[&("daily".to_string(), "Rust".to_string())];
    assert_eq!(repos[0].name, "tty1");
    assert_eq!(repos[0].period_stars, "5 stars today");

    assert_eq!(restored.reddit_feed["rust"][0].score, 10);
    assert_eq!(restored.reddit_feed["all"][0].subreddit, "rust");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn old_version_is_ignored() {
    let dir = temp_dir("version");
    let store = StateStore::new(dir.clone());
    fs::write(
        store.path(FEED_FILE),
        r#"{"version":999,"last_fetched":1700000000,"hn_pages":{},"gh_trending":[],"reddit_feed":{}}"#,
    )
    .unwrap();

    assert!(store.load_feed().is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_file_is_ignored() {
    let dir = temp_dir("corrupt");
    let store = StateStore::new(dir.clone());
    fs::write(store.path(FEED_FILE), "{not json").unwrap();

    assert!(store.load_feed().is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn empty_snapshot_is_not_saved() {
    let dir = temp_dir("empty");
    let store = StateStore::new(dir.clone());
    let mut data = sample_data();
    data.last_fetched = 0;

    store.save_feed(Arc::new(data));

    assert!(!store.path(FEED_FILE).exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_replaces_and_leaves_no_temp_file() {
    let dir = temp_dir("replace");
    let store = StateStore::new(dir.clone());
    let mut data = sample_data();
    store.save_feed(Arc::new(sample_data()));

    data.last_fetched = 1_700_000_100;
    store.save_feed(Arc::new(data));

    let restored = store.load_feed().expect("feed restored");
    assert_eq!(restored.last_fetched, 1_700_000_100);
    assert!(!store.path("feed.json.tmp").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn session_file_round_trips() {
    let dir = temp_dir("session");
    let store = StateStore::new(dir.clone());
    let session = PersistedRedditSession {
        user_agent: "Reddit/Version 2024.22.1/Build 1/Android 14".into(),
        vendor_id: "vendor".into(),
        access_token: "token".into(),
        expires_at_unix: unix_now() + 3600,
    };

    store.write_session(&session).unwrap();

    let loaded = store.load_reddit_session().expect("session loaded");
    assert_eq!(loaded.user_agent, session.user_agent);
    assert_eq!(loaded.vendor_id, session.vendor_id);
    assert_eq!(loaded.access_token, session.access_token);
    assert_eq!(loaded.expires_at_unix, session.expires_at_unix);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn session_without_token_clears_the_file() {
    let dir = temp_dir("session-clear");
    let store = StateStore::new(dir.clone());
    let session = PersistedRedditSession {
        user_agent: "Reddit/Version 2024.22.1/Build 1/Android 14".into(),
        vendor_id: "vendor".into(),
        access_token: "token".into(),
        expires_at_unix: unix_now() + 3600,
    };
    store.write_session(&session).unwrap();
    assert!(store.path(SESSION_FILE).exists());

    store.save_reddit_session(&RedditSession::new());

    assert!(!store.path(SESSION_FILE).exists());
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn stale_temp_file_is_replaced_with_a_private_file() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir("stale-tmp");
    let store = StateStore::new(dir.clone());
    let tmp = store.path("feed.json.tmp");
    fs::write(&tmp, b"stale").unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644)).unwrap();

    store.save_feed(Arc::new(sample_data()));

    assert!(!tmp.exists(), "stale temp file removed");
    let mode = fs::metadata(store.path(FEED_FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "mode not inherited from stale temp");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn feed_file_is_private() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir("mode");
    let store = StateStore::new(dir.clone());
    store.save_feed(Arc::new(sample_data()));

    let mode = fs::metadata(store.path(FEED_FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let _ = fs::remove_dir_all(&dir);
}
