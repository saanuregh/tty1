import assert from "node:assert/strict";
import {
	assertAccessible,
	attr,
	closeView,
	count,
	goto,
	selectOption,
	setOffline,
	setTheme,
	text,
	waitFor,
	waitForSelector,
} from "./webview.js";

// First paint, health and cache headers, themes, the HN segment, and the stale note.
export async function checkDashboard(page, base) {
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
			"fetch('/icon-maskable-512.png').then((r) => r.status)",
		),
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

	// HN segment switches the list and is restored on reload. Switching to a
	// placeholder fetches its fragment.
	await page.click('.segments label[for="hn-page-newest"]');
	await waitForSelector(
		page,
		'.stories[data-for-page="newest"][data-loaded="true"]',
	);
	assert.equal(await count(page, '.stories[data-for-page="newest"] .story'), 1);
	assert.equal(await text(page, ".hn-page label.active"), "newest");
	await goto(page, `${base}/?smoke=hn-page`);
	await waitForSelector(
		page,
		'.stories[data-for-page="newest"][data-loaded="true"]',
	);
	assert.equal(
		await page.evaluate("document.getElementById('hn-page-newest').checked"),
		true,
	);
	assert.equal(await text(page, ".hn-page label.active"), "newest");
	assert.equal(
		await page.evaluate(
			`[...document.querySelectorAll(".hn-panel ol.stories")].find((list) => list.style.display !== "none").dataset.forPage`,
		),
		"newest",
	);

	// Stale word shows the age: the fixture is old, so "stale <age>" shows
	// beside the name, with the age on hover; a fresh list hides it.
	const staleNote = () =>
		page.evaluate(`(() => {
			const panel = document.querySelector(".hn-panel");
			const note = panel.querySelector(".stale-text");
			return {
				shown: note.getClientRects().length > 0,
				text: /^stale \\d+(m|h|d|w|mo|y)$/.test(note.textContent),
				title: note.title.startsWith("Stale: updated"),
			};
		})()`);
	assert.deepEqual(await staleNote(), {
		shown: true,
		text: true,
		title: true,
	});
	await page.evaluate(`(() => {
		document.querySelector('.stories[data-for-page="newest"]').dataset.fetched = String(Math.floor(Date.now() / 1000));
		document.getElementById("hn-page-newest").dispatchEvent(new Event("change", { bubbles: true }));
		return true;
	})()`);
	assert.equal((await staleNote()).shown, false);
	await page.click('.segments label[for="gh-tab-weekly"]');
	await waitForSelector(
		page,
		'.tab-content.active ol.repos[data-for-lang="all"][data-loaded="true"]',
	);
}

// The details toggle, private custom lists cached for offline use, and the swipe dots. Closes the page.
export async function checkCustomListsAndSwipe(page, base) {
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
	// and remains available after changing filters (mutating cookies) and going offline.
	await page.evaluate("navigator.serviceWorker.ready.then(() => true)");
	await page.click('.segments label[for="hn-page-show"]');
	await waitForSelector(
		page,
		'.stories[data-for-page="show"][data-loaded="true"]',
	);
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

	await page.resize(390, 844);
	await goto(page, `${base}/?smoke=mobile`);
	await waitForSelector(page, ".dashboard");
	await waitForSelector(page, ".settings-link");
	await page.click(".dot-gh");
	await waitFor(page, "document.querySelector('.dashboard').scrollLeft > 0", {
		timeout: 5000,
	});
	await waitFor(
		page,
		`document.querySelector('.dot-gh').getAttribute('aria-current') === 'true'`,
		{ timeout: 5000 },
	);
	// The next views clear the shared profile, which would abort a service
	// worker registration still running here. Let it finish, then close.
	await page.evaluate("navigator.serviceWorker.ready.then(() => true)");
	closeView(page);
}
