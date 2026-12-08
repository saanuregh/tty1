import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { cp, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
	assertAccessible,
	attr,
	closeAllViews,
	closeView,
	count,
	focus,
	isVisible,
	newView,
	route,
	selectOption,
	setOffline,
	text,
	waitFor,
	waitForSelector,
} from "./browser/webview.js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const binary = path.join(root, "target", "debug", "tty1");
const port = 3987;
const base = `http://127.0.0.1:${port}`;
const stateDir = await mkdtemp(path.join(tmpdir(), "tty1-browser-"));
await cp(path.join(root, "tests", "fixtures", "state"), stateDir, {
	recursive: true,
});

const server = spawn(binary, [], {
	env: {
		...process.env,
		PORT: String(port),
		STATE_DIR: stateDir,
		DISABLE_SCRAPERS: "1",
		DISABLE_REDDIT: "1",
		RUST_LOG: "error",
	},
	stdio: ["ignore", "pipe", "pipe"],
});
let serverError = "";
server.stderr.on("data", (chunk) => {
	serverError += chunk.toString();
});

async function waitForHealth() {
	const deadline = Date.now() + 15000;
	while (Date.now() < deadline) {
		if (server.exitCode !== null) {
			throw new Error(`server exited early:\n${serverError}`);
		}
		try {
			const response = await fetch(`${base}/api/health`);
			if (response.status === 200) return;
		} catch {}
		await new Promise((resolve) => setTimeout(resolve, 100));
	}
	throw new Error(`server did not become healthy:\n${serverError}`);
}

// Bun.WebView has no network-idle wait; navigation resolves on load, then
// this lets hydration fetches settle.
async function goto(view, url) {
	await view.navigate(url);
	await Bun.sleep(500);
}
// Waits out colour transitions so axe never sees a half-faded button.
const setTheme = (view, theme) =>
	view.evaluate(`(() => {
		document.documentElement.dataset.theme = "${theme}";
		getComputedStyle(document.body).color;
		return Promise.all(document.getAnimations().map((a) => a.finished)).then(() => true);
	})()`);

