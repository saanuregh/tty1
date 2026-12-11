import assert from "node:assert/strict";
import {
	attr,
	closeView,
	focus,
	goto,
	newView,
	route,
	waitFor,
	waitForSelector,
} from "./webview.js";

// Keyboard: the cursor, filters, links, and jump keys.
export async function checkKeyboard(base) {
	// Keyboard: a routed HN top list with eight rows (ids a1-a8) replaces the
	// one-row fixture, so the cursor has rows to remember and a refresh can
	// move its item.
	const keysPage = await newView({
		origin: base,
		width: 1280,
		height: 900,
		serviceWorkers: "block",
	});
	const realVersions = (await (await fetch(`${base}/api/version`)).json())
		.versions;
	let keysHn = realVersions.hn + 1;
	let keysIds = Array.from({ length: 8 }, (_, index) => `a${index + 1}`);
	await route(keysPage, base, (request) => {
		const url = new URL(request.url);
		if (url.pathname === "/api/version")
			return {
				fulfill: {
					headers: {
						"content-type": "application/json",
						"cache-control": "no-store",
					},
					body: JSON.stringify({ versions: { ...realVersions, hn: keysHn } }),
				},
			};
		if (url.pathname.startsWith("/f/hn/top")) {
			const items = keysIds
				.map(
					(id) =>
						`<li class="story" data-id="${id}"><span class="story-title"><a href="${base}/?smoke=title-${id}" target="_blank" rel="noopener">item ${id}</a></span><div class="story-meta"><a class="comments" href="${base}/?smoke=comments-${id}" target="_blank" rel="noopener">0 comments</a></div></li>`,
				)
				.join("");
			return {
				fulfill: {
					headers: {
						"content-type": "text/html",
						"x-data-version": String(keysHn),
					},
					body: `<ol class="stories" data-for-page="top" data-loaded="true" data-version="${keysHn}"><li class="empty-state">no stories</li>${items}</ol>`,
				},
			};
		}
	});
	const loadKeysPage = async (url) => {
		await goto(keysPage, url);
		await waitForSelector(
			keysPage,
			`.stories[data-for-page="top"][data-version="${keysHn}"] .story`,
		);
	};
	const focusedId = () =>
		keysPage.evaluate(
			`document.querySelector(".focused")?.dataset.id ?? "none"`,
		);
	const activePanel = () =>
		keysPage.evaluate(
			`[...document.querySelectorAll(".panel.active-panel")].map((panel) => panel.getAttribute("aria-label")).join()`,
		);
	await loadKeysPage(`${base}/?smoke=keys`);

	// first j focuses row 1
	await keysPage.press("j");
	assert.equal(await focusedId(), "a1", "first j should focus row 1");

	// l then h returns to the same row
	await keysPage.press("j");
	await keysPage.press("j");
	await keysPage.press("l");
	assert.equal(await activePanel(), "GitHub Trending");
	assert.equal(await focusedId(), "fixture/daily-all", "l should focus row 1");
	await keysPage.press("h");
	assert.equal(await activePanel(), "Hacker News");
	assert.equal(await focusedId(), "a3", "h should return to the same row");

	// click activates a panel, without moving a cursor
	await keysPage.click(".reddit-panel .reddit-score");
	assert.equal(await activePanel(), "Reddit", "a click should activate");
	assert.equal(await focusedId(), "none", "a click should not place a cursor");
	await keysPage.press("j");
	assert.equal(
		await keysPage.evaluate(
			`Boolean(document.querySelector(".reddit-panel .focused"))`,
		),
		true,
	);

	// refresh keeps the cursor on the same item, also when it moves
	await keysPage.press("h");
	await keysPage.press("h");
	assert.equal(await focusedId(), "a3");
	keysIds = ["a0", ...keysIds];
	keysHn += 1;
	await Bun.sleep(5100);
	await keysPage.evaluate(
		"(document.dispatchEvent(new Event('visibilitychange')), true)",
	);
	await waitForSelector(
		keysPage,
		`.stories[data-for-page="top"][data-version="${keysHn}"] .story`,
	);
	assert.equal(
		await keysPage.evaluate(
			`document.querySelector('.stories[data-version="${keysHn}"] .focused')?.dataset.id ?? "none"`,
		),
		"a3",
		"refresh should keep the cursor on the same item",
	);

	// Untrusted events cover keys with modifiers. Returns defaultPrevented.
	const dispatchKey = (key, init = {}) =>
		keysPage.evaluate(`(() => {
			const event = new KeyboardEvent("keydown", { key: ${JSON.stringify(key)}, bubbles: true, cancelable: true, ...${JSON.stringify(init)} });
			(document.activeElement ?? document.body).dispatchEvent(event);
			return event.defaultPrevented;
		})()`);
	const activeElement = () =>
		keysPage.evaluate(
			`(() => { const element = document.activeElement; return element.id || element.className; })()`,
		);
	// Records link clicks and cancels them, so no tab opens.
	const recordClicks = () =>
		keysPage.evaluate(`(() => {
			window.smokeClicks = [];
			document.addEventListener("click", (event) => {
				const link = event.target.closest("a");
				if (!link) return;
				event.preventDefault();
				window.smokeClicks.push({ href: link.getAttribute("href"), target: link.target, ctrlKey: event.ctrlKey });
			}, true);
			return true;
		})()`);
	const clicks = () => keysPage.evaluate("window.smokeClicks");

	// f reaches period then language
	await keysPage.press("l");
	await keysPage.press("f");
	assert.equal(await activeElement(), "gh-tab-daily", "f should reach period");
	await keysPage.press("f");
	assert.equal(await activeElement(), "lang-select", "f should reach language");
	await keysPage.press("f");
	assert.equal(await activeElement(), "gh-tab-daily", "f should wrap");

	// j on a period radio switches period
	await keysPage.press("j");
	assert.equal(await activeElement(), "gh-tab-weekly");
	assert.equal(await attr(keysPage, ".tab-content.active", "id"), "gh-weekly");
	await keysPage.press("k");
	assert.equal(await attr(keysPage, ".tab-content.active", "id"), "gh-daily");
	await keysPage.press("Escape");

	// j after clicking a period label moves the cursor, not the period
	await keysPage.click('.segments label[for="gh-tab-weekly"]');
	await keysPage.press("j");
	assert.equal(await attr(keysPage, ".tab-content.active", "id"), "gh-weekly");
	await keysPage.click('.segments label[for="gh-tab-daily"]');
	await keysPage.press("Escape");

	// Enter and c click the title and comments links; with Shift they
	// navigate here
	await recordClicks();
	await keysPage.press("h");
	assert.equal(await focusedId(), "a3");
	await keysPage.press("Enter");
	await keysPage.press("c");
	assert.deepEqual(await clicks(), [
		{ href: `${base}/?smoke=title-a3`, target: "_blank", ctrlKey: false },
		{ href: `${base}/?smoke=comments-a3`, target: "_blank", ctrlKey: false },
	]);
	// Enter on a focused link opens that link, not the cursor row
	await focus(keysPage, '.story[data-id="a5"] a.comments');
	await keysPage.press("Enter");
	assert.equal((await clicks()).at(-1).href, `${base}/?smoke=comments-a5`);
	await keysPage.press("Escape");
	assert.equal(await focusedId(), "a3");
	await dispatchKey("Enter", { shiftKey: true });
	await waitFor(
		keysPage,
		`location.href === ${JSON.stringify(`${base}/?smoke=title-a3`)}`,
	);
	await loadKeysPage(`${base}/?smoke=keys`);
	await keysPage.press("j");
	await dispatchKey("C", { shiftKey: true });
	await waitFor(
		keysPage,
		`location.href === ${JSON.stringify(`${base}/?smoke=comments-a0`)}`,
	);
	await loadKeysPage(`${base}/?smoke=keys`);

	// c on a repo opens the repo link
	await recordClicks();
	await keysPage.press("l");
	await keysPage.press("c");
	assert.deepEqual(await clicks(), [
		{
			href: "https://github.com/fixture/daily-all",
			target: "_blank",
			ctrlKey: false,
		},
	]);

	// space toggles the description once, also when the summary has focus
	const descriptionOpen = () =>
		keysPage.evaluate(
			`document.querySelector(".gh-panel .focused details.repo-desc").open`,
		);
	await keysPage.press("Space");
	assert.equal(await descriptionOpen(), true, "space should open");
	await keysPage.press("Space");
	assert.equal(await descriptionOpen(), false, "space should close");
	await focus(keysPage, ".gh-panel .focused details.repo-desc summary");
	await keysPage.press("Space");
	assert.equal(await descriptionOpen(), true, "space on summary toggles once");
	await keysPage.press("Escape");

	// g, G, 1-3 move the cursor
	await keysPage.press("1");
	assert.equal(await activePanel(), "Hacker News");
	assert.equal(await focusedId(), "a0");
	await dispatchKey("G", { shiftKey: true });
	assert.equal(await focusedId(), "a8", "G should focus the last row");
	await keysPage.press("g");
	assert.equal(await focusedId(), "a0", "g should focus the first row");
	await keysPage.press("3");
	assert.equal(await activePanel(), "Reddit");
	assert.equal(
		await keysPage.evaluate(
			`Boolean(document.querySelector(".reddit-panel .focused"))`,
		),
		true,
	);
	await keysPage.press("2");
	assert.equal(await activePanel(), "GitHub Trending");

	// Ctrl+F and Ctrl+C are not captured
	assert.equal(await dispatchKey("f", { ctrlKey: true }), false, "Ctrl+F");
	assert.equal(await dispatchKey("c", { ctrlKey: true }), false, "Ctrl+C");
	assert.deepEqual(await clicks(), [
		{
			href: "https://github.com/fixture/daily-all",
			target: "_blank",
			ctrlKey: false,
		},
	]);
	closeView(keysPage);
}
