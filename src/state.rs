//! Persists the last good snapshot and the Reddit session, so a restart
//! serves real panels instead of the loading page.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::cache::DataSnapshot;
use crate::config;
use crate::list_age;
use crate::providers::github::TrendingRepo;
use crate::providers::hackernews::{HnStory, PersistedHnStory};
use crate::providers::reddit::{PersistedRedditPost, RedditPost};
use crate::providers::reddit_auth::{PersistedRedditSession, RedditSession};

pub const FEED_FILE: &str = "feed.json";
pub const SESSION_FILE: &str = "reddit-session.json";

/// Each file versions independently: a session shape change must not discard a
/// good feed, and vice versa. A mismatch starts cold for that file only.
const FEED_FORMAT_VERSION: u32 = 1;
const SESSION_FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct FeedFile {
    version: u32,
    last_fetched: i64,
    // No version bump, so an older binary still reads the file; an older file
    // without these falls back to `last_fetched`.
    #[serde(default)]
    hn_fetched: Option<i64>,
    #[serde(default)]
    gh_fetched: Option<i64>,
    #[serde(default)]
    reddit_fetched: Option<i64>,
    #[serde(default)]
    gh_full_fetched: Option<i64>,
    /// Per-list times by fragment key; a missing key falls back to its provider's time.
    #[serde(default)]
    list_fetched: HashMap<String, i64>,
    hn_pages: HashMap<String, Vec<PersistedHnStory>>,
    gh_trending: Vec<GitHubPage>,
    reddit_feed: HashMap<String, Vec<PersistedRedditPost>>,
}

/// JSON object keys must be strings, so each `(period, language)` key becomes
/// an entry.
#[derive(Serialize, Deserialize)]
struct GitHubPage {
    period: String,
    language: String,
    repos: Vec<TrendingRepo>,
}

#[derive(Serialize, Deserialize)]
struct SessionFile {
    version: u32,
    #[serde(flatten)]
    session: PersistedRedditSession,
}

enum WriteRequest {
    Feed(Vec<u8>),
    Session(Vec<u8>),
    ClearSession,
    Flush(Sender<()>),
}

#[derive(Clone)]
pub struct StateStore {
    dir: PathBuf,
    writer: Option<Sender<WriteRequest>>,
}

impl StateStore {
    pub fn from_config() -> Self {
        let dir = config::state_dir();
        tracing::debug!(path = %dir.display(), "state: directory");
        Self::with_writer(dir)
    }

