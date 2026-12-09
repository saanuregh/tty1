pub mod github;
pub mod hackernews;
pub mod reddit;
pub mod reddit_auth;

#[derive(Debug)]
pub enum FetchError {
    Http(reqwest::Error),
    TaskPanic(tokio::task::JoinError),
    /// A 200 response that yielded nothing. Unlike a real empty listing, the
    /// caller keeps its previous data.
    EmptyPage,
    /// The Reddit token request failed this cycle; its error is logged once.
    TokenUnavailable,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(e) => write!(f, "HTTP request failed: {e}"),
            Self::TaskPanic(e) => write!(f, "background task panicked: {e}"),
            Self::EmptyPage => {
                f.write_str("page loaded but no rows matched — markup changed or IP blocked")
            }
            Self::TokenUnavailable => f.write_str("reddit token unavailable"),
        }
    }
}

impl std::error::Error for FetchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Http(e) => Some(e),
            Self::TaskPanic(e) => Some(e),
            Self::EmptyPage | Self::TokenUnavailable => None,
        }
    }
}

impl From<reqwest::Error> for FetchError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(e)
    }
}

impl From<tokio::task::JoinError> for FetchError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::TaskPanic(e)
    }
}

/// Sleeps `base_ms` ± uniform `jitter_ms`, so request gaps look less robotic.
/// `jitter_ms` is clamped to `base_ms` so the delay never goes negative.
pub(crate) async fn jittered_delay(base_ms: u64, jitter_ms: u64) {
    let jitter_ms = jitter_ms.min(base_ms);
    let millis = base_ms - jitter_ms + fastrand::u64(0..=2 * jitter_ms);
    tokio::time::sleep(std::time::Duration::from_millis(millis)).await;
}

/// The message plus each distinct cause, joined by ": ". reqwest's message
/// omits the cause (timeout, reset, DNS, TLS); only the source chain has it.
pub(crate) fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        // Wrappers often repeat their source's text.
        if !message.contains(&text) {
            message.push_str(": ");
            message.push_str(&text);
        }
        source = cause.source();
    }
    message
}

#[cfg(test)]
pub(crate) mod tests {
    pub fn test_clients() -> crate::client::Clients {
        crate::client::build_clients()
    }
}
