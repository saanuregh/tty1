import { $, $$, attrValue, refreshStaleNotes } from "./common.ts";
import { dataVersion, ensureList } from "./fragments.ts";

let lastPrefetchedLangs = "";
let lastPrefetchedSubs = "";

export function panelVisible(list: Element): boolean {
	return !list.closest(".panel")?.classList.contains("panel-hidden");
}

function showList(selector: string, attribute: string, value: string): void {
	for (const list of $$(selector)) {
		const match = list.dataset[attribute] === value;
		list.style.display = match ? "block" : "none";
		if (match && panelVisible(list)) ensureList(list);
	}
}

export function prefetchLanguages(): void {
	const languageSelect = $<HTMLSelectElement>(".lang-select");
	const tab = $(".tab-content.active");
	if (!languageSelect || !tab || !panelVisible(tab)) return;
	const key = `${tab.id}:${dataVersion("gh")}`;
	if (lastPrefetchedLangs === key) return;
	lastPrefetchedLangs = key;
	const fetches: Promise<boolean>[] = [];
	for (const option of languageSelect.options) {
		if (option.value === "all" || option.value === "mine") continue;
		if (option.hidden || option.disabled) continue;
		const list = tab.querySelector<HTMLElement>(
			`.repos[data-for-lang="${attrValue(option.value)}"]`,
		);
		if (list) fetches.push(ensureList(list));
	}
	void Promise.all(fetches).then((results) => {
		if (results.some((ok) => !ok) && lastPrefetchedLangs === key)
			lastPrefetchedLangs = "";
	});
}

export function prefetchSubreddits(): void {
	const subredditSelect = $<HTMLSelectElement>(".subreddit-select");
	if (!subredditSelect) return;
	const key = String(dataVersion("reddit"));
	if (lastPrefetchedSubs === key) return;
	lastPrefetchedSubs = key;
	const fetches: Promise<boolean>[] = [];
	for (const option of subredditSelect.options) {
		if (option.value === "all" || option.hidden || option.disabled) continue;
		const list = $<HTMLElement>(
			`.reddit-posts[data-for-sub="${attrValue(option.value)}"]`,
		);
		if (list && panelVisible(list)) fetches.push(ensureList(list));
	}
	void Promise.all(fetches).then((results) => {
		if (results.some((ok) => !ok) && lastPrefetchedSubs === key)
			lastPrefetchedSubs = "";
	});
}

export function visibleLists(): HTMLElement[] {
	const lists: HTMLElement[] = [];
	for (const panel of $$(".panel:not(.panel-hidden)")) {
		const scope =
			panel.querySelector<HTMLElement>(".tab-content.active") ?? panel;
		for (const list of scope.querySelectorAll<HTMLElement>("ol")) {
			if (list.style.display !== "none") lists.push(list);
		}
	}
	return lists;
}

// Re-ensures only visible lists that are not yet loaded at the current version.
export function ensureVisibleLists(): void {
	for (const list of visibleLists()) ensureList(list);
}

// Loads the other HN pages so a page switch is served from the DOM instead of
// showing skeleton rows. GitHub needs no prefetch: applyFilters already loads
// the current language in every period tab.
export function prefetchWhenIdle(): void {
	const run = () => {
		for (const list of $$(".hn-panel ol.stories")) {
			if (list.style.display === "none" && panelVisible(list)) ensureList(list);
		}
	};
	if ("requestIdleCallback" in window) requestIdleCallback(run);
	else setTimeout(run, 1000);
}

export function applyFilters(): void {
	showFilters();
	refreshStaleNotes();
}

function showFilters(): void {
	const page = $<HTMLInputElement>('[name="hn-page"]:checked')?.value;
	if (!page) return;
	showList(".hn-panel ol.stories", "forPage", page);
	const hackerNewsLink = $<HTMLAnchorElement>(".hn-link");
	if (hackerNewsLink) {
		const path = page === "top" ? "" : `/${page}`;
		hackerNewsLink.href = `https://news.ycombinator.com${path}`;
	}

	const checkedTab = $<HTMLInputElement>('[name="gh-tab"]:checked');
	if (!checkedTab) return;
	const tabId = checkedTab.id;
	const period = tabId.replace("gh-tab-", "");
	for (const tab of $$(".tab-content"))
		tab.classList.toggle("active", tab.id === `gh-${period}`);
	for (const label of $$<HTMLLabelElement>(".segments label")) {
		const radio = label.control;
		label.classList.toggle(
			"active",
			radio instanceof HTMLInputElement && radio.checked,
		);
	}

	const languageSelect = $<HTMLSelectElement>(".lang-select");
	if (languageSelect) {
		const language = languageSelect.value;
		showList(".gh-panel ol.repos", "forLang", language);
		const githubLink = $<HTMLAnchorElement>(".gh-link");
		if (githubLink) {
			const path =
				language === "all" || language === "mine" ? "" : `/${language}`;
			githubLink.href = `https://github.com/trending${path}?since=${period}`;
		}
	}

	const subredditSelect = $<HTMLSelectElement>(".subreddit-select");
	if (!subredditSelect) return;
	const subreddit = subredditSelect.value;
	showList(".reddit-panel ol.reddit-posts", "forSub", subreddit);
	const redditLink = $<HTMLAnchorElement>(".reddit-link");
	if (redditLink) {
		redditLink.href =
			subreddit === "all"
				? "https://www.reddit.com"
				: `https://www.reddit.com/r/${subreddit}`;
	}
}
