//! Per-list staleness. Each list (fragment key) has its own fetched time:
//! GitHub's weekly and monthly lists refresh on a slower schedule, and a
//! failed or skipped list keeps old items while its provider moves on.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::cache::{DataSnapshot, Provider, gh_key, hn_key, reddit_key};
use crate::config;

static FETCHED_LIST_KEYS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut keys: Vec<String> = config::HN_PAGES
        .iter()
        .map(|&(page, _)| hn_key(page))
        .collect();
    for period in config::GITHUB_PERIODS {
        keys.push(gh_key(period, config::FILTER_ALL));
        keys.extend(
            config::GITHUB_LANGUAGES
                .iter()
                .map(|&(name, _)| gh_key(period, name)),
        );
    }
    keys.extend(config::REDDIT_SUBREDDITS.iter().map(|sub| reddit_key(sub)));
    keys.sort_unstable();
    keys
});

static KNOWN_LIST_KEYS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut keys: HashSet<String> = FETCHED_LIST_KEYS.iter().cloned().collect();
    keys.insert(reddit_key(config::FILTER_ALL));
    keys
});

/// When a list last updated (Unix seconds, 0 = never) and how old it may get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListAge {
    pub fetched: i64,
    pub stale_after: u64,
}

impl ListAge {
    pub fn is_stale(self, now: i64) -> bool {
        self.fetched <= 0 || now.saturating_sub(self.fetched) > self.stale_after as i64
    }
}

/// A few refresh intervals. An unknown key gets 0, so it shows as stale.
pub fn stale_after(key: &str) -> u64 {
    let Some(provider) = Provider::of_key(key) else {
        return 0;
    };
    match provider {
        Provider::Hn => config::HN_SCRAPE_INTERVAL_SECS * config::STALE_AFTER_INTERVALS,
        Provider::Gh => {
            let period = key.split(':').nth(1).unwrap_or_default();
            let interval = if config::GITHUB_FREQUENT_PERIODS.contains(&period) {
                config::GITHUB_SCRAPE_INTERVAL_SECS
            } else {
                config::GITHUB_SLOW_PERIODS_INTERVAL_SECS
            };
            interval * config::STALE_AFTER_INTERVALS
        }
        Provider::Reddit => {
            config::REDDIT_SCRAPE_INTERVAL_SECS * config::REDDIT_STALE_AFTER_INTERVALS
        }
    }
}

/// Age of fragment `key`'s list; no time means never updated.
pub fn list_age(data: &DataSnapshot, key: &str) -> ListAge {
    ListAge {
        fetched: data.list_fetched.get(key).map_or(0, |&time| time.max(0)),
        stale_after: stale_after(key),
    }
}

/// Newest age among `keys`: a custom list is stale only when every source is.
pub fn newest_age(data: &DataSnapshot, keys: impl IntoIterator<Item = String>) -> ListAge {
    keys.into_iter()
        .map(|key| list_age(data, &key))
        .max_by_key(|age| age.fetched)
        .unwrap_or(ListAge {
            fetched: 0,
            stale_after: 0,
        })
}

/// Directly fetched lists, sorted by key. Reddit `all` and custom lists are
/// built from these.
pub fn fetched_list_keys() -> &'static [String] {
    &FETCHED_LIST_KEYS
}

/// Every directly fetched list that is stale at `now`, sorted by key.
pub fn stale_lists(data: &DataSnapshot, now: i64) -> Vec<(String, ListAge)> {
    fetched_list_keys()
        .iter()
        .filter_map(|key| {
            let age = list_age(data, key);
            age.is_stale(now).then(|| (key.clone(), age))
        })
        .collect()
}

/// Sets each of `fresh_keys` to `at` and drops keys removed from config.
/// When `update_reddit_all` is true, Reddit `all` takes its newest subreddit's time.
pub fn stamp(
    previous: &HashMap<String, i64>,
    fresh_keys: impl IntoIterator<Item = String>,
    at: i64,
    update_reddit_all: bool,
) -> HashMap<String, i64> {
    let mut times = previous.clone();
    times.extend(fresh_keys.into_iter().map(|key| (key, at)));
    times.retain(|key, _| KNOWN_LIST_KEYS.contains(key));
    if update_reddit_all {
        stamp_reddit_all(&mut times);
    }
    times
}

