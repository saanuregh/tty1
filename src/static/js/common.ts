export const KEY = "tty1";
export const DEFAULT_ORDER = ["hn", "gh", "reddit"] as const;
export const SELECTORS = ["lang-select", "subreddit-select"] as const;

export type Theme = "light" | "dark";
// "system" is no stored theme: the page follows the operating system.
export type ThemeChoice = Theme | "system";
export type SelectorKey = (typeof SELECTORS)[number];

// The HN page is a radio group; its profile key keeps the old select's name
// so stored profiles still load.
export interface Profile {
	theme?: Theme;
	panels?: string[];
	order?: string[];
	subs?: string[];
	langs?: string[];
	panel?: number;
	gh?: string;
	"hn-select"?: string;
	"lang-select"?: string;
	"subreddit-select"?: string;
}

export interface ProfileHooks {
	onSaved?: (profile: Profile) => void;
	onCleared?: () => void;
}

let profileHooks: ProfileHooks = {};

export function setProfileHooks(hooks: ProfileHooks): void {
	profileHooks = hooks;
}

export function load(): Profile {
	try {
		return JSON.parse(localStorage.getItem(KEY) || "{}") as Profile;
	} catch {
		return {};
	}
}

export function save(profile: Profile): void {
	try {
		localStorage.setItem(KEY, JSON.stringify(profile));
	} catch {}
	profileHooks.onSaved?.(profile);
}

export function clear(): void {
	try {
		localStorage.removeItem(KEY);
	} catch {}
	profileHooks.onCleared?.();
}

export function $<T extends Element = HTMLElement>(selector: string): T | null {
	return document.querySelector<T>(selector);
}

export function $$<T extends Element = HTMLElement>(
	selector: string,
): NodeListOf<T> {
	return document.querySelectorAll<T>(selector);
}

// Radios and checkboxes take no text, so page keys still work on them.
export function isTyping(event: KeyboardEvent): boolean {
	const target = event.target;
	if (target instanceof HTMLTextAreaElement) return true;
	return (
		target instanceof HTMLInputElement &&
		target.type !== "radio" &&
		target.type !== "checkbox"
	);
}

export function update(fn: (profile: Profile) => void): void {
	const profile = load();
	fn(profile);
	save(profile);
}

export function getTheme(): Theme {
	return document.documentElement.dataset.theme === "light" ? "light" : "dark";
}

function systemTheme(): Theme {
	return matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
}

export function themeChoice(): ThemeChoice {
	return load().theme ?? "system";
}

// Shows a choice without storing it, as THEME_BOOTSTRAP does on load.
export function applyTheme(choice: ThemeChoice): void {
	const theme = choice === "system" ? systemTheme() : choice;
	document.documentElement.dataset.theme = theme;
	document
		.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
		?.setAttribute("content", theme === "light" ? "#f5f5f5" : "#0a0a0a");
}

// The system theme can change while a page is open; follow it unless a theme
// is chosen.
export function followSystemTheme(): void {
	matchMedia("(prefers-color-scheme: light)").addEventListener("change", () => {
		if (themeChoice() === "system") applyTheme("system");
	});
}

export function setTheme(choice: ThemeChoice): void {
	applyTheme(choice);
	update((profile) => {
		if (choice === "system") delete profile.theme;
		else profile.theme = choice;
	});
}

const TIME_UNITS: ReadonlyArray<readonly [number, string]> = [
	[31536000, "y"],
	[2592000, "mo"],
	[604800, "w"],
	[86400, "d"],
	[3600, "h"],
	[60, "m"],
];

export function timeAgo(timestamp: number): string {
	const elapsed = Math.floor(Date.now() / 1000) - timestamp;
	for (const [seconds, label] of TIME_UNITS) {
		const count = Math.floor(elapsed / seconds);
		if (count > 0) return count + label;
	}
	return "0m";
}

