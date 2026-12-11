import assert from "node:assert/strict";
import {
	attr,
	closeView,
	focus,
	goto,
	newView,
	route,
	text,
	waitFor,
	waitForSelector,
} from "./webview.js";

// Skeleton rows while loading, and background refresh, retry, and catch-up.
export async function checkLoadingAndRefresh(base) {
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
	await slowPage.click('.segments label[for="hn-page-show"]');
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
}

// Idle prefetch of HN pages and subreddits.
export async function checkPrefetch(base) {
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
}