try {
	await waitForHealth();
	const errors = [];
	const page = await newView({
		origin: base,
		width: 1280,
		height: 900,
		errors,
	});

	await goto(page, base);
	await waitForSelector(page, ".dashboard");
	assert.equal(await page.evaluate("document.title"), "tty1");
	assert.equal(await attr(page, ".dashboard", "data-visible"), "3");

	// Only the selected HN page and selected GitHub period are in the raw
	// first paint; the browser may prefetch the other periods after hydration.
	const raw = await (await fetch(base)).text();
	assert.match(raw, /data-for-page="top" data-loaded="true"/);
	assert.doesNotMatch(raw, /data-for-page="newest" data-loaded/);
	assert.equal(
		(raw.match(/data-for-lang="all" data-loaded="true"/g) || []).length,
		1,
	);

	assert.equal(
		await page.evaluate("fetch('/icon-192.png').then((r) => r.status)"),
		200,
	);
	assert.equal(
		await page.evaluate(
			"fetch('/api/health').then((r) => r.headers.get('cache-control'))",
		),
		"no-store",
	);
	assert.equal(
		await page.evaluate(
			"fetch('/manifest.json').then((r) => r.headers.get('cache-control'))",
		),
		"public, max-age=3600",
	);

	await setTheme(page, "light");
	await assertAccessible(page, "dashboard light");
	await setTheme(page, "dark");
	await assertAccessible(page, "dashboard dark");
	await setTheme(page, "light");

	// Switching to a placeholder fetches its fragment.
	await selectOption(page, ".hn-select", "newest");
	await waitForSelector(
		page,
		'.stories[data-for-page="newest"][data-loaded="true"]',
	);
	assert.equal(await count(page, '.stories[data-for-page="newest"] .story'), 1);

	// The fixture is old, so the list on screen badges its panel icon, with
	// the age on hover and "(stale)" for screen readers; a fresh list clears it.
	assert.deepEqual(
		await page.evaluate(`(() => {
			const panel = document.querySelector(".hn-panel");
			const icon = panel.querySelector(".source-icon");
			return {
				stale: panel.classList.contains("stale"),
				badge: getComputedStyle(icon, "::after").content,
				title: icon.title.startsWith("Stale: updated"),
				label: getComputedStyle(panel.querySelector(".stale-label")).display,
			};
		})()`),
		{ stale: true, badge: '""', title: true, label: "block" },
	);
	await page.evaluate(
		`(document.querySelector('.stories[data-for-page="newest"]').dataset.fetched = String(Math.floor(Date.now() / 1000)), true)`,
	);
	await selectOption(page, ".hn-select", "newest");
	assert.deepEqual(
		await page.evaluate(`(() => {
			const panel = document.querySelector(".hn-panel");
			return {
				stale: panel.classList.contains("stale"),
				badge: getComputedStyle(panel.querySelector(".source-icon"), "::after").content,
				title: panel.querySelector(".source-icon").hasAttribute("title"),
				label: getComputedStyle(panel.querySelector(".stale-label")).display,
			};
		})()`),
		{ stale: false, badge: "none", title: false, label: "none" },
	);
	await page.click('.tab-labels label[for="gh-tab-weekly"]');
	await waitForSelector(
		page,
		'.tab-content.active ol.repos[data-for-lang="all"][data-loaded="true"]',
	);

	// Settings interactions.
	await goto(page, `${base}/settings`);
	await waitForSelector(page, ".settings-grid");
	await page.click('.theme-btn[data-theme="light"]');
	assert.equal(
		await page.evaluate("document.documentElement.dataset.theme"),
		"light",
	);
	assert.equal(
		await attr(page, '.theme-btn[data-theme="light"]', "aria-pressed"),
		"true",
	);
	assert.equal(
		await attr(page, 'meta[name="theme-color"]', "content"),
		"#f5f5f5",
	);
	assert.match(
		await page.evaluate("document.querySelector('.share-url').value"),
		/hn=newest/,
	);

	const settingsEtag = await page.evaluate(
		"fetch('/settings').then((r) => r.headers.get('etag'))",
	);
	assert.ok(settingsEtag, "settings response should carry an ETag");
	assert.equal(
		await page.evaluate(
			`fetch("/settings", { headers: { "If-None-Match": ${JSON.stringify(settingsEtag)} } }).then((r) => r.status)`,
		),
		304,
	);

	// The checkbox is visually hidden but must remain keyboard focusable.
	const firstSubredditChecked = () =>
		page.evaluate("document.querySelector('.sub-check').checked");
	const wasChecked = await firstSubredditChecked();
	await focus(page, ".sub-check");
	await page.press("Space");
	assert.equal(await firstSubredditChecked(), !wasChecked);
	await page.press("Space");

	const order = () =>
		page.evaluate(
			"[...document.querySelectorAll('.panel-toggle')].map((button) => button.dataset.panel)",
		);
	await assertAccessible(page, "settings light");
	await setTheme(page, "dark");
	await assertAccessible(page, "settings dark");
	await setTheme(page, "light");

	// Not fresh: clearing the shared profile here would wipe the main view's
	// storage and service worker, which later steps still use.
	const noJsPage = await newView({
		origin: base,
		javaScriptEnabled: false,
		fresh: false,
	});
	await goto(noJsPage, `${base}/settings`);
	assert.equal(await isVisible(noJsPage, ".settings-grid"), false);
	assert.equal(await isVisible(noJsPage, ".noscript-msg"), true);
	closeView(noJsPage);

	assert.deepEqual(await order(), ["hn", "gh", "reddit"]);
	await focus(page, '.panel-toggle[data-panel="gh"]');
	await page.press("ArrowUp");
	assert.deepEqual(await order(), ["gh", "hn", "reddit"]);
	await page.press("ArrowDown");
	assert.deepEqual(await order(), ["hn", "gh", "reddit"]);

	// Native details toggle, with no JavaScript handler.
	await goto(page, `${base}/?smoke=details`);
	await waitForSelector(page, ".tab-content.active .repo-desc");
	assert.equal(
		await attr(page, ".tab-content.active .repo-desc", "open"),
		null,
	);
	await page.click(".tab-content.active .repo-desc summary");
	assert.notEqual(
		await attr(page, ".tab-content.active .repo-desc", "open"),
		null,
	);

	// Custom Reddit and GitHub lists.
	await page.evaluate(`(() => {
		const profile = JSON.parse(localStorage.getItem("tty1") || "{}");
		profile.subs = ["dotnet", "docker"];
		profile.langs = ["Rust", "Go"];
		localStorage.setItem("tty1", JSON.stringify(profile));
		return true;
	})()`);
	await goto(page, `${base}/?smoke=custom`);
	await waitForSelector(
		page,
		'.reddit-posts[data-for-sub="all"][data-custom="true"]',
	);
	assert.equal(
		await count(page, '.reddit-posts[data-for-sub="all"] .reddit-post'),
		2,
	);
	assert.equal(
		await page.evaluate(
			"fetch('/f/reddit/all?subs=ClaudeAI').then((r) => r.status)",
		),
		200,
	);

	// A private custom fragment is cached by the browser-local service worker
	// and remains available after going offline.
	await page.evaluate("navigator.serviceWorker.ready.then(() => true)");
	await Bun.sleep(300);
	await setOffline(page, true);
	await page.reload();
	await waitForSelector(
		page,
		'.reddit-posts[data-for-sub="all"][data-custom="true"]',
		{ timeout: 10000 },
	);
	assert.equal(
		await count(page, '.reddit-posts[data-for-sub="all"] .reddit-post'),
		2,
	);
	await setOffline(page, false);

	await selectOption(page, ".lang-select", "mine");
	await waitForSelector(
		page,
		'.tab-content.active .repos[data-for-lang="mine"][data-custom="true"]',
	);
	assert.ok(
		(await count(page, '.repos[data-for-lang="mine"] .repo')) > 0,
		"custom GitHub list should be non-empty",
	);

	// Mobile panel navigation.
	await page.resize(390, 844);
	await goto(page, `${base}/?smoke=mobile`);
	await waitForSelector(page, ".dashboard");
	await waitForSelector(page, ".settings-link");
	await page.click(".dot-gh");
	await Bun.sleep(800);
	assert.ok(
		(await page.evaluate("document.querySelector('.dashboard').scrollLeft")) >
			0,
		"swipe dot should scroll the dashboard",
	);
	assert.equal(await attr(page, ".dot-gh", "aria-current"), "true");
	// The next views clear the shared profile, which would abort a service
	// worker registration still running in this view. Let it finish, then
	// close the view, as its Playwright context used to be isolated.
	await page.evaluate("navigator.serviceWorker.ready.then(() => true)");
	closeView(page);

	// Mobile layout: nothing widens the layout viewport, every panel header
	// sits at the same height, and the fixed footer and dots stay on screen
	// without covering the end of a list.
	const mobilePage = await newView({
		origin: base,
		width: 390,
		height: 844,
		mobile: true,
		touch: true,
	});
	await goto(mobilePage, `${base}/?smoke=mobile-layout`);
	const mobileLayout = await mobilePage.evaluate(`(() => {
		const footer = document.querySelector(".last-updated");
		const footerRect = footer.getBoundingClientRect();
		const visibleList = [
			...document.querySelectorAll(".hn-panel ol.stories"),
		].find((list) => list.style.display !== "none");
		return {
			width: window.innerWidth,
			headerTops: [...document.querySelectorAll(".panel-header")].map(
				(header) => header.getBoundingClientRect().top,
			),
			footerText: footer.innerText.trim(),
			footerInside: footerRect.right <= window.innerWidth,
			listPadding: Number.parseFloat(
				getComputedStyle(visibleList).paddingBottom,
			),
		};
	})()`);
	assert.equal(mobileLayout.width, 390, "mobile layout viewport width");
	assert.equal(
		new Set(mobileLayout.headerTops).size,
		1,
		`panel headers misaligned: ${mobileLayout.headerTops}`,
	);
	// Panel icons carry the stale badge, so the phone footer shows only the
	// settings link beside the swipe dots.
	assert.equal(mobileLayout.footerText, "settings");
	assert.ok(mobileLayout.footerInside, "footer should be inside the viewport");
	assert.ok(
		mobileLayout.listPadding >= 60,
		`list bottom padding ${mobileLayout.listPadding}`,
	);
	closeView(mobilePage);

	// Going offline shows a small icon, on desktop in the margin above the
	// panels and on mobile beside the swipe dots, without moving or covering
	// anything.
	for (const [label, options] of [
		["desktop", { width: 1280, height: 900 }],
		["mobile", { width: 390, height: 844, mobile: true, touch: true }],
	]) {
		const offlinePage = await newView({ origin: base, ...options });
		await goto(offlinePage, `${base}/?smoke=offline`);
		const dashboardRect = () =>
			offlinePage.evaluate(
				"JSON.stringify(document.querySelector('.dashboard').getBoundingClientRect())",
			);
		const onlineRect = await dashboardRect();
		await setOffline(offlinePage, true);
		await waitForSelector(offlinePage, ".offline-indicator:not(.is-hidden)");
		await Bun.sleep(400);
		assert.equal(
			await dashboardRect(),
			onlineRect,
			`${label}: offline moved the dashboard`,
		);
		const placement = await offlinePage.evaluate(`((isMobile) => {
			const indicator = document.querySelector(".offline-indicator");
			const rect = indicator.getBoundingClientRect();
			const overlaps = (selector) =>
				[...document.querySelectorAll(selector)].some((element) => {
					const other = element.getBoundingClientRect();
					return (
						other.width > 0 &&
						rect.left < other.right &&
						rect.right > other.left &&
						rect.top < other.bottom &&
						rect.bottom > other.top
					);
				});
			return {
				onScreen:
					rect.top >= 0 &&
					rect.left >= 0 &&
					rect.bottom <= window.innerHeight &&
					rect.right <= window.innerWidth,
				small: rect.width <= 20 && rect.height <= 20,
				clear: isMobile
					? !overlaps(".swipe-dot:not(.dot-hidden), .last-updated")
					: !overlaps(".panel, .last-updated"),
				label: indicator.getAttribute("aria-label"),
			};
		})(${label === "mobile"})`);
		assert.deepEqual(
			placement,
			{ onScreen: true, small: true, clear: true, label: "offline" },
			`${label}: offline indicator placement`,
		);
		closeView(offlinePage);
	}

	// A list that is still loading shows skeleton rows that fill the panel;
	// fragments are delayed and the service worker is blocked so the routed
	// delay applies.
	const slowPage = await newView({
		origin: base,
		width: 1280,
		height: 900,
		serviceWorkers: "block",
	});
	let releaseShow;
	const showReleased = new Promise((resolve) => {
		releaseShow = resolve;
	});
	await route(slowPage, base, async (request) => {
		if (new URL(request.url).pathname.startsWith("/f/hn/show"))
			await showReleased;
	});
	// The idle prefetch may already be waiting on this request; selecting the
	// page then shows that pending load.
	await slowPage.navigate(`${base}/?smoke=skeleton`);
	await selectOption(slowPage, ".hn-select", "show");
	const loadingList = '.stories[data-for-page="show"]';
	await waitForSelector(slowPage, `${loadingList}[data-loading]`);
	assert.equal(await attr(slowPage, loadingList, "aria-busy"), "true");
	assert.ok(
		await slowPage.evaluate(`((list) =>
			Number.parseFloat(getComputedStyle(list, "::after").height) > 200 &&
			getComputedStyle(list, "::after").content === '""')(
			document.querySelector(${JSON.stringify(loadingList)}))`),
		"loading list should show skeleton rows",
	);
	releaseShow();
	await waitForSelector(
		slowPage,
		'.stories[data-for-page="show"][data-loaded="true"] .story',
	);
	assert.equal(await attr(slowPage, loadingList, "aria-busy"), null);
	closeView(slowPage);

	// Background refresh: a refreshed list keeps its scroll position, a failed
	// refresh is retried, and a poll catches up a list left behind.
	const refreshPage = await newView({
		origin: base,
		width: 1280,
		height: 600,
		serviceWorkers: "block",
	});
	let servedVersion = 0;
	let ghVersion = 0;
	let redditVersion = 0;
	let failNextTop = false;
	const otherFragments = [];
	await route(refreshPage, base, (request) => {
		const url = new URL(request.url);
		if (/^\/f\/(gh|reddit)\//.test(url.pathname))
			otherFragments.push(url.pathname);
		if (url.pathname === "/api/version")
			return {
				fulfill: {
					headers: {
						"content-type": "application/json",
						"cache-control": "no-store",
					},
					body: JSON.stringify({
						etag: "smoke",
						last_fetched: servedVersion,
						versions: {
							hn: servedVersion,
							gh: ghVersion,
							reddit: redditVersion,
						},
					}),
				},
			};
		if (url.pathname.startsWith("/f/hn/top")) {
			if (failNextTop) {
				failNextTop = false;
				return { abort: true };
			}
			const version = url.searchParams.get("v");
			const items = Array.from(
				{ length: 30 },
				(_, index) =>
					`<li class="story"><span class="story-title"><a href="#">item ${index} v${version}</a></span><div class="story-meta">meta</div></li>`,
			).join("");
			return {
				fulfill: {
					headers: {
						"content-type": "text/html",
						"x-data-version": String(servedVersion),
					},
					body: `<ol class="stories" data-for-page="top" data-loaded="true" data-version="${version}">${items}</ol>`,
				},
			};
		}
	});
	await goto(refreshPage, `${base}/?smoke=refresh`);
	const ageText = await text(refreshPage, ".last-updated");
	for (const label of ["HN", "GH", "Reddit"])
		assert.ok(ageText.includes(label), `footer should show ${label} age`);
	const baseVersion = Number(
		await attr(refreshPage, '.provider-age[data-provider="hn"]', "data-ts"),
	);
	servedVersion = baseVersion;
	ghVersion = Number(
		await attr(refreshPage, '.provider-age[data-provider="gh"]', "data-ts"),
	);
	redditVersion = Number(
		await attr(refreshPage, '.provider-age[data-provider="reddit"]', "data-ts"),
	);
	// Startup loads the current language in every period tab; let those land
	// before counting GitHub and Reddit requests.
	await waitFor(
		refreshPage,
		`document.querySelectorAll('.gh-tabs .repos[data-for-lang="all"][data-loaded="true"]').length === document.querySelectorAll(".gh-tabs .tab-content").length`,
	);
	otherFragments.length = 0;
	const topList = '.stories[data-for-page="top"]';
	const topListScroll = () =>
		refreshPage.evaluate(
			`document.querySelector(${JSON.stringify(topList)}).scrollTop`,
		);
	// pollVersion is throttled to one request per 5 s.
	const poll = async () => {
		await Bun.sleep(5100);
		await refreshPage.evaluate(
			"(document.dispatchEvent(new Event('visibilitychange')), true)",
		);
	};

	servedVersion = baseVersion + 1;
	await poll();
	await waitForSelector(
		refreshPage,
		`${topList}[data-version="${baseVersion + 1}"]`,
	);
	await refreshPage.evaluate(
		`(document.querySelector(${JSON.stringify(topList)}).scrollTop = 400)`,
	);

	servedVersion = baseVersion + 2;
	failNextTop = true;
	await poll();
	await waitForSelector(
		refreshPage,
		`${topList}[data-version="${baseVersion + 2}"]`,
		{ timeout: 4000 },
	);
	assert.equal(
		await topListScroll(),
		400,
		"refresh should keep the list scroll position",
	);
	assert.equal(failNextTop, false, "the first refresh should have failed");

	await refreshPage.evaluate(
		`(document.querySelector(${JSON.stringify(topList)}).dataset.version = "1")`,
	);
	await poll();
	await waitForSelector(
		refreshPage,
		`${topList}[data-version="${baseVersion + 2}"]`,
		{ timeout: 3000 },
	);
	assert.deepEqual(
		otherFragments,
		[],
		"an HN version bump must not refetch GitHub or Reddit lists",
	);
	closeView(refreshPage);

	// Idle prefetch loads the other HN pages; focusing the subreddit select
	// loads the subreddits.
	const prefetchPage = await newView({
		origin: base,
		width: 1280,
		height: 900,
	});
	await goto(prefetchPage, `${base}/?smoke=prefetch`);
	for (const selector of [
		'.stories[data-for-page="newest"][data-loaded="true"]',
		'.stories[data-for-page="show"][data-loaded="true"]',
	])
		await waitForSelector(prefetchPage, selector, {
			state: "attached",
			timeout: 5000,
		});
	await focus(prefetchPage, ".subreddit-select");
	for (const sub of ["dotnet", "docker"])
		await waitForSelector(
			prefetchPage,
			`.reddit-posts[data-for-sub="${sub}"][data-loaded="true"]`,
			{ state: "attached", timeout: 5000 },
		);
	closeView(prefetchPage);

	const unexpected = errors.filter(
		(error) => !error.includes("ERR_INTERNET_DISCONNECTED"),
	);
	assert.deepEqual(unexpected, [], `browser errors:\n${unexpected.join("\n")}`);
	console.log("browser smoke: ok");
} finally {
	closeAllViews();
	if (server.exitCode === null) {
		server.kill("SIGTERM");
		await new Promise((resolve) => server.once("exit", resolve));
	}
	await rm(stateDir, { recursive: true, force: true });
}