export function attrValue(value: unknown): string {
	const text = String(value);
	return typeof CSS !== "undefined" && typeof CSS.escape === "function"
		? CSS.escape(text)
		: text.replace(/["\\]/g, "\\$&");
}

export function datasetInt(
	element: HTMLElement | null | undefined,
	name: string,
): number {
	return Number.parseInt(element?.dataset[name] ?? "", 10) || 0;
}

export function refreshTimes(
	root: Document | Element = document,
	updateStale = true,
): void {
	for (const element of root.querySelectorAll<HTMLElement>(".time-ago")) {
		const timestamp = datasetInt(element, "ts");
		if (timestamp) element.textContent = timeAgo(timestamp);
	}
	if (root === document) {
		for (const age of document.querySelectorAll<HTMLElement>(".provider-age"))
			refreshProviderAge(age);
		if (updateStale) refreshStaleNotes();
	}
}

// A footer entry: `data-ts` is the provider's data version (0 = never).
export function refreshProviderAge(age: HTMLElement): void {
	const timestamp = datasetInt(age, "ts");
	const time = age.querySelector("time");
	if (time) time.textContent = timestamp ? timeAgo(timestamp) : "never";
}

// Shows "stale 1d" beside each panel's name while the list on screen is older
// than its `data-stale-after`. A panel whose shown list has not loaded keeps
// its note.
export function refreshStaleNotes(): void {
	const now = Math.floor(Date.now() / 1000);
	for (const panel of document.querySelectorAll<HTMLElement>(".panel")) {
		if (panel.classList.contains("panel-hidden")) continue;
		const scope =
			panel.querySelector<HTMLElement>(".tab-content.active") ?? panel;
		const firstList = scope.querySelector("ol");
		let list: HTMLElement | null = null;
		for (const candidate of scope.querySelectorAll<HTMLElement>(
			"ol[data-fetched]",
		)) {
			if (
				candidate.style.display === "block" ||
				(candidate.style.display === "" && candidate === firstList)
			) {
				list = candidate;
				break;
			}
		}
		if (!list) continue;
		const fetched = datasetInt(list, "fetched");
		const staleAfter = datasetInt(list, "staleAfter");
		const stale = !fetched || now - fetched > staleAfter;
		const note = panel.querySelector<HTMLElement>(".stale-text");
		if (!note) continue;
		if (note.hidden !== !stale) note.hidden = !stale;
		if (!stale) continue;
		const age = fetched ? timeAgo(fetched) : "";
		const title = age ? `Stale: updated ${age} ago` : "Stale: never updated";
		if (note.title === title) continue;
		note.title = title;
		if (age) {
			const ageText = Object.assign(document.createElement("span"), {
				className: "stale-age",
				textContent: ` ${age}`,
			});
			note.replaceChildren("stale", ageText);
		} else {
			note.replaceChildren("stale");
		}
	}
}

// The server reads these to render the first paint with the selected filters.
// Only the filter keys live here; theme and panel layout stay client-side.
const VIEW_COOKIES = ["hn", "period", "lang", "sub"] as const;
type ViewCookie = (typeof VIEW_COOKIES)[number];

// Synchronous on purpose: the next navigation must already send the cookie so
// the server's first paint matches the view, which the async cookieStore API
// cannot guarantee.
function writeViewCookie(name: ViewCookie, value: string | undefined): void {
	const secure = location.protocol === "https:" ? "; Secure" : "";
	const [encoded, maxAge] = value
		? [encodeURIComponent(value), 31536000]
		: ["", 0];
	const cookie = `tty1_${name}=${encoded}; path=/; max-age=${maxAge}; SameSite=Lax${secure}`;
	try {
		// biome-ignore lint/suspicious/noDocumentCookie: must be synchronous, see above.
		document.cookie = cookie;
	} catch {}
}

export function clearViewCookies(): void {
	for (const name of VIEW_COOKIES) writeViewCookie(name, undefined);
}

export function syncViewCookie(): void {
	const profile = load();
	const values: Record<ViewCookie, string | undefined> = {
		hn: profile["hn-select"],
		period: profile.gh ? profile.gh.replace("gh-tab-", "") : undefined,
		lang:
			profile["lang-select"] === "mine" ? undefined : profile["lang-select"],
		sub: profile["subreddit-select"],
	};
	for (const name of VIEW_COOKIES) writeViewCookie(name, values[name]);
}
