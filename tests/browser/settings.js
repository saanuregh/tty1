import assert from "node:assert/strict";
import {
	assertAccessible,
	attr,
	cdp,
	closeView,
	count,
	focus,
	goto,
	isVisible,
	newView,
	setTheme,
	waitFor,
	waitForSelector,
} from "./webview.js";

// The settings page: theme, share link, stored filters, checkboxes, accessibility, no-JS, and panel order.
export async function checkSettings(page, base) {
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
	// Settings has no HN page or period row; the share link carries hn and
	// period from the profile (newest and weekly, chosen on the dashboard).
	assert.equal(await count(page, ".hn-btn, .period-btn"), 0);
	const shareUrl = () =>
		page.evaluate("document.querySelector('.share-url').value");
	assert.match(await shareUrl(), /hn=newest/);
	assert.match(await shareUrl(), /period=weekly/);

	// A settings change keeps the stored HN page and period.
	const storedView = () =>
		page.evaluate(
			`(({ "hn-select": hn, gh }) => ({ hn, gh }))(JSON.parse(localStorage.getItem("tty1")))`,
		);
	await page.click('.panel-toggle[data-panel="reddit"]');
	assert.deepEqual(await storedView(), { hn: "newest", gh: "gh-tab-weekly" });
	await page.click('.panel-toggle[data-panel="reddit"]');
	assert.deepEqual(await storedView(), { hn: "newest", gh: "gh-tab-weekly" });

	// System theme follows the media query and stores no theme.
	const colorScheme = (value) =>
		cdp(page, "Emulation.setEmulatedMedia", {
			features: [{ name: "prefers-color-scheme", value }],
		});
	const themeState = () =>
		page.evaluate(`({
			theme: document.documentElement.dataset.theme,
			stored: JSON.parse(localStorage.getItem("tty1") || "{}").theme ?? null,
			active: document.querySelector(".theme-btn.active")?.dataset.theme,
		})`);
	await page.click('.theme-btn[data-theme="system"]');
	await colorScheme("dark");
	await goto(page, `${base}/settings`);
	assert.deepEqual(await themeState(), {
		theme: "dark",
		stored: null,
		active: "system",
	});
	await colorScheme("light");
	await goto(page, `${base}/settings`);
	assert.deepEqual(await themeState(), {
		theme: "light",
		stored: null,
		active: "system",
	});
	// It also follows a change while the page is open, then back.
	await colorScheme("dark");
	await waitFor(page, `document.documentElement.dataset.theme === "dark"`);
	await colorScheme("light");
	await waitFor(page, `document.documentElement.dataset.theme === "light"`);

	// After t on the dashboard (system is light here), the theme control
	// shows the chosen theme.
	await goto(page, `${base}/?smoke=theme-key`);
	await waitForSelector(page, ".dashboard");
	await page.press("t");
	await goto(page, `${base}/settings`);
	assert.deepEqual(await themeState(), {
		theme: "dark",
		stored: "dark",
		active: "dark",
	});
	await colorScheme("");
	await page.click('.theme-btn[data-theme="light"]');
	await setTheme(page, "light");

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

	// Settings must scroll on short / mobile viewports.
	await page.resize(390, 600);
	const scrollResult = await page.evaluate(`(() => {
		window.scrollTo(0, document.documentElement.scrollHeight);
		return {
			overflows: document.documentElement.scrollHeight > window.innerHeight,
			scrolled: window.scrollY > 0,
		};
	})()`);
	assert.deepEqual(scrollResult, { overflows: true, scrolled: true });
	await page.resize(1280, 900);

	// Select toggle deselects and reselects all languages.
	await page.click('.select-toggle[data-target="lang"]');
	assert.equal(
		await page.evaluate(
			"[...document.querySelectorAll('.lang-check')].some((c) => c.checked)",
		),
		false,
	);
	await page.click('.select-toggle[data-target="lang"]');
	assert.equal(
		await page.evaluate(
			"[...document.querySelectorAll('.lang-check')].every((c) => c.checked)",
		),
		true,
	);

	// Share URL with lowercase langs checks matching checkboxes on /settings.
	await goto(page, `${base}/?panels=hn,gh&langs=rust,go`);
	await waitForSelector(page, ".dashboard");
	assert.equal(await page.evaluate("window.location.search"), "");
	assert.equal(await attr(page, ".dashboard", "data-visible"), "2");
	await goto(page, `${base}/settings`);
	await waitForSelector(page, ".settings-grid");
	assert.deepEqual(
		await page.evaluate(
			"[...document.querySelectorAll('.lang-check:checked')].map((c) => c.value)",
		),
		["Rust", "Go"],
	);

	// Reset restores defaults.
	await page.click(".reset-btn");
	assert.equal(await page.evaluate("localStorage.getItem('tty1')"), null);
	assert.equal(
		await page.evaluate(
			"[...document.querySelectorAll('.panel-toggle.active')].length",
		),
		3,
	);
}
