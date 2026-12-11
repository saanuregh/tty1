use std::collections::{HashMap, HashSet};

use crate::client::Client;
use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::FetchError;
use crate::config;

/// Per-page story data: key is page display name ("top", "newest", "show").
pub type HnPages = HashMap<String, Vec<HnStory>>;

/// A fetch cycle's result before the merge.
pub type HnFetch = HashMap<String, Result<Vec<HnStory>, FetchError>>;

#[derive(Debug, Clone)]
pub struct HnStory {
    id: u64,
    pub title: String,
    pub url: Option<String>,
    pub hn_url: String,
    pub score: u32,
    pub author: String,
    pub created_at: u64,
    pub comment_count: u32,
    pub domain: Option<String>,
}

#[derive(Deserialize)]
struct HnApiItem {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    score: u32,
    #[serde(default, rename = "by")]
    author: String,
    #[serde(default, rename = "time")]
    created_at: u64,
    #[serde(
        default,
        rename = "descendants",
        deserialize_with = "deserialize_comment_count"
    )]
    comment_count: u32,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    dead: bool,
}

impl HnApiItem {
    fn into_story(self) -> Option<HnStory> {
        if self.deleted || self.dead || self.title.is_empty() {
            return None;
        }
        let domain = self
            .url
            .as_deref()
            .and_then(extract_domain)
            .map(String::from);
        Some(HnStory {
            hn_url: format!("https://news.ycombinator.com/item?id={}", self.id),
            id: self.id,
            title: self.title,
            url: self.url,
            score: self.score,
            author: self.author,
            created_at: self.created_at,
            comment_count: self.comment_count,
            domain,
        })
    }
}

impl HnStory {
    pub fn id(&self) -> u64 {
        self.id
    }
}

/// Persisted mirror of `HnStory`, whose deserializer skips the derived
/// `hn_url` and `domain` and whose `id` is private. Copying field by field
/// makes a new field a compile error, not a silent loss on restore.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PersistedHnStory {
    id: u64,
    title: String,
    url: Option<String>,
    hn_url: String,
    score: u32,
    author: String,
    created_at: u64,
    comment_count: u32,
    domain: Option<String>,
}

/// Borrowed view of `HnStory` with the exact same serialized shape as
/// `PersistedHnStory`, so state saves serialize without cloning every string.
#[derive(Serialize)]
pub(crate) struct PersistedHnStoryRef<'a> {
    id: u64,
    title: &'a str,
    url: Option<&'a str>,
    hn_url: &'a str,
    score: u32,
    author: &'a str,
    created_at: u64,
    comment_count: u32,
    domain: Option<&'a str>,
}

impl<'a> From<&'a HnStory> for PersistedHnStoryRef<'a> {
    fn from(story: &'a HnStory) -> Self {
        Self {
            id: story.id,
            title: &story.title,
            url: story.url.as_deref(),
            hn_url: &story.hn_url,
            score: story.score,
            author: &story.author,
            created_at: story.created_at,
            comment_count: story.comment_count,
            domain: story.domain.as_deref(),
        }
    }
}

#[cfg(test)]
impl From<&HnStory> for PersistedHnStory {
    fn from(story: &HnStory) -> Self {
        Self {
            id: story.id,
            title: story.title.clone(),
            url: story.url.clone(),
            hn_url: story.hn_url.clone(),
            score: story.score,
            author: story.author.clone(),
            created_at: story.created_at,
            comment_count: story.comment_count,
            domain: story.domain.clone(),
        }
    }
}

/// Restores derived fields verbatim; `fetch_item` derives them only from
/// fresh API data.
impl From<PersistedHnStory> for HnStory {
    fn from(state: PersistedHnStory) -> Self {
        Self {
            id: state.id,
            title: state.title,
            url: state.url,
            hn_url: state.hn_url,
            score: state.score,
            author: state.author,
            created_at: state.created_at,
            comment_count: state.comment_count,
            domain: state.domain,
        }
    }
}

#[cfg(test)]
pub(crate) fn test_story(title: &str) -> HnStory {
    HnStory {
        id: 1,
        title: title.into(),
        url: Some("https://example.com/a".into()),
        hn_url: "https://news.ycombinator.com/item?id=1".into(),
        score: 10,
        author: "alice".into(),
        created_at: 1_700_000_000,
        comment_count: 2,
        domain: Some("example.com".into()),
    }
}

fn deserialize_comment_count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(Option::<u32>::deserialize(d)?.unwrap_or(0))
}

