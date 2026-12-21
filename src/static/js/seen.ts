// New items: a row whose id this tab had not seen when it opened gets
// `.is-new`, and its panel header shows "N new".
//
// localStorage "tty1-seen": ids shown per list, newest last, at most
// MAX_IDS each. sessionStorage "tty1-baseline": a copy of it taken once per
// tab, so a reload keeps the marks. sessionStorage "tty1-hidden-at": when the
// tab was hidden; after BASELINE_RESET_MS hidden the baseline is retaken.

import { isShown, listPeriod } from "./fragments.ts";

type Seen = Record<string, string[]>;

const SEEN_KEY = "tty1-seen";
const BASELINE_KEY = "tty1-baseline";
const HIDDEN_AT_KEY = "tty1-hidden-at";
const MAX_IDS = 300;
const BASELINE_RESET_MS = 30 * 60 * 1000;
const LISTS = "ol.stories, ol.repos, ol.reddit-posts";
const DWELL_EVENTS = ["keydown", "pointerdown", "wheel"] as const;

let dwellUnlocked = true;
let dwellDelayMs = 0;
let dwellTimer: ReturnType<typeof setTimeout> | undefined;

function cancelDwellTimer(): void {
	if (dwellTimer !== undefined) {
		clearTimeout(dwellTimer);
		dwellTimer = undefined;
	}
}

function unlockDwell(): void {
	if (dwellUnlocked) return;
	dwellUnlocked = true;
	cancelDwellTimer();
	for (const eventName of DWELL_EVENTS) {
		document.removeEventListener(eventName, unlockDwell, true);
	}
	markShownLists();
}

function armDwellTimer(): void {
	if (dwellUnlocked || dwellDelayMs <= 0) return;
	if (document.visibilityState !== "visible") return;
	cancelDwellTimer();
	dwellTimer = setTimeout(unlockDwell, dwellDelayMs);
}

function isSeen(value: unknown): value is Seen {
	return (
		typeof value === "object" &&
		value !== null &&
		!Array.isArray(value) &&
		Object.values(value).every(
			(ids) => Array.isArray(ids) && ids.every((id) => typeof id === "string"),
		)
	);
}

// Malformed stored data counts as empty; a storage error returns null.
function read(storage: "local" | "session", key: string): Seen | null {
	let text: string | null;
	try {
		text = (storage === "local" ? localStorage : sessionStorage).getItem(key);
	} catch {
		return null;
	}
	try {
		const parsed: unknown = JSON.parse(text || "{}");
		return isSeen(parsed) ? parsed : {};
	} catch {
		return {};
	}
}

function takeBaseline(): void {
	const seen = read("local", SEEN_KEY);
	if (!seen) return;
	try {
		sessionStorage.setItem(BASELINE_KEY, JSON.stringify(seen));
	} catch {}
}

function rowIds(list: HTMLElement): string[] {
	return Array.from(
		list.querySelectorAll<HTMLLIElement>("li[data-id]:not(.empty-state)"),
		(row) => row.dataset.id ?? "",
	);
}

function isLoadedAndShown(list: HTMLElement): boolean {
	return isShown(list) && list.dataset.loaded === "true";
}

// On a phone the panes sit side by side in a scroller; only the one on screen
// is seen.
function isOnScreen(list: HTMLElement): boolean {
	const rect = list.getBoundingClientRect();
	return rect.right > 0 && rect.left < window.innerWidth;
}

// The custom lists share a filter value with a server list ("all"), so they
// get their own history.
export function listKey(list: HTMLElement): string {
	const custom = list.dataset.custom === "true" ? ":mine" : "";
	const { forPage, forLang, forSub } = list.dataset;
	if (forPage !== undefined) return `hn:${forPage}`;
	if (forLang !== undefined) return `gh:${listPeriod(list)}:${forLang}`;
	if (forSub !== undefined) return `reddit:${forSub}${custom}`;
	return "";
}

function setNewCount(list: HTMLElement, count: number): void {
	const note = list.closest(".panel")?.querySelector<HTMLElement>(".new-count");
	if (!note) return;
	note.textContent = `${count} new`;
	note.hidden = count === 0;
}

