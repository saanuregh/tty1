//! Persists the last good snapshot and the Reddit session, so a restart
//! serves real panels instead of the loading page.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::cache::DataSnapshot;
use crate::config;
use crate::list_age;
use crate::providers::github::TrendingRepo;
use crate::providers::hackernews::{HnStory, PersistedHnStory, PersistedHnStoryRef};
use crate::providers::reddit::{PersistedRedditPost, PersistedRedditPostRef, RedditPost};
use crate::providers::reddit_auth::{PersistedRedditSession, RedditSession};

pub const FEED_FILE: &str = "feed.json";
pub const SESSION_FILE: &str = "reddit-session.json";

/// Each file versions independently: a session shape change must not discard a
/// good feed, and vice versa. A mismatch starts cold for that file only.
const FEED_FORMAT_VERSION: u32 = 1;
const SESSION_FORMAT_VERSION: u32 = 1;
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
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

/// Borrowed mirror of `FeedFile` for zero-clone serialization on the writer thread.
#[derive(Serialize)]
struct FeedFileRef<'a> {
    version: u32,
    last_fetched: i64,
    hn_fetched: Option<i64>,
    gh_fetched: Option<i64>,
    reddit_fetched: Option<i64>,
    gh_full_fetched: Option<i64>,
    list_fetched: &'a HashMap<String, i64>,
    hn_pages: HashMap<&'a str, Vec<PersistedHnStoryRef<'a>>>,
    gh_trending: Vec<GitHubPageRef<'a>>,
    reddit_feed: HashMap<&'a str, Vec<PersistedRedditPostRef<'a>>>,
}

/// JSON object keys must be strings, so each `(period, language)` key becomes
/// an entry.
#[derive(Deserialize)]
struct GitHubPage {
    period: String,
    language: String,
    repos: Vec<TrendingRepo>,
}

#[derive(Serialize)]
struct GitHubPageRef<'a> {
    period: &'a str,
    language: &'a str,
    repos: &'a [TrendingRepo],
}

#[derive(Serialize, Deserialize)]
struct SessionFile {
    version: u32,
    #[serde(flatten)]
    session: PersistedRedditSession,
}

enum WriteRequest {
    Feed(Arc<DataSnapshot>),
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
            .spawn(move || run_writer(&writer_dir, requests))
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
        if writer.send(WriteRequest::Flush(done)).is_ok()
            && let Err(error) = finished.recv_timeout(FLUSH_TIMEOUT)
        {
            tracing::warn!(error = %error, "state: flush timed out");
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
            hn_pages: Arc::new(
                file.hn_pages
                    .into_iter()
                    .map(|(page, stories)| (page, stories.into_iter().map(HnStory::from).collect()))
                    .collect(),
            ),
            gh_trending: Arc::new(
                file.gh_trending
                    .into_iter()
                    .map(|page| ((page.period, page.language), page.repos))
                    .collect(),
            ),
            reddit_feed: Arc::new(
                file.reddit_feed
                    .into_iter()
                    .map(|(subreddit, posts)| {
                        (subreddit, posts.into_iter().map(RedditPost::from).collect())
                    })
                    .collect(),
            ),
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

    pub fn save_feed(&self, data: Arc<DataSnapshot>) {
        if data.last_fetched <= 0 {
            return;
        }
        self.write_or_queue(WriteRequest::Feed(data));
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

/// Processes writes on the background thread, coalescing queued feed snapshots
/// so slow I/O writes only the newest feed instead of a backlog.
fn run_writer(dir: &Path, requests: Receiver<WriteRequest>) {
    while let Ok(first) = requests.recv() {
        let mut pending_feed: Option<Arc<DataSnapshot>> = None;
        let mut others = Vec::new();
        let mut handle = |request| match request {
            WriteRequest::Feed(data) => pending_feed = Some(data),
            other => others.push(other),
        };
        handle(first);
        while let Ok(next) = requests.try_recv() {
            handle(next);
        }
        if let Some(data) = pending_feed {
            save_feed_to_disk(dir, &data);
        }
        for request in others {
            match request {
                WriteRequest::Flush(done) => {
                    let _ = done.send(());
                }
                other => apply_write(dir, other),
            }
        }
    }
}

fn apply_write(dir: &Path, request: WriteRequest) {
    match request {
        WriteRequest::Feed(data) => save_feed_to_disk(dir, &data),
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
        WriteRequest::Flush(_) => unreachable!("Flush is handled by run_writer"),
    }
}

fn save_feed_to_disk(dir: &Path, data: &DataSnapshot) {
    let file = FeedFileRef {
        version: FEED_FORMAT_VERSION,
        last_fetched: data.last_fetched,
        hn_fetched: Some(data.hn_fetched),
        gh_fetched: Some(data.gh_fetched),
        reddit_fetched: Some(data.reddit_fetched),
        gh_full_fetched: Some(data.gh_full_fetched),
        list_fetched: &data.list_fetched,
        hn_pages: data
            .hn_pages
            .iter()
            .map(|(page, stories)| {
                (
                    page.as_str(),
                    stories.iter().map(PersistedHnStoryRef::from).collect(),
                )
            })
            .collect(),
        gh_trending: data
            .gh_trending
            .iter()
            .map(|((period, language), repos)| GitHubPageRef {
                period: period.as_str(),
                language: language.as_str(),
                repos: repos.as_slice(),
            })
            .collect(),
        reddit_feed: data
            .reddit_feed
            .iter()
            .map(|(subreddit, posts)| {
                (
                    subreddit.as_str(),
                    posts.iter().map(PersistedRedditPostRef::from).collect(),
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
    let path = dir.join(FEED_FILE);
    match write_atomic(&path, &bytes) {
        Ok(()) => tracing::debug!(path = %path.display(), "state: feed saved"),
        Err(error) => {
            tracing::warn!(path = %path.display(), error = %error, "state: feed save failed")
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
mod tests;
