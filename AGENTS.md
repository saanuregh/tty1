# AGENTS.md

User-facing overview, env vars, and API: [README.md](README.md).

## Commands

```sh
cargo run                  # dev server on :3000
cargo test                 # unit tests
cargo test -- --ignored    # live HTTP tests
mise run fmt-check         # pre-commit (hk) runs this
mise run lint              # pre-commit (hk) runs this: Docker tool versions, bun check (web + ext + worker), biome, clippy
mise run browser-test      # Bun.WebView smoke + axe test; needs Chrome
mise run ext-build         # build unpacked Chrome and Firefox MV3 extensions into extension/dist/
mise run ext-pack          # build and pack Chrome .zip and Firefox .xpi archives
mise run ext-test          # extension unit, artifact, and Bun.WebView smoke + axe tests
cargo build --release --features vendored-tls  # static OpenSSL, used by Docker
```

Biome config must stay `biome.jsonc`; Biome reads `biome.json` as strict JSON.

## Layout

- `src/main.rs`: startup, log filter, state restore, graceful shutdown, `healthcheck` (Docker), and `export-extension` (Chrome/Firefox extension HTML/bootstrap/manifest export).
- `src/export.rs`: writes `newtab.html`, `settings.html`, `bootstrap.js`, and Chrome/Firefox MV3 manifests from Maud and `Cargo.toml`.
- `src/config.rs`: all constants, and the only file that reads env.
- `src/routes/`: router, security headers, `/api/*` (`mod.rs`); pages, `/f/` fragments, request parsing, static files.
- `src/cache.rs`: `ArcSwap` snapshots of data, shell, and fragments; compression; ETags; `Provider`.
- `src/worker.rs`: one scrape loop per provider plus a 1-minute shell refresher.
- `src/merge.rs`, `src/list_age.rs`, `src/state.rs`: per-key merge, per-list stale times, persisted state.
- `src/providers/`: HN, GitHub, Reddit (+ `reddit_auth.rs`) clients. `src/client.rs`: HTTP clients.
- `src/render/`: Maud templates for the dashboard page (`dashboard.rs`), its rows and fragments (`items.rs`), settings, shell.
- `src/static/js/*.ts`, `src/static/css/*.css` (entries `dashboard.ts`/`.css` and `settings.ts`/`.css` import the rest): frontend source. `build.rs` bundles it with Bun into `OUT_DIR` whenever `src/static/js/` or `src/static/css/` changes (Bun from `BUN`, else `PATH`; Cargo does not notice a `PATH` change).
- `src/static/sw.js`: service worker. `src/csp.rs`: CSP hashes of the inline bundles.
- `extension/`: server-backed Chrome & Firefox MV3 browser extension (`src/core/`, `src/background/`, `src/pages/`, `scripts/`, `icons/`, `test/`). Reuses `src/static/{js,css,icons}` through the `Source` seam (`src/static/js/source.ts`) and Rust-exported HTML shells.
- `tests/browser-smoke.js` + `tests/fixtures/state/feed.json`: browser test; it starts the server and runs the checks in `tests/browser/` (one module per area, helpers in `webview.js`).

## Rules that are easy to break

- **Readers never block.** Shared state is `Arc<ArcSwap<_>>`. Writers store fragments before the shell, so a client that sees a new version can fetch matching fragments.
- **Extension parity and safety.** Extension HTML shells and `bootstrap.js` are derived from Rust via `tty1 export-extension`; `Shell::Server` output and `csp.rs` hashes must stay unchanged. Keep `extension/src/` free of `innerHTML`/`outerHTML` (use `DOMParser` + allowlist DOM cloning with `createElementNS` for SVG `.lang-dot` nodes) and keep `extension/src/core/` + `extension/src/background/` DOM-free (`extension/tsconfig.worker.json`).
- **Per-key last-good data.** Providers return `HashMap<K, Result<Vec<V>, FetchError>>`; `merge::merge_keyed` keeps the old value for keys that failed. An empty HN page is `FetchError::EmptyPage`, not data. No request retries.
- **Snapshot writes** go under `SNAPSHOT_WRITE_LOCK`. Disk writes go to the `state-writer` thread (temp file, fsync, rename). Persisted types are separate mirrors (`PersistedHnStory`, `PersistedRedditPost`). Bad or old state logs and starts cold; a save failure never crashes a scrape.
- **Per-list times.** `list_fetched` is stamped only for keys that succeeded (`list_age::stamp`). List keys are lowercase (`cache::hn_key`/`gh_key`/`reddit_key`). Footer ages stay per provider because they are the client's data versions.
- **Reddit** uses the Android app's anonymous OAuth (`reddit_auth.rs`) against `oauth.reddit.com`, fetches a random subset each cycle (`reddit::plan_cycle`), and derives `all` after the merge (`reddit::build_all_view`).
- **Proxy is Reddit-only.** The direct client calls `.no_proxy()`; only `REDDIT_PROXY` is read.
- **TLS must be OpenSSL.** Reddit and GitHub block rustls fingerprints. The direct client sends Chrome headers; the Reddit client does not.
- **Service worker** handles `/` only for `navigate` requests, so the `/api/version` poll is never served from cache.
- **No inline styles or unhashed scripts.** CSP hashes each inline bundle at startup.
- **Floating container base tags.** Do not pin container base images by digest or patch version; keep floating major.minor or rolling tags (such as `rust:1.100-slim-trixie`, `oven/bun:1.4-slim`, `gcr.io/distroless/cc-debian13:nonroot`), because frequent security vulnerabilities make automatic patch pickup easier.

## Conventions

- HTML is Maud. Frontend is strict TypeScript, no framework, no runtime dependency.
- Live provider tests are `#[ignore = "live HTTP"]`; parsing and merge logic get unit tests.

## Common tasks

- Add a subreddit, GitHub language, or HN page: append to `REDDIT_SUBREDDITS`, `GITHUB_LANGUAGES`, or `HN_PAGES` in `config.rs`. Keys and UI follow.
- Add a provider: follow an existing one through `providers/`, `DataSnapshot` and `Provider` in `cache.rs`, `state.rs`, `worker.rs` (merge + `list_age::stamp` + `stale_after`), fragment renderer and `/f/` route, the dashboard panel, `PROVIDERS` in `fragments.ts`, and `LISTS` and `listKey` in `seen.ts`.