fn stamp_reddit_all(times: &mut HashMap<String, i64>) {
    let newest = config::REDDIT_SUBREDDITS
        .iter()
        .filter_map(|sub| times.get(&reddit_key(sub)).copied())
        .max();
    if let Some(newest) = newest {
        times.insert(reddit_key(config::FILTER_ALL), newest);
    }
}

/// Fills missing list times from the provider time, so an older state file
/// does not mark every list as never updated.
pub fn backfill(data: &mut DataSnapshot) {
    data.list_fetched
        .retain(|key, _| KNOWN_LIST_KEYS.contains(key));
    for key in fetched_list_keys() {
        let Some(provider) = Provider::of_key(key) else {
            continue;
        };
        let at = provider.fetched(data);
        if at > 0 {
            data.list_fetched.entry(key.clone()).or_insert(at);
        }
    }
    stamp_reddit_all(&mut data.list_fetched);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_per_list() {
        assert_eq!(stale_after(&hn_key("top")), 600 * 3);
        assert_eq!(stale_after(&gh_key("daily", "rust")), 10_800 * 3);
        assert_eq!(stale_after(&gh_key("weekly", "all")), 43_200 * 3);
        assert_eq!(stale_after(&gh_key("monthly", "mine")), 43_200 * 3);
        assert_eq!(stale_after(&reddit_key("rust")), 7_200 * 4);
        assert_eq!(stale_after("nope:x"), 0);
    }

    #[test]
    fn backfill_gives_lists_their_provider_time() {
        let mut data = DataSnapshot::empty();
        data.hn_fetched = 1_000;
        data.reddit_fetched = 3_000;
        data.list_fetched.insert(hn_key("newest"), 2_000);

        backfill(&mut data);

        assert_eq!(list_age(&data, &hn_key("newest")).fetched, 2_000);
        assert_eq!(list_age(&data, &hn_key("top")).fetched, 1_000);
        assert_eq!(list_age(&data, &gh_key("daily", "all")).fetched, 0);
        assert_eq!(list_age(&data, &reddit_key("ClaudeAI")).fetched, 3_000);
        assert_eq!(
            list_age(&data, &reddit_key(config::FILTER_ALL)).fetched,
            3_000
        );
    }

    #[test]
    fn reddit_all_takes_newest_sub() {
        let times = stamp(
            &HashMap::from([(reddit_key("golang"), 100)]),
            [reddit_key("rust")],
            3_000,
            true,
        );
        assert_eq!(times[&reddit_key(config::FILTER_ALL)], 3_000);
    }

    #[test]
    fn stale_when_older_than_threshold_or_never() {
        let age = ListAge {
            fetched: 1_000,
            stale_after: 100,
        };
        assert!(!age.is_stale(1_100));
        assert!(age.is_stale(1_101));
        assert!(
            ListAge {
                fetched: 0,
                stale_after: 100
            }
            .is_stale(1)
        );
    }

    #[test]
    fn stale_lists_names_old_lists() {
        let now = 1_000_000;
        let mut data = DataSnapshot::empty();
        data.hn_fetched = now;
        data.gh_fetched = now;
        data.reddit_fetched = now;
        data.list_fetched
            .insert(gh_key("weekly", "all"), now - 200_000);
        data.list_fetched
            .insert(reddit_key("ClaudeAI"), now - 100_000);
        backfill(&mut data);

        let names: Vec<String> = stale_lists(&data, now)
            .into_iter()
            .map(|(key, _)| key)
            .collect();

        assert_eq!(names, ["gh:weekly:all", "reddit:claudeai"]);
    }

    #[test]
    fn stamp_keeps_unfetched_and_prunes_unknown() {
        let previous = HashMap::from([
            (hn_key("top"), 1),
            (hn_key("newest"), 2),
            ("removed:key".to_string(), 3),
        ]);
        let times = stamp(&previous, [hn_key("newest"), hn_key("show")], 9, false);
        assert_eq!(times[&hn_key("top")], 1);
        assert_eq!(times[&hn_key("newest")], 9);
        assert_eq!(times[&hn_key("show")], 9);
        assert!(!times.contains_key("removed:key"));
    }
}
