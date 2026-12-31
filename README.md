# tty1

A fast dashboard of trending Hacker News stories, GitHub repos, and Reddit posts on one page. Rust, server-rendered HTML, one small inline script, no tracking.

![screenshot](.github/screenshot.png)

## Features

- **Hacker News**: top, newest, and Show HN.
- **GitHub Trending**: daily, weekly, or monthly, filtered by language.
- **Reddit**: a curated set of programming subreddits.
- **Keyboard**: `h`/`l` or `1`-`3` panels, `j`/`k` items, `g`/`G` first/last, `f` filter, `Enter` open, `c` comments, `Space` description, `,` settings. Links open in a new tab; `Shift+Enter` and `Shift+C` open them in this one.
- **Settings**: theme (system, dark, light), which panels show and in what order, and which subreddits and languages to list; stored in the browser and shareable by URL. Each panel remembers its last filter.
- **Offline**: installable PWA; lists you have opened work offline.
- **Live**: the page updates itself when new data arrives.
- **New items**: rows you had not seen when you opened the tab get a bold rank, and each header counts them (`3 new`). A tab left in the background for 30 minutes starts over.

## Run

```sh
cargo run        # http://localhost:3000
mise run docker  # Docker: build and start; state kept in a volume
docker run --rm -p 3000:3000 -v tty1-state:/state ghcr.io/saanuregh/tty1:<version>
```

Images use floating tags (no digests), so each build picks up the latest security patches.

The image runs as uid `65532`. If you run it directly with a volume created by an older, root-owned image, fix the volume once:

```sh
docker run --rm -v tty1-state:/state busybox chown -R 65532:65532 /state
```

## Environment

All optional.

| Variable           | Default | Purpose                                           |
| ------------------ | ------- | ------------------------------------------------- |
| `PORT`             | `3000`  | Listen port                                       |
| `RUST_LOG`         | `info`  | Log level, e.g. `tty1=debug,info`                 |
| `STATE_DIR`        | `state` | Where the last snapshot and Reddit session live   |
| `REDDIT_PROXY`     | —       | Proxy for Reddit only (http/https/socks5/socks5h) |
| `DISABLE_REDDIT`   | —       | `1` skips the Reddit scraper                      |
| `DISABLE_SCRAPERS` | —       | `1` skips all scrapers                            |

Intervals, lists, and limits are constants in [`src/config.rs`](src/config.rs).

## API

| Endpoint                          | Returns                                                       |
| --------------------------------- | ------------------------------------------------------------- |
| `GET /`                           | Page with the selected lists                                  |
| `GET /settings`                   | Settings page                                                 |
| `GET /f/hn/{page}`                | One HN list                                                   |
| `GET /f/gh/{period}/{lang}`       | One GitHub list                                               |
| `GET /f/gh/{period}/mine?langs=…` | Merged GitHub list for chosen languages                       |
| `GET /f/reddit/{sub}`             | One subreddit list                                            |
| `GET /f/reddit/all?subs=…`        | Merged Reddit list for chosen subreddits                      |
| `GET /api/health`                 | `200 ok` (plus `stale <list> <age>` lines), `503` before data |
| `GET /api/version`                | Per-provider data versions for the update poll                |

## How it works

- Background tasks scrape HN, GitHub, and Reddit on their own schedules.
- Each list is pre-rendered and pre-compressed when its data changes; requests just pick an encoding.
- A failed fetch keeps that list's last good data. There are no retries.
- The last snapshot is saved to `STATE_DIR` and restored on start, so restarts paint real data at once.
- The page polls `/api/version` and swaps in only the lists that changed.

## Browser extension

`tty1` also ships as a Manifest V3 browser extension for **Chrome** and **Firefox** that replaces your New Tab page (and Firefox's Homepage and new windows) and connects to `https://tty1.sregh.dev` by default (configurable to any self-hosted `tty1` server in Settings):

- **Minimal permissions**: `storage`, `host_permissions` scoped only to `https://tty1.sregh.dev/*`, plus runtime `optional_host_permissions` granted only if you point Settings at a custom self-hosted server (no server CORS changes required).
- **Instant paint & offline cache**: caches fragments locally using the browser Cache API and sanitizes them on read, so new tabs paint immediately and keep working offline.
- **Cross-device sync**: syncs theme, panels, order, filters, and server URL via `storage.sync` while keeping cached feeds and seen items local.
- **Toolbar button**: focuses an open `tty1` tab in the current window or opens a new one.

Build or pack locally:

```sh
mise run ext-build   # unpacked builds in extension/dist/{chrome,firefox}
mise run ext-pack    # extension/dist/tty1-chrome-v*.zip and tty1-firefox-v*.xpi
mise run ext-test    # unit, artifact, and browser smoke + axe tests
```

- **Chrome**: open `chrome://extensions`, enable Developer mode, click **Load unpacked**, and select `extension/dist/chrome`.
- **Firefox**: open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…**, and select `extension/dist/firefox/manifest.json` (or install a signed `.xpi` from a release).

## Develop

Building needs [Bun](https://bun.sh/): `build.rs` bundles the frontend with it. `mise install` provides the pinned version; set `BUN` to use another binary.

```sh
cargo test                 # unit tests
cargo test -- --ignored    # live HTTP tests (Reddit may 403/429)
mise run lint              # Docker tool version checks, type check, Biome, Clippy
mise run browser-test      # browser smoke + accessibility test (needs Chrome)
mise run ext-test          # extension unit, artifact, and browser smoke + axe test
```

Frontend source is in `src/static/js/` and `src/static/css/`; each page's entry file (`dashboard`, `settings`) imports the rest. The browser test finds Chrome on `PATH` or via `CHROME_PATH`, and downloads a pinned, hash-checked axe-core.

## Credits

Inspired by [hackertab.dev](https://github.com/medyo/hackertab.dev). Source icons from [Simple Icons](https://simpleicons.org/); favicon from [Lucide](https://lucide.dev/).

## License

[MIT](LICENSE)
