use std::collections::HashMap;

use astral_html::{Document, Element};
use serde::{Deserialize, Serialize};

use super::{FetchError, jittered_delay};
use crate::client::Client;
use crate::config;

/// Key: (period, language) e.g. ("daily", "all"), ("weekly", "Rust")
pub type GhTrending = HashMap<(String, String), Vec<TrendingRepo>>;

/// A fetch cycle's result before the merge.
pub type GhFetch = HashMap<(String, String), Result<Vec<TrendingRepo>, FetchError>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendingRepo {
    pub author: String,
    pub name: String,
    pub url: String,
    pub description: String,
    pub language: Option<String>,
    pub language_color: Option<String>,
    pub stars: u64,
    pub forks: u64,
    pub period_stars: String,
}

/// GitHub has no trending API, so this scrapes HTML.
pub async fn fetch_trending(
    client: &Client,
    since: &str,
    language: Option<&str>,
) -> Result<Vec<TrendingRepo>, FetchError> {
    let lang_segment = language.map_or(String::new(), |l| format!("/{l}"));
    let url = format!(
        "{}{}?since={}",
        config::GITHUB_TRENDING_URL,
        lang_segment,
        since
    );
    let html_text = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;

    // HTML parsing is CPU-bound.
    let repos = tokio::task::spawn_blocking(move || parse_trending_html(&html_text)).await??;
    Ok(repos)
}

pub async fn fetch_all_trending(client: &Client, periods: &[&str]) -> GhFetch {
    tracing::info!(
        languages = config::GITHUB_LANGUAGES.len(),
        ?periods,
        "github: fetching"
    );

    let languages = std::iter::once((config::FILTER_ALL, None)).chain(
        config::GITHUB_LANGUAGES
            .iter()
            .map(|&(name, slug)| (name, Some(slug))),
    );

    // Random gaps avoid GitHub's secondary limits on bursty scraping and a
    // bot-detectable cadence. No delay before the first request.
    let mut trending = GhFetch::new();
    let mut first = true;
    for (name, slug) in languages {
        for &period in periods {
            if !first {
                jittered_delay(
                    config::GITHUB_REQUEST_INTERVAL_MS,
                    config::GITHUB_REQUEST_JITTER_MS,
                )
                .await;
            }
            first = false;
            let result = fetch_trending(client, period, slug).await;
            trending.insert((period.to_string(), name.to_string()), result);
        }
    }
    trending
}

fn parse_num(s: &str) -> u64 {
    s.bytes().fold(0u64, |acc, b| {
        if b.is_ascii_digit() {
            acc.saturating_mul(10).saturating_add((b - b'0') as u64)
        } else {
            acc
        }
    })
}

fn has_class(element: Element, class: &str) -> bool {
    element
        .attribute("class")
        .is_some_and(|value| value.value().split_ascii_whitespace().any(|c| c == class))
}

fn has_classes(element: Element, classes: &[&str]) -> bool {
    classes.iter().all(|class| has_class(element, class))
}

/// First descendant of `scope` that matches, in source order.
fn find<'d, 's>(
    scope: Element<'d, 's>,
    matches: impl Fn(Element) -> bool,
) -> Option<Element<'d, 's>> {
    scope.descendants().find(|&element| matches(element))
}

fn text(element: Element) -> String {
    element.text().trim().to_string()
}