/// Per-page errors are returned so the caller can keep that page's previous
/// data. Fetches all ID lists first and deduplicates overlapping stories.
pub async fn fetch_all_pages(client: &Client, count: usize) -> HnFetch {
    tracing::info!(
        pages = config::HN_PAGES.len(),
        count,
        "hackernews: fetching"
    );

    let id_futs: Vec<_> =
        config::HN_PAGES
            .iter()
            .map(|&(name, endpoint)| async move {
                (name, fetch_page_ids(client, endpoint, count).await)
            })
            .collect();
    let page_ids = futures_util::future::join_all(id_futs).await;

    let mut seen = HashSet::new();
    let mut unique_ids = Vec::new();
    for (_, result) in &page_ids {
        if let Ok(ids) = result {
            for &id in ids {
                if seen.insert(id) {
                    unique_ids.push(id);
                }
            }
        }
    }

    let stories_by_id: HashMap<u64, HnStory> = stream::iter(unique_ids)
        .map(|id| {
            let client = client.clone();
            async move {
                let url = format!("{}/item/{id}.json", config::HN_API_BASE);
                match fetch_item(&client, &url).await {
                    Ok(Some(story)) => Some((id, story)),
                    Ok(None) => None,
                    Err(e) => {
                        warn!("hn item {id}: {e}");
                        None
                    }
                }
            }
        })
        .buffered(config::HN_CONCURRENT_FETCHES)
        .filter_map(|s| async { s })
        .collect()
        .await;

    page_ids
        .into_iter()
        .map(|(name, result)| {
            let page = result.and_then(|ids| {
                let stories: Vec<HnStory> = ids
                    .into_iter()
                    .filter_map(|id| stories_by_id.get(&id).cloned())
                    .collect();
                finalize_page(stories)
            });
            (name.to_string(), page)
        })
        .collect()
}

/// An empty HN page is a source failure, not an empty listing, so it must not
/// blank the panel. A partial result is kept.
fn finalize_page(stories: Vec<HnStory>) -> Result<Vec<HnStory>, FetchError> {
    if stories.is_empty() {
        return Err(FetchError::EmptyPage);
    }
    Ok(stories)
}

async fn fetch_page_ids(
    client: &Client,
    endpoint: &str,
    count: usize,
) -> Result<Vec<u64>, FetchError> {
    let url = format!("{}/{endpoint}.json", config::HN_API_BASE);
    let mut ids: Vec<u64> = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if ids.is_empty() {
        warn!(endpoint, "hn index returned no ids");
        return Err(FetchError::EmptyPage);
    }
    ids.truncate(count);
    Ok(ids)
}

async fn fetch_item(client: &Client, url: &str) -> Result<Option<HnStory>, FetchError> {
    let item: HnApiItem = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(item.into_story())
}

/// Strips any "www." prefix.
fn extract_domain(url: &str) -> Option<&str> {
    let after_scheme = url.split_once("://")?.1;
    let host = after_scheme.split(['/', '?', '#']).next()?;
    let host = host.split_once(':').map_or(host, |(h, _)| h);
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::tests::test_clients;

    fn story() -> HnStory {
        HnStory {
            id: 42,
            title: "Show HN: a thing".into(),
            url: Some("https://example.com/thing".into()),
            hn_url: "https://news.ycombinator.com/item?id=42".into(),
            score: 123,
            author: "alice".into(),
            created_at: 1_700_000_000,
            comment_count: 45,
            domain: Some("example.com".into()),
        }
    }

    #[test]
    fn hn_story_state_keeps_derived_fields() {
        let story = story();
        let restored = HnStory::from(PersistedHnStory::from(&story));

        assert_eq!(restored.id, story.id);
        assert_eq!(restored.title, story.title);
        assert_eq!(restored.url, story.url);
        assert_eq!(restored.hn_url, story.hn_url);
        assert_eq!(restored.score, story.score);
        assert_eq!(restored.author, story.author);
        assert_eq!(restored.created_at, story.created_at);
        assert_eq!(restored.comment_count, story.comment_count);
        assert_eq!(restored.domain, story.domain);
    }

    #[tokio::test]
    #[ignore = "live HTTP"]
    async fn fetch_all_pages_returns_stories() {
        let clients = test_clients();
        let pages = fetch_all_pages(&clients.direct, 3).await;

        assert!(!pages.is_empty(), "no pages returned");
        for (name, result) in &pages {
            let stories = result
                .as_ref()
                .unwrap_or_else(|e| panic!("{name} failed: {e}"));
            assert!(!stories.is_empty(), "{name} returned 0 stories");
            for story in stories {
                assert!(!story.title.is_empty());
                assert!(!story.hn_url.is_empty());
                assert!(!story.author.is_empty());
                assert!(story.created_at > 0);
            }
        }
    }

    #[test]
    fn empty_page_is_an_error() {
        assert!(matches!(
            finalize_page(Vec::new()),
            Err(FetchError::EmptyPage)
        ));
    }

    #[test]
    fn deleted_dead_and_untitled_items_are_filtered() {
        let deleted: HnApiItem = serde_json::from_str(r#"{"id":1,"deleted":true}"#).unwrap();
        assert!(deleted.into_story().is_none());

        let dead: HnApiItem =
            serde_json::from_str(r#"{"id":2,"title":"spam","dead":true}"#).unwrap();
        assert!(dead.into_story().is_none());

        let blank: HnApiItem = serde_json::from_str(r#"{"id":3}"#).unwrap();
        assert!(blank.into_story().is_none());
    }

    #[test]
    fn extract_domain_strips_query_hash_port_and_empty() {
        assert_eq!(
            extract_domain("https://www.example.com?ref=hn"),
            Some("example.com")
        );
        assert_eq!(
            extract_domain("https://example.com#top"),
            Some("example.com")
        );
        assert_eq!(extract_domain("https://www."), None);
        assert_eq!(extract_domain("https:///path"), None);
    }
}
