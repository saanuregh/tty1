// Layout checks for the Console design: header fit, segment width, rank
// gutter, and the shared left edge of names and titles.
import assert from "node:assert/strict";
import { closeView, newView, waitForSelector } from "./webview.js";

const WIDTHS = [900, 1000, 1200, 1400, 1560, 1600, 1800, 1920, 2560];

// Every header fits its pane and no panel name is cut. The GitHub header is
// the widest: stale note, period, and the longest language selected.
const headerFit = (view) =>
	view.evaluate(`(() => {
		const select = document.querySelector(".lang-select");
		const longest = [...select.options].reduce((a, b) => (b.text.length > a.text.length ? b : a));
		select.value = longest.value;
		return [...document.querySelectorAll(".panel:not(.panel-hidden) .panel-header")].flatMap((header) => {
			const name = header.querySelector(".source-name");
			const last = [...header.children].filter((child) => child.getClientRects().length).at(-1);
			const right = header.getBoundingClientRect().right - Number.parseFloat(getComputedStyle(header).paddingRight);
			const problems = [];
			if (header.scrollWidth > header.clientWidth) problems.push("overflows");
			if (name.scrollWidth > name.clientWidth) problems.push("name cut");
			if (last.getBoundingClientRect().right > right + 0.5) problems.push("controls past the edge");
			const filters = [...header.querySelectorAll(".segments, select")];
			for (const [index, filter] of filters.entries()) {
				const next = filters[index + 1];
				const gap = next && next.getBoundingClientRect().left - filter.getBoundingClientRect().right;
				if (gap > Number.parseFloat(getComputedStyle(header).columnGap) + 0.5) problems.push("filters apart");
			}
			return problems.map((problem) => header.parentElement.getAttribute("aria-label") + ": " + problem);
		});
	})()`);

// Each pane's name starts where its titles start.
const nameOffsets = (view) =>
	view.evaluate(`[...document.querySelectorAll(".panel")].map((panel) => {
		const title = [...panel.querySelectorAll(".story-title, .repo-title, .reddit-post-title")]
			.find((element) => element.getClientRects().length);
		return panel.querySelector(".source-name").getBoundingClientRect().left - title.getBoundingClientRect().left;
	})`);

export async function checkLayout(base) {
	const view = await newView({ origin: base, width: 1600, height: 900 });
	await view.navigate(`${base}/?smoke=layout`);
	await waitForSelector(view, ".gh-panel .stale-text:not([hidden])");

	// The last pass shows "3 new" beside a stale note in every header.
	for (const font of ["default", "monospace", "default, 3 new"]) {
		if (font === "monospace")
			await view.evaluate(
				`(document.documentElement.style.setProperty("--font-mono", "monospace"), true)`,
			);
		if (font === "default, 3 new")
			await view.evaluate(`(() => {
				document.documentElement.style.removeProperty("--font-mono");
				for (const stale of document.querySelectorAll(".stale-text[hidden]")) {
					stale.textContent = "stale 1d";
					stale.hidden = false;
				}
				for (const count of document.querySelectorAll(".new-count")) {
					count.textContent = "3 new";
					count.hidden = false;
				}
				return true;
			})()`);
		for (const width of WIDTHS) {
			await view.resize(width, 900);
			await Bun.sleep(50);
			assert.deepEqual(
				await headerFit(view),
				[],
				`header fit at ${width}px, ${font} font`,
			);
			for (const offset of await nameOffsets(view))
				assert.ok(
					Math.abs(offset) < 1,
					`name and titles ${offset}px apart at ${width}px, ${font} font`,
				);
		}
	}
	await view.evaluate(
		`(document.documentElement.style.removeProperty("--font-mono"), true)`,
	);
	await view.resize(1600, 900);

	// Switching a segment does not change its group width.
	const groupWidth = () =>
		view.evaluate(
			`document.querySelector(".gh-period").getBoundingClientRect().width`,
		);
	const before = await groupWidth();
	await view.click('.segments label[for="gh-tab-monthly"]');
	assert.equal(await groupWidth(), before, "period group width changed");
	await view.click('.segments label[for="gh-tab-daily"]');

	// Rank 100 stays in its gutter: the rank text fits the column, and row
	// 100's title starts where row 1's does.
	const gutter = await view.evaluate(`(() => {
		const list = [...document.querySelectorAll(".reddit-posts")].find((element) => element.getClientRects().length);
		const row = list.querySelector(".reddit-post");
		while (list.querySelectorAll(".reddit-post").length < 100) list.append(row.cloneNode(true));
		const last = list.querySelectorAll(".reddit-post")[99];
		const probe = document.createElement("span");
		const rank = getComputedStyle(last, "::before");
		Object.assign(probe.style, {
			position: "absolute",
			fontFamily: rank.fontFamily,
			fontSize: rank.fontSize,
			fontWeight: "700",
			fontVariantNumeric: "tabular-nums",
		});
		probe.textContent = "100";
		document.body.append(probe);
		const result = {
			rankFits: probe.getBoundingClientRect().width <= Number.parseFloat(getComputedStyle(last).gridTemplateColumns) + 0.5,
			titlesAligned: Math.abs(last.querySelector(".reddit-post-title").getBoundingClientRect().left - row.querySelector(".reddit-post-title").getBoundingClientRect().left) < 1,
		};
		probe.remove();
		return result;
	})()`);
	assert.deepEqual(gutter, { rankFits: true, titlesAligned: true });
	closeView(view);
}