fn parse_trending_html(html: &str) -> Result<Vec<TrendingRepo>, FetchError> {
    let document = Document::parse(html).map_err(|e| {
        tracing::error!(error = %e, "github: trending page could not be parsed");
        FetchError::EmptyPage
    })?;
    let articles: Vec<Element> = document
        .elements()
        .filter(|&e| e.is("article") && has_class(e, "Box-row"))
        .collect();
    let mut repos = Vec::with_capacity(config::GITHUB_REPOS_PER_PAGE);

    // A valid trending page always has article rows; none means the HTML
    // structure likely changed.
    if articles.is_empty() && html.len() > 1000 {
        tracing::error!(
            html_len = html.len(),
            "github: 0 articles matched on non-empty page — GitHub markup may have changed"
        );
        return Err(FetchError::EmptyPage);
    }

    let mut article_count = 0;
    for &article in articles.iter().take(config::GITHUB_REPOS_PER_PAGE) {
        article_count += 1;
        let Some(repo_link) = find(article, |e| e.is("h2")).and_then(|h2| find(h2, |e| e.is("a")))
        else {
            continue;
        };
        let href = repo_link
            .attribute("href")
            .map(|a| a.value())
            .unwrap_or_default();
        if !href.starts_with('/') || href.starts_with("//") {
            continue;
        }
        let Some((author, name)) = href.trim_matches('/').split_once('/') else {
            continue;
        };
        let url = format!("https://github.com{href}");

        let description = find(article, |e| e.is("p") && has_class(e, "col-9"))
            .map(text)
            .unwrap_or_default();
        let language = find(article, |e| {
            e.is("span")
                && e.attribute("itemprop")
                    .is_some_and(|a| a.value() == "programmingLanguage")
        })
        .map(text);

        let language_color = find(article, |e| {
            e.is("span") && has_class(e, "repo-language-color")
        })
        .and_then(|e| e.attribute("style"))
        .and_then(|a| a.value().strip_prefix("background-color:"))
        .map(|s| s.trim().trim_end_matches(';').trim())
        .filter(|s| !s.is_empty())
        .map(String::from);

        // Stars, then forks.
        let mut links = find(article, |e| has_classes(e, &["f6", "color-fg-muted"]))
            .into_iter()
            .flat_map(|meta| meta.descendants().filter(|e| e.is("a")));
        let stars = links.next().map(text).map_or(0, |s| parse_num(&s));
        let forks = links.next().map(text).map_or(0, |s| parse_num(&s));
        let period_stars = find(article, |e| {
            has_classes(e, &["d-inline-block", "float-sm-right"])
        })
        .map(text)
        .unwrap_or_default();

        if stars == 0 && forks == 0 {
            tracing::warn!(
                repo = %format!("{author}/{name}"),
                "parsed with 0 stars and 0 forks — GitHub markup may have changed"
            );
        }

        repos.push(TrendingRepo {
            author: author.to_string(),
            name: name.to_string(),
            url,
            description,
            language,
            language_color,
            stars,
            forks,
            period_stars,
        });
    }

    if article_count > 0 && repos.is_empty() {
        tracing::error!(
            articles = article_count,
            "github: article rows matched but no repos parsed — GitHub markup may have changed"
        );
        return Err(FetchError::EmptyPage);
    }

    Ok(repos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::tests::test_clients;

    #[tokio::test]
    #[ignore = "live HTTP"]
    async fn fetch_trending_all_periods() {
        let clients = test_clients();
        for &period in config::GITHUB_PERIODS {
            let repos = fetch_trending(&clients.direct, period, None).await.unwrap();
            assert!(!repos.is_empty(), "{period} trending returned no repos");
            for repo in &repos {
                assert!(!repo.author.is_empty());
                assert!(!repo.name.is_empty());
                assert!(repo.url.starts_with("https://github.com/"));
                assert!(repo.stars > 0 || repo.forks > 0, "missing stars/forks");
            }
        }
    }

    #[test]
    fn blocked_page_is_an_error() {
        let html = format!("<html><body>{}</body></html>", "x".repeat(1200));
        assert!(matches!(
            parse_trending_html(&html),
            Err(FetchError::EmptyPage)
        ));
    }

    #[test]
    fn short_empty_page_is_not_an_error() {
        let repos = parse_trending_html("<html><body></body></html>").unwrap();
        assert!(repos.is_empty());
    }

    #[test]
    fn rows_without_repo_links_are_an_error() {
        let html = format!(
            "<html><body><article class=\"Box-row\"><p>{}</p></article></body></html>",
            "x".repeat(1200)
        );
        assert!(matches!(
            parse_trending_html(&html),
            Err(FetchError::EmptyPage)
        ));
    }

    #[test]
    fn parses_trending_rows() {
        let html = r##"
            <article class="Box-row">
                <h2><a href="/alice/tty1">alice / tty1</a></h2>
                <p class="col-9">a tiny dashboard</p>
                <span itemprop="programmingLanguage">Rust</span>
                <span class="repo-language-color" style="background-color: #dea584"></span>
                <div class="f6 color-fg-muted">
                    <a href="/alice/tty1/stargazers">1,234</a>
                    <a href="/alice/tty1/forks">56</a>
                </div>
                <span class="d-inline-block float-sm-right">5 stars today</span>
            </article>
        "##;
        let repos = parse_trending_html(html).unwrap();

        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].author, "alice");
        assert_eq!(repos[0].name, "tty1");
        assert_eq!(repos[0].url, "https://github.com/alice/tty1");
        assert_eq!(repos[0].description, "a tiny dashboard");
        assert_eq!(repos[0].language.as_deref(), Some("Rust"));
        assert_eq!(repos[0].language_color.as_deref(), Some("#dea584"));
        assert_eq!(repos[0].stars, 1234);
        assert_eq!(repos[0].forks, 56);
        assert_eq!(repos[0].period_stars, "5 stars today");
    }

    #[test]
    fn rejects_non_path_repo_href_and_handles_color_semicolon() {
        let html = r##"
            <article class="Box-row">
                <h2><a href="//evil.example/a/b">evil</a></h2>
            </article>
            <article class="Box-row">
                <h2><a href="/alice/tty1">alice / tty1</a></h2>
                <span class="repo-language-color" style="background-color:#dea584;"></span>
            </article>
        "##;
        let repos = parse_trending_html(html).unwrap();
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].url, "https://github.com/alice/tty1");
        assert_eq!(repos[0].language_color.as_deref(), Some("#dea584"));
        assert_eq!(parse_num("99999999999999999999999999"), u64::MAX);
    }
}
