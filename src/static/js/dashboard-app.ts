import {
	$,
	followSystemTheme,
	type Profile,
	refreshTimes,
	SELECTORS,
	setProfileHooks,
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
	setSource,
	setUseServiceWorker,
	setVersionListener,
} from "./fragments.ts";
import { initKeyboard, resetFocus, restoreFocus } from "./keyboard.ts";
import { initPolling, pollVersion } from "./polling.ts";
import { applyProfile, applyUrlProfile } from "./profile.ts";
import { initSeen, markNew, markShownLists, recordShown } from "./seen.ts";
import type { Source } from "./source.ts";
import { initSwipe } from "./swipe.ts";

export interface DashboardEnv {
	source: Source;
	onProfileSaved?: (profile: Profile) => void;
	onProfileCleared?: () => void;
	onRefresh?: () => void;
	useServiceWorker?: boolean;
	seenDwellMs?: number;
}

export interface DashboardHandle {
	reapply(): void;
	poll(): Promise<void>;
}

export function startDashboard(env: DashboardEnv): DashboardHandle {
	setSource(env.source);
	setUseServiceWorker(env.useServiceWorker ?? true);
	setProfileHooks({
		onSaved: env.onProfileSaved,
		onCleared: env.onProfileCleared,
	});

	setVersionListener(applyFilters);
	setListSwapListener((list) => {
		restoreFocus();
		markNew(list);
		recordShown(list);
	});
	applyUrlProfile();
	applyProfile();
	// Scrolls a phone to its saved pane first, so only that pane is seen.
	initSwipe();
	initSeen(env.seenDwellMs ?? 0);
	applyFilters();
	markShownLists();
	refreshTimes(document, false);

	initKeyboard({ onRefresh: env.onRefresh });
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

	// A stale shell served by the service worker (or cached in an extension)
	// should not wait a full poll interval before comparing versions.
	void pollVersion(true);
	initPolling();
	prefetchWhenIdle();

	return {
		reapply() {
			applyProfile();
			applyFilters();
			markShownLists();
		},
		poll: () => pollVersion(true),
	};
}
