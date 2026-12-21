mod cache;
mod client;
mod config;
mod csp;
mod export;
mod list_age;
mod merge;
mod providers;
mod render;
mod routes;
mod state;
mod worker;

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::ExitCode;
use std::time::Duration;

use tracing::info;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::prelude::*;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("healthcheck") => return healthcheck(),
        Some("export-extension") => {
            let Some(out_dir) = args.next() else {
                eprintln!("usage: tty1 export-extension <out-dir>");
                return ExitCode::FAILURE;
            };
            return match export::export_extension(std::path::Path::new(&out_dir)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("export-extension failed: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {}
    }
    serve();
    ExitCode::SUCCESS
}

/// Docker HEALTHCHECK for the distroless image, which has no shell or wget.
fn healthcheck() -> ExitCode {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, config::port()));
    let timeout = Duration::from_secs(3);
    let status_ok = || -> std::io::Result<bool> {
        let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.write_all(b"GET /api/health HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
        let mut head = [0; 12];
        stream.read_exact(&mut head)?;
        Ok(head.ends_with(b" 200"))
    };
    match status_ok() {
        Ok(true) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// `target=level` pairs plus an optional bare default level, e.g.
/// `tty1=debug,info`. Targets without a level, or an unparsable value, log at info.
fn log_filter(value: Option<&str>) -> Targets {
    let targets: Targets = value.and_then(|v| v.parse().ok()).unwrap_or_default();
    if targets.default_level().is_some() {
        targets
    } else {
        targets.with_default(LevelFilter::INFO)
    }
}

#[tokio::main]
async fn serve() {
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer())
        .with(log_filter(config::log_filter().as_deref()))
        .init();

    let store = state::StateStore::from_config();
    let data = cache::new_shared_data(store.load_feed());
    let fragments = cache::new_shared_fragments(&data);
    let html = cache::new_shared_html(&data);
    let clients = client::build_clients();

    let mut workers = Vec::new();
    let scrapers = config::scrapers_enabled();
    if scrapers {
        workers.push(tokio::spawn(worker::run_hn_scraper(
            data.clone(),
            html.clone(),
            fragments.clone(),
            clients.direct.clone(),
            config::HN_STORIES_PER_PAGE,
            store.clone(),
        )));
        workers.push(tokio::spawn(worker::run_github_scraper(
            data.clone(),
            html.clone(),
            fragments.clone(),
            clients.direct,
            store.clone(),
        )));
    } else {
        info!("background scrapers disabled");
    }

    if scrapers && config::reddit_scraper_enabled() {
        workers.push(tokio::spawn(worker::run_reddit_scraper(
            data.clone(),
            html.clone(),
            fragments.clone(),
            clients.reddit,
            store.clone(),
        )));
    } else if scrapers {
        info!("reddit scraper disabled");
    }

    workers.push(tokio::spawn(worker::run_html_refresher(
        data.clone(),
        html.clone(),
        fragments.clone(),
        Duration::from_secs(config::HTML_REFRESH_SECS),
    )));

    let app = routes::router(cache::AppState {
        data,
        html,
        fragments,
    });

    let addr = format!("0.0.0.0:{}", config::port());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind to {addr}: {e}"));

    info!("listening on http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
    for worker in &workers {
        worker.abort();
    }
    for worker in workers {
        let _ = worker.await;
    }
    store.flush();
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to register SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => info!("received SIGINT, shutting down"),
            _ = sigterm.recv() => info!("received SIGTERM, shutting down"),
        }
    }
    #[cfg(not(unix))]
    {
        ctrl_c.await.expect("failed to listen for ctrl-c");
        info!("received SIGINT, shutting down");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_filter_reads_targets_and_default() {
        let filter = log_filter(Some("tty1=debug,warn"));
        assert!(filter.would_enable("tty1::worker", &tracing::Level::DEBUG));
        assert!(!filter.would_enable("hyper", &tracing::Level::INFO));
        assert!(filter.would_enable("hyper", &tracing::Level::WARN));
    }

    #[test]
    fn log_filter_defaults_to_info() {
        for value in [None, Some("tty1=debug"), Some("not a filter ===")] {
            let filter = log_filter(value);
            assert!(
                filter.would_enable("hyper", &tracing::Level::INFO),
                "{value:?}"
            );
            assert!(
                !filter.would_enable("hyper", &tracing::Level::DEBUG),
                "{value:?}"
            );
        }
    }
}