    #[cfg(test)]
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir, writer: None }
    }

    /// Disk writes run on a dedicated thread. A kill before the queue drains
    /// loses the newest snapshot; the previous file stays valid.
    fn with_writer(dir: PathBuf) -> Self {
        let (writer, requests) = mpsc::channel();
        let writer_dir = dir.clone();
        std::thread::Builder::new()
            .name("state-writer".into())
            .spawn(move || {
                while let Ok(request) = requests.recv() {
                    match request {
                        WriteRequest::Flush(done) => {
                            let _ = done.send(());
                        }
                        request => apply_write(&writer_dir, request),
                    }
                }
            })
            .expect("failed to start state writer");
        Self {
            dir,
            writer: Some(writer),
        }
    }

    fn path(&self, file: &str) -> PathBuf {
        self.dir.join(file)
    }

    pub fn flush(&self) {
        let Some(writer) = &self.writer else {
            return;
        };
        let (done, finished) = mpsc::channel();
        if writer.send(WriteRequest::Flush(done)).is_ok() {
            let _ = finished.recv();
        }
    }

    pub fn load_feed(&self) -> Option<DataSnapshot> {
        let path = self.path(FEED_FILE);
        let file: FeedFile = read_json(&path)?;
        if file.version != FEED_FORMAT_VERSION {
            tracing::warn!(
                path = %path.display(),
                version = file.version,
                expected = FEED_FORMAT_VERSION,
                "state: ignoring feed from another format version"
            );
            return None;
        }

        let last_fetched = file.last_fetched;
        // An epoch time means no cycle ever succeeded.
        if last_fetched <= 0 {
            return None;
        }

        tracing::info!(
            path = %path.display(),
            last_fetched,
            "state: restored feed"
        );
        let backfill = file.list_fetched.is_empty();
        let mut data = DataSnapshot {
            hn_pages: file
                .hn_pages
                .into_iter()
                .map(|(page, stories)| (page, stories.into_iter().map(HnStory::from).collect()))
                .collect(),
            gh_trending: file
                .gh_trending
                .into_iter()
                .map(|page| ((page.period, page.language), page.repos))
                .collect(),
            reddit_feed: file
                .reddit_feed
                .into_iter()
                .map(|(subreddit, posts)| {
                    (subreddit, posts.into_iter().map(RedditPost::from).collect())
                })
                .collect(),
            hn_fetched: file.hn_fetched.unwrap_or(last_fetched),
            // `last_fetched` is the newest provider time; using it would make
            // GitHub look fresh and delay its first cycle.
            gh_fetched: file.gh_fetched.unwrap_or(0),
            reddit_fetched: file.reddit_fetched.unwrap_or(last_fetched),
            gh_full_fetched: file.gh_full_fetched.unwrap_or(0),
            last_fetched,
            list_fetched: file.list_fetched,
        };
        if backfill {
            list_age::backfill(&mut data);
        }
        Some(data)
    }

    pub fn save_feed(&self, data: &DataSnapshot) {
        let last_fetched = data.last_fetched;
        if last_fetched <= 0 {
            return;
        }

        let file = FeedFile {
            version: FEED_FORMAT_VERSION,
            last_fetched,
            hn_fetched: Some(data.hn_fetched),
            gh_fetched: Some(data.gh_fetched),
            reddit_fetched: Some(data.reddit_fetched),
            gh_full_fetched: Some(data.gh_full_fetched),
            list_fetched: data.list_fetched.clone(),
            hn_pages: data
                .hn_pages
                .iter()
                .map(|(page, stories)| {
                    (
                        page.clone(),
                        stories.iter().map(PersistedHnStory::from).collect(),
                    )
                })
                .collect(),
            gh_trending: data
                .gh_trending
                .iter()
                .map(|((period, language), repos)| GitHubPage {
                    period: period.clone(),
                    language: language.clone(),
                    repos: repos.clone(),
                })
                .collect(),
            reddit_feed: data
                .reddit_feed
                .iter()
                .map(|(subreddit, posts)| {
                    (
                        subreddit.clone(),
                        posts.iter().map(PersistedRedditPost::from).collect(),
                    )
                })
                .collect(),
        };

        let bytes = match serde_json::to_vec(&file) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(error = %error, "state: feed serialization failed");
                return;
            }
        };
        self.write_or_queue(WriteRequest::Feed(bytes));
    }

    fn write_or_queue(&self, request: WriteRequest) {
        if let Some(writer) = &self.writer {
            if let Err(error) = writer.send(request) {
                tracing::warn!(error = %error, "state: writer thread stopped");
            }
        } else {
            apply_write(&self.dir, request);
        }
    }

    pub fn load_reddit_session(&self) -> Option<PersistedRedditSession> {
        let path = self.path(SESSION_FILE);
        let file: SessionFile = read_json(&path)?;
        if file.version != SESSION_FORMAT_VERSION {
            tracing::warn!(
                path = %path.display(),
                version = file.version,
                expected = SESSION_FORMAT_VERSION,
                "state: ignoring session from another format version"
            );
            return None;
        }

        Some(file.session)
    }

    pub fn save_reddit_session(&self, session: &RedditSession) {
        let request = match session.persist() {
            Some(persisted) => match serde_json::to_vec(&SessionFile {
                version: SESSION_FORMAT_VERSION,
                session: persisted,
            }) {
                Ok(bytes) => WriteRequest::Session(bytes),
                Err(error) => {
                    tracing::warn!(error = %error, "state: session serialization failed");
                    return;
                }
            },
            None => WriteRequest::ClearSession,
        };
        self.write_or_queue(request);
    }

    #[cfg(test)]
    fn write_session(&self, session: &PersistedRedditSession) -> io::Result<()> {
        write_json(
            &self.path(SESSION_FILE),
            &SessionFile {
                version: SESSION_FORMAT_VERSION,
                session: session.clone(),
            },
        )
    }
}

