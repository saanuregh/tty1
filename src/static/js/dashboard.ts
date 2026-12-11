import {
	$,
	followSystemTheme,
	load,
	refreshTimes,
	SELECTORS,
	syncViewCookie,
	update,
} from "./common.ts";
import {
	applyFilters,
	prefetchLanguages,
	prefetchSubreddits,
	prefetchWhenIdle,
} from "./filters.ts";
import {
	setListSwapListener,
	setVersionListener,
	tellSwVersions,
} from "./fragments.ts";
import { initKeyboard, resetFocus, restoreFocus } from "./keyboard.ts";
import { initPolling, pollVersion } from "./polling.ts";
import { applyProfile, applyUrlProfile } from "./profile.ts";
import { initSeen, markNew, markShownLists, recordShown } from "./seen.ts";
import { initSwipe } from "./swipe.ts";

setVersionListener(applyFilters);
setListSwapListener((list) => {
	restoreFocus();
	markNew(list);
	recordShown(list);
});
applyUrlProfile();

const state = load();
for (const selector of SELECTORS) {
	const element = $<HTMLSelectElement>(`.${selector}`);
	const value = state[selector];
	if (
		element &&
		value &&
		Array.from(element.options).some((option) => option.value === value)
	)
		element.value = value;
}
applyProfile();
// Scrolls a phone to its saved pane first, so only that pane is seen.
initSwipe();
initSeen();
applyFilters();
markShownLists();
refreshTimes();
syncViewCookie();

initKeyboard();
followSystemTheme();

document.addEventListener("change", () => {
	update((profile) => {
		const selected = $<HTMLInputElement>('[name="gh-tab"]:checked');
		if (selected) profile.gh = selected.id;
		const page = $<HTMLInputElement>('[name="hn-page"]:checked');
		if (page) profile["hn-select"] = page.value;
		for (const selector of SELECTORS) {
			const element = $<HTMLSelectElement>(`.${selector}`);
			if (element) profile[selector] = element.value;
		}
	});
	applyFilters();
	markShownLists();
	resetFocus();
	syncViewCookie();
});

const languageSelect = $<HTMLSelectElement>(".lang-select");
if (languageSelect) {
	languageSelect.addEventListener("focus", prefetchLanguages);
	languageSelect.addEventListener("pointerdown", prefetchLanguages);
}
const subredditSelect = $<HTMLSelectElement>(".subreddit-select");
if (subredditSelect) {
	subredditSelect.addEventListener("focus", prefetchSubreddits);
	subredditSelect.addEventListener("pointerdown", prefetchSubreddits);
}

// A stale shell served by the service worker should not wait a full poll
// interval before comparing versions.
void pollVersion();
tellSwVersions();
initPolling();
prefetchWhenIdle();
