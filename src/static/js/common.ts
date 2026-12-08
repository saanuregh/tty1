export const KEY = "tty1";
export const DEFAULT_ORDER = ["hn", "gh", "reddit"] as const;
export const SELECTORS = [
	"hn-select",
	"lang-select",
	"subreddit-select",
] as const;

export type Theme = "light" | "dark";
export type SelectorKey = (typeof SELECTORS)[number];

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
}

export function $<T extends Element = HTMLElement>(selector: string): T | null {
	return document.querySelector<T>(selector);
}

export function $$<T extends Element = HTMLElement>(
	selector: string,
): NodeListOf<T> {
	return document.querySelectorAll<T>(selector);
}

export function isTyping(event: KeyboardEvent): boolean {
	const target = event.target;
	return (
		target instanceof HTMLElement &&
		(target.tagName === "INPUT" || target.tagName === "TEXTAREA")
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

export function setTheme(theme: Theme): void {
	document.documentElement.dataset.theme = theme;
	document
		.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
		?.setAttribute("content", theme === "light" ? "#f5f5f5" : "#0a0a0a");
	update((profile) => {
		profile.theme = theme;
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

// A numeric `data-*` attribute; 0 when missing or not a number.
export function datasetInt(
	element: HTMLElement | null | undefined,
	name: string,
): number {
	return Number.parseInt(element?.dataset[name] ?? "", 10) || 0;
}

export function refreshTimes(root: Document | Element = document): void {
	for (const element of root.querySelectorAll<HTMLElement>(".time-ago")) {
		const timestamp = datasetInt(element, "ts");
		if (timestamp) element.textContent = timeAgo(timestamp);
	}
	if (root === document) {
		for (const age of document.querySelectorAll<HTMLElement>(".provider-age"))
			refreshProviderAge(age);
		refreshStaleBadges();
	}
}

// A footer entry: `data-ts` is the provider's data version (0 = never).
export function refreshProviderAge(age: HTMLElement): void {
	const timestamp = datasetInt(age, "ts");
	const time = age.querySelector("time");
	if (time) time.textContent = timestamp ? timeAgo(timestamp) : "never";
}

// Badges each panel's icon while the list on screen is older than its
// `data-stale-after`. A panel whose shown list has not loaded keeps its badge.
export function refreshStaleBadges(): void {
	const now = Math.floor(Date.now() / 1000);
	for (const panel of document.querySelectorAll<HTMLElement>(".panel")) {
		const list = [
			...panel.querySelectorAll<HTMLElement>("ol[data-fetched]"),
		].find((candidate) => candidate.getClientRects().length > 0);
		if (!list) continue;
		const fetched = datasetInt(list, "fetched");
		const staleAfter = datasetInt(list, "staleAfter");
		const stale = !fetched || now - fetched > staleAfter;
		panel.classList.toggle("stale", stale);
		const icon = panel.querySelector<HTMLElement>(".source-icon");
		if (!icon) continue;
		if (!stale) icon.removeAttribute("title");
		else
			icon.title = fetched
				? `Stale: updated ${timeAgo(fetched)} ago`
				: "Stale: never updated";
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