fn apply_write(dir: &Path, request: WriteRequest) {
    match request {
        WriteRequest::Feed(bytes) => {
            let path = dir.join(FEED_FILE);
            match write_atomic(&path, &bytes) {
                Ok(()) => tracing::debug!(path = %path.display(), "state: feed saved"),
                Err(error) => {
                    tracing::warn!(path = %path.display(), error = %error, "state: feed save failed")
                }
            }
        }
        WriteRequest::Session(bytes) => {
            let path = dir.join(SESSION_FILE);
            match write_atomic(&path, &bytes) {
                Ok(()) => tracing::debug!(path = %path.display(), "state: session saved"),
                Err(error) => {
                    tracing::warn!(path = %path.display(), error = %error, "state: session save failed")
                }
            }
        }
        WriteRequest::ClearSession => clear_session(dir),
        WriteRequest::Flush(done) => {
            let _ = done.send(());
        }
    }
}

/// A rejected or absent identity must not survive on disk and be restored.
fn clear_session(dir: &Path) {
    let path = dir.join(SESSION_FILE);
    match fs::remove_file(&path) {
        Ok(()) => tracing::info!("state: session cleared"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            path = %path.display(),
            error = %error,
            "state: session clear failed"
        ),
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(path = %path.display(), error = %error, "state: cannot read file");
            return None;
        }
    };

    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(path = %path.display(), error = %error, "state: ignoring unreadable file");
            None
        }
    }
}

#[cfg(test)]
fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    write_atomic(path, &bytes)
}

/// Same-directory temp file, fsync, then rename. `rename(2)` is atomic, so a
/// kill leaves the old or the new complete file. The directory is not fsynced:
/// power loss can lose the newest save but never corrupt one.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = tmp_path(path);
    let result = write_tmp(&tmp, bytes).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_tmp(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A crash leftover could be a symlink or have a looser mode; removing it
    // lets create_new make a fresh 0600 file.
    let _ = fs::remove_file(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Create 0600; umask can only remove permission bits, never add them.
        options.mode(0o600);
    }

    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".tmp");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::unix_now;
    use crate::providers::github::GhTrending;
    use crate::providers::hackernews::HnPages;
    use crate::providers::hackernews::test_story;
    use crate::providers::reddit::RedditFeed;
    use crate::providers::reddit::test_post;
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
            hn_pages: HnPages::from([("top".to_string(), vec![test_story("a story")])]),
            gh_trending: GhTrending::from([(
                ("daily".to_string(), "Rust".to_string()),
                vec![repo("tty1")],
            )]),
            reddit_feed: RedditFeed::from([
                ("rust".to_string(), vec![test_post("rust", 10)]),
                ("all".to_string(), vec![test_post("rust", 10)]),
            ]),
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
        store.save_feed(&sample_data());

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
        store.save_feed(&sample_data());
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
        store.save_feed(&sample_data());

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

        store.save_feed(&data);

        assert!(!store.path(FEED_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_replaces_and_leaves_no_temp_file() {
        let dir = temp_dir("replace");
        let store = StateStore::new(dir.clone());
        let mut data = sample_data();
        store.save_feed(&data);

        data.last_fetched = 1_700_000_100;
        store.save_feed(&data);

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

        store.save_feed(&sample_data());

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
        store.save_feed(&sample_data());

        let mode = fs::metadata(store.path(FEED_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }
}
