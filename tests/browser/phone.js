import assert from "node:assert/strict";
import { closeView, goto, newView } from "./webview.js";

// Phone layout: header grid, alignment, and the bottom bar.
export async function checkPhoneLayout(base) {
	// Mobile layout: nothing widens the layout viewport, every panel header is
	// the 56px grid at the same height, names start where titles start, and
	// the bottom bar stays on screen without covering the end of a list.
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
		const title = visibleList.querySelector(".story-title");
		const dots = document.querySelector(".swipe-dots").getBoundingClientRect();
		return {
			width: window.innerWidth,
			headerTops: [...document.querySelectorAll(".panel-header")].map(
				(header) => header.getBoundingClientRect().top,
			),
			headerHeights: [...document.querySelectorAll(".panel-header")].map(
				(header) => header.getBoundingClientRect().height,
			),
			nameLeft: document.querySelector(".hn-link").getBoundingClientRect().left,
			titleLeft: title.getBoundingClientRect().left,
			footerText: footer.innerText.trim(),
			footerInside: footerRect.right <= window.innerWidth,
			listClear:
				visibleList.getBoundingClientRect().bottom <= dots.top + 0.5 &&
				dots.bottom <= window.innerHeight + 0.5,
		};
	})()`);
	assert.equal(mobileLayout.width, 390, "mobile layout viewport width");
	assert.equal(
		new Set(mobileLayout.headerTops).size,
		1,
		`panel headers misaligned: ${mobileLayout.headerTops}`,
	);
	assert.ok(
		mobileLayout.headerHeights.every((height) => height >= 56),
		`panel header heights: ${mobileLayout.headerHeights}`,
	);
	assert.ok(
		Math.abs(mobileLayout.nameLeft - mobileLayout.titleLeft) < 1,
		`name at ${mobileLayout.nameLeft}, titles at ${mobileLayout.titleLeft}`,
	);
	// Stale notes sit beside each name, so the bottom bar shows only the
	// settings link beside the swipe dots.
	assert.equal(mobileLayout.footerText, "settings");
	assert.ok(mobileLayout.footerInside, "footer should be inside the viewport");
	assert.ok(mobileLayout.listClear, "the bottom bar covers the list");

	// A stale note and "3 new" under every name: the header keeps its height,
	// nothing overflows, and the notes stay clear of the filters.
	const notesFit = await mobilePage.evaluate(`(() => {
		for (const stale of document.querySelectorAll(".stale-text")) {
			stale.textContent = "stale 1d";
			stale.hidden = false;
		}
		for (const count of document.querySelectorAll(".new-count")) {
			count.textContent = "3 new";
			count.hidden = false;
		}
		const overlaps = (a, b) =>
			a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
		return [...document.querySelectorAll(".panel-header")].flatMap((header) => {
			const label = header.parentElement.getAttribute("aria-label");
			const problems = [];
			const box = header.getBoundingClientRect();
			if (box.height !== ${mobileLayout.headerHeights[0]}) problems.push("height " + box.height);
			if (header.scrollWidth > header.clientWidth) problems.push("overflows");
			const notes = [...header.querySelectorAll(".panel-notes > :not([hidden])")].map((note) => note.getBoundingClientRect());
			if (notes.length !== 2) problems.push(notes.length + " notes shown");
			const filters = [...header.querySelectorAll(".segments, select")]
				.filter((filter) => filter.getClientRects().length)
				.map((filter) => filter.getBoundingClientRect());
			for (const note of notes) {
				if (note.left < box.left || note.right > box.right || note.bottom > box.bottom) problems.push("note outside the header");
				if (filters.some((filter) => overlaps(note, filter))) problems.push("note overlaps a filter");
			}
			return problems.map((problem) => label + ": " + problem);
		});
	})()`);
	assert.deepEqual(notesFit, [], "phone header with stale and 3 new");
	closeView(mobilePage);
}
