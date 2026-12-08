//! Per-list staleness. Each list (fragment key) has its own fetched time,
//! because a provider's lists refresh at different rates (GitHub weekly and
//! monthly), and a list that fails or is skipped keeps its old items while
//! the rest of the provider moves on.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use crate::cache::{DataSnapshot, Provider, gh_key, hn_key, reddit_key};
use crate::config;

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

/// How old the list behind fragment `key` may get: a few of its refresh
/// intervals. An unknown key gets 0, so it shows as stale rather than
/// borrowing another provider's threshold.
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

/// Age of the list behind fragment `key`; a list with no time never updated.
pub fn list_age(data: &DataSnapshot, key: &str) -> ListAge {
    ListAge {
        fetched: data
            .list_fetched
            .get(key)
            .map_or(0, |time| time.timestamp().max(0)),
        stale_after: stale_after(key),
    }
}

/// The newest age among `keys`, for custom lists combined per request from
/// several sources: they are stale only once every source is.
pub fn newest_age(data: &DataSnapshot, keys: impl IntoIterator<Item = String>) -> ListAge {
    keys.into_iter()
        .map(|key| list_age(data, &key))
        .max_by_key(|age| age.fetched)
        .unwrap_or(ListAge {
            fetched: 0,
            stale_after: 0,
        })
}

/// Lists fetched directly, as fragment keys. Reddit `all` and custom lists
/// are left out: they are built from these.
pub fn fetched_list_keys() -> Vec<String> {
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
    keys
}

/// Every directly fetched list that is stale at `now`, sorted by key.
pub fn stale_lists(data: &DataSnapshot, now: i64) -> Vec<(String, ListAge)> {
    let mut stale: Vec<(String, ListAge)> = fetched_list_keys()
        .into_iter()
        .map(|key| {
            let age = list_age(data, &key);
            (key, age)
        })
        .filter(|(_, age)| age.is_stale(now))
        .collect();
    stale.sort_by(|a, b| a.0.cmp(&b.0));
    stale
}

/// `previous` with every key in `fresh_keys` set to `at`; other keys keep
/// their time. Reddit `all` takes the newest of its subreddits, as it is
/// rebuilt from them on every Reddit publish.
pub fn stamp(
    previous: &HashMap<String, DateTime<Utc>>,
    fresh_keys: impl IntoIterator<Item = String>,
    at: DateTime<Utc>,
) -> HashMap<String, DateTime<Utc>> {
    let mut times = previous.clone();
    times.extend(fresh_keys.into_iter().map(|key| (key, at)));
    stamp_reddit_all(&mut times);
    times
}

fn stamp_reddit_all(times: &mut HashMap<String, DateTime<Utc>>) {
    let newest = config::REDDIT_SUBREDDITS
        .iter()
        .filter_map(|sub| times.get(&reddit_key(sub)).copied())
        .max();
    if let Some(newest) = newest {
        times.insert(reddit_key(config::FILTER_ALL), newest);
    }
}

/// A state file written before per-list times gives each list its
/// provider's time, so a restart does not mark every list as never updated.
pub fn backfill(data: &mut DataSnapshot) {
    for key in fetched_list_keys() {
        let Some(provider) = Provider::of_key(&key) else {
            continue;
        };
        let at = provider.fetched(data);
        if at.timestamp() > 0 {
            data.list_fetched.entry(key).or_insert(at);
        }
    }
    stamp_reddit_all(&mut data.list_fetched);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(secs, 0).unwrap()
    }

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
        data.hn_fetched = at(1_000);
        data.reddit_fetched = at(3_000);
        data.list_fetched.insert(hn_key("new"), at(2_000));

        backfill(&mut data);

        assert_eq!(list_age(&data, &hn_key("new")).fetched, 2_000);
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
            &HashMap::from([(reddit_key("golang"), at(100))]),
            [reddit_key("rust")],
            at(3_000),
        );
        assert_eq!(times[&reddit_key(config::FILTER_ALL)], at(3_000));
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
        data.hn_fetched = at(now);
        data.gh_fetched = at(now);
        data.reddit_fetched = at(now);
        data.list_fetched
            .insert(gh_key("weekly", "all"), at(now - 200_000));
        data.list_fetched
            .insert(reddit_key("ClaudeAI"), at(now - 100_000));
        backfill(&mut data);

        let names: Vec<String> = stale_lists(&data, now)
            .into_iter()
            .map(|(key, _)| key)
            .collect();

        assert_eq!(names, ["gh:weekly:all", "reddit:claudeai"]);
    }

    #[test]
    fn stamp_keeps_unfetched() {
        let previous = HashMap::from([("a".to_string(), at(1)), ("b".to_string(), at(2))]);
        let times = stamp(&previous, ["b".to_string(), "c".to_string()], at(9));
        assert_eq!(times["a"], at(1));
        assert_eq!(times["b"], at(9));
        assert_eq!(times["c"], at(9));
    }
}
