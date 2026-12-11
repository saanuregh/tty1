import assert from "node:assert/strict";
import {
	closeView,
	goto,
	newView,
	route,
	waitFor,
	waitForSelector,
} from "./webview.js";

// New items: rows missing from the tab's baseline get a bold rank and the
// panel header counts them. A routed HN top list with eight rows (ids b1-b8)
// replaces the one-row fixture.
export async function checkSeen(base) {
	const view = await newView({
		origin: base,
		width: 1280,
		height: 900,
		serviceWorkers: "block",
	});
	const realVersions = (await (await fetch(`${base}/api/version`)).json())
		.versions;
	let hnVersion = realVersions.hn + 1;
	let ids = Array.from({ length: 8 }, (_, index) => `b${index + 1}`);
	await route(view, base, (request) => {
		const url = new URL(request.url);
		if (url.pathname === "/api/version")
			return {
				fulfill: {
					headers: {
						"content-type": "application/json",
						"cache-control": "no-store",
					},
					body: JSON.stringify({
						versions: { ...realVersions, hn: hnVersion },
					}),
				},
			};
		if (url.pathname.startsWith("/f/hn/top")) {
			const items = ids
				.map(
					(id) =>
						`<li class="story" data-id="${id}"><span class="story-title"><a href="${base}/?smoke=${id}" target="_blank" rel="noopener">item ${id}</a></span></li>`,
				)
				.join("");
			return {
				fulfill: {
					headers: {
						"content-type": "text/html",
						"x-data-version": String(hnVersion),
					},
					body: `<ol class="stories" data-for-page="top" data-loaded="true" data-version="${hnVersion}"><li class="empty-state">no stories</li>${items}</ol>`,
				},
			};
		}
	});
	const load = async () => {
		await goto(view, `${base}/?smoke=seen`);
		await waitForSelector(
			view,
			`.stories[data-for-page="top"][data-version="${hnVersion}"] .story`,
		);
		await waitForSelector(view, ".gh-panel .repo");
		await waitForSelector(view, ".reddit-panel .reddit-post");
	};
	const marks = () =>
		view.evaluate(`({
			ids: [...document.querySelectorAll(".is-new")].map((row) => row.dataset.id),
			counts: [...document.querySelectorAll(".new-count")].map((count) => count.hidden ? "" : count.textContent),
		})`);
	const seen = () => view.evaluate(`localStorage.getItem("tty1-seen")`);

	// first visit marks nothing
	await load();
	assert.deepEqual(
		await marks(),
		{ ids: [], counts: ["", "", ""] },
		"first visit should mark nothing",
	);

	// seeded baseline marks exactly the unseen rows and counts them
	await view.evaluate(`(() => {
		sessionStorage.clear();
		localStorage.setItem("tty1-seen", JSON.stringify({ "hn:top": ["b1", "b2", "b3"] }));
		return true;
	})()`);
	await load();
	const seeded = {
		ids: ["b4", "b5", "b6", "b7", "b8"],
		counts: ["5 new", "", ""],
	};
	assert.deepEqual(
		await marks(),
		seeded,
		"seeded baseline should mark the unseen rows",
	);

	// reload in the same tab keeps the marks
	await load();
	assert.deepEqual(await marks(), seeded, "reload should keep the marks");

	// a tab hidden 30 minutes starts over
	await view.evaluate(`(() => {
		sessionStorage.setItem("tty1-hidden-at", String(Date.now() - 31 * 60 * 1000));
		document.dispatchEvent(new Event("visibilitychange"));
		return true;
	})()`);
	assert.deepEqual(
		await marks(),
		{ ids: [], counts: ["", "", ""] },
		"a tab hidden 30 minutes should retake the baseline",
	);

	// a page reloaded after 30 minutes hidden starts over too (a discarded tab
	// reloads without a visibilitychange)
	await view.evaluate(`(() => {
		sessionStorage.clear();
		localStorage.setItem("tty1-seen", JSON.stringify({ "hn:top": ["b1", "b2", "b3"] }));
		return true;
	})()`);
	await load();
	assert.deepEqual(await marks(), seeded, "seeded again");
	// A discarded tab gets no further events: swallow the hide that leaving
	// this page fires, so the old hidden time survives the reload.
	await view.evaluate(`(() => {
		document.addEventListener("visibilitychange", (event) => event.stopImmediatePropagation(), { capture: true });
		sessionStorage.setItem("tty1-hidden-at", String(Date.now() - 31 * 60 * 1000));
		return true;
	})()`);
	await load();
	assert.deepEqual(
		await marks(),
		{ ids: [], counts: ["", "", ""] },
		"a reload after 30 minutes hidden should retake the baseline",
	);

	// unreadable stored data counts as empty and is replaced
	await view.evaluate(`(() => {
		sessionStorage.clear();
		localStorage.setItem("tty1-seen", "{");
		return true;
	})()`);
	await load();
	const repaired = await seen();
	assert.ok(
		repaired !== "{" && JSON.parse(repaired ?? "{}")["hn:top"]?.includes("b8"),
		`unreadable stored data should be replaced: ${repaired}`,
	);

	// hidden tab does not record
	const before = await seen();
	assert.ok(
		JSON.parse(before ?? "{}")["hn:top"]?.includes("b8"),
		`a visible tab should record shown rows: ${before}`,
	);
	await view.evaluate(`(() => {
		Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
		return true;
	})()`);
	ids = ["b0", ...ids];
	hnVersion += 1;
	// pollVersion ignores calls within 5 s of the last one.
	await Bun.sleep(5100);
	await view.evaluate(`(window.dispatchEvent(new Event("online")), true)`);
	await waitForSelector(
		view,
		`.stories[data-for-page="top"][data-version="${hnVersion}"] .story`,
	);
	assert.equal(await seen(), before, "a hidden tab should not record");
	closeView(view);

	// On a phone only the pane on screen is seen; swiping records the next.
	const phone = await newView({
		origin: base,
		width: 390,
		height: 844,
		mobile: true,
		touch: true,
		serviceWorkers: "block",
	});
	await goto(phone, `${base}/?smoke=seen-phone`);
	await waitForSelector(phone, ".gh-panel .repo");
	const keys = () =>
		phone.evaluate(
			`Object.keys(JSON.parse(localStorage.getItem("tty1-seen") || "{}")).sort().join()`,
		);
	assert.equal(await keys(), "hn:top", "only the pane on screen is seen");
	await phone.evaluate(
		`(document.querySelector(".dashboard").scrollTo({ left: innerWidth }), true)`,
	);
	await waitFor(
		phone,
		`Object.keys(JSON.parse(localStorage.getItem("tty1-seen") || "{}")).some((key) => key.startsWith("gh:"))`,
	);
	closeView(phone);

	// A phone reopened on its saved pane records that pane, not the first.
	const saved = await newView({
		origin: base,
		width: 390,
		height: 844,
		mobile: true,
		touch: true,
		serviceWorkers: "block",
	});
	await goto(saved, `${base}/?smoke=seen-saved`);
	await saved.evaluate(`(() => {
		localStorage.clear();
		sessionStorage.clear();
		localStorage.setItem("tty1", JSON.stringify({ panel: 2 }));
		return true;
	})()`);
	await goto(saved, `${base}/?smoke=seen-saved`);
	await waitForSelector(saved, ".reddit-panel .reddit-post");
	await waitFor(saved, `localStorage.getItem("tty1-seen") !== null`);
	assert.equal(
		await saved.evaluate(
			`Object.keys(JSON.parse(localStorage.getItem("tty1-seen") || "{}")).sort().join()`,
		),
		"reddit:all",
		"only the saved pane is seen",
	);
	closeView(saved);
}
