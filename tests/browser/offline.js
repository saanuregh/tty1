import assert from "node:assert/strict";
import {
	closeView,
	goto,
	newView,
	setOffline,
	waitForSelector,
} from "./webview.js";

// The offline word in the status line and the bottom bar.
export async function checkOfflineWord(base) {
	// Offline shows the word "offline" (desktop: in the status line; mobile:
	// at the left of the bottom bar); nothing moves or fades.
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
		await waitForSelector(offlinePage, ".offline-text:not([hidden])");
		await Bun.sleep(400);
		assert.equal(
			await dashboardRect(),
			onlineRect,
			`${label}: offline moved the dashboard`,
		);
		const placement = await offlinePage.evaluate(`((isMobile) => {
			const word = document.querySelector(".offline-text");
			const rect = word.getBoundingClientRect();
			const footer = document.querySelector(".last-updated").getBoundingClientRect();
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
				inBar: rect.top >= footer.top && rect.bottom <= footer.bottom,
				clear: !overlaps(isMobile ? ".swipe-dot:not(.dot-hidden), .settings-link" : ".panel, .hints, .last-updated-label"),
				text: word.textContent,
				opacity: getComputedStyle(document.body).opacity,
			};
		})(${label === "mobile"})`);
		assert.deepEqual(
			placement,
			{
				onScreen: true,
				inBar: true,
				clear: true,
				text: "offline",
				opacity: "1",
			},
			`${label}: offline word placement`,
		);
		closeView(offlinePage);
	}
}