function markListNew(
	list: HTMLElement,
	baseline: Seen | null,
	shown: boolean,
): void {
	const known = baseline?.[listKey(list)];
	const knownIds = new Set(known);
	let count = 0;
	for (const row of list.querySelectorAll<HTMLLIElement>(
		"li[data-id]:not(.empty-state)",
	)) {
		const isNew = known !== undefined && !knownIds.has(row.dataset.id ?? "");
		row.classList.toggle("is-new", isNew);
		if (isNew) count++;
	}
	if (shown) setNewCount(list, count);
}

export function markNew(list: HTMLElement): void {
	markListNew(list, read("session", BASELINE_KEY), isLoadedAndShown(list));
}

function mergeSeen(seen: Seen, list: HTMLElement): boolean {
	const key = listKey(list);
	const ids = rowIds(list);
	const shown = new Set(ids);
	const before = seen[key] ?? [];
	const after = [...before.filter((id) => !shown.has(id)), ...ids].slice(
		-MAX_IDS,
	);
	if (after.join("\n") === before.join("\n")) return false;
	seen[key] = after;
	return true;
}

export function recordShown(list: HTMLElement): void {
	if (
		!dwellUnlocked ||
		document.visibilityState !== "visible" ||
		!isLoadedAndShown(list) ||
		!isOnScreen(list)
	)
		return;
	const seen = read("local", SEEN_KEY);
	if (!seen || !mergeSeen(seen, list)) return;
	try {
		localStorage.setItem(SEEN_KEY, JSON.stringify(seen));
	} catch {}
}

// Marks and records each panel's shown list. A panel whose shown list is
// still loading drops the count of the list it showed before.
export function markShownLists(): void {
	const visible = document.visibilityState === "visible";
	// Batch layout reads (offsetParent / getBoundingClientRect) before DOM writes.
	const panelState = Array.from(
		document.querySelectorAll<HTMLElement>(".panel"),
		(panel) => {
			const list =
				Array.from(panel.querySelectorAll<HTMLElement>(LISTS)).find(
					isLoadedAndShown,
				) ?? null;
			const onScreen = Boolean(list && visible && isOnScreen(list));
			return { panel, list, onScreen };
		},
	);

	const baseline = read("session", BASELINE_KEY);
	const seen = visible && dwellUnlocked ? read("local", SEEN_KEY) : null;
	let dirty = false;

	for (const { panel, list, onScreen } of panelState) {
		if (!list) {
			const note = panel.querySelector<HTMLElement>(".new-count");
			if (note) note.hidden = true;
			continue;
		}
		markListNew(list, baseline, true);
		if (onScreen && seen && mergeSeen(seen, list)) dirty = true;
	}

	if (dirty && seen) {
		try {
			localStorage.setItem(SEEN_KEY, JSON.stringify(seen));
		} catch {}
	}
}

// Clears the hidden time; true when the tab was hidden long enough to start
// over.
function backAfterLongHide(): boolean {
	const hiddenAt = Number(sessionStorage.getItem(HIDDEN_AT_KEY));
	sessionStorage.removeItem(HIDDEN_AT_KEY);
	return hiddenAt > 0 && Date.now() - hiddenAt >= BASELINE_RESET_MS;
}

export function initSeen(dwellMs = 0): void {
	dwellDelayMs = Math.max(0, dwellMs);
	dwellUnlocked = dwellDelayMs === 0;
	cancelDwellTimer();
	if (!dwellUnlocked) {
		for (const eventName of DWELL_EVENTS) {
			document.addEventListener(eventName, unlockDwell, {
				passive: true,
				capture: true,
			});
		}
		armDwellTimer();
	}
	try {
		// A discarded tab reloads with no visibilitychange, so the hidden time
		// is also checked on load.
		if (backAfterLongHide() || sessionStorage.getItem(BASELINE_KEY) === null)
			takeBaseline();
	} catch {}
	document.addEventListener("visibilitychange", () => {
		try {
			if (document.visibilityState === "hidden") {
				cancelDwellTimer();
				sessionStorage.setItem(HIDDEN_AT_KEY, String(Date.now()));
				return;
			}
			if (backAfterLongHide()) takeBaseline();
		} catch {}
		armDwellTimer();
		// Rows that arrived while hidden were not recorded; they are seen now.
		markShownLists();
	});
	// Swiping to a pane on a phone shows its list.
	document
		.querySelector(".dashboard")
		?.addEventListener("scrollend", markShownLists);
}
