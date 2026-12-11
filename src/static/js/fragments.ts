import {
	$,
	datasetInt,
	load,
	refreshProviderAge,
	refreshStaleNotes,
	refreshTimes,
} from "./common.ts";

// Each provider versions its own lists, so an HN refresh never refetches
// GitHub or Reddit lists. The footer's `.provider-age[data-ts]` holds them.
export const PROVIDERS = ["hn", "gh", "reddit"] as const;
export type Provider = (typeof PROVIDERS)[number];

export function providerAge(provider: Provider): HTMLElement | null {
	return $(`.provider-age[data-provider="${provider}"]`);
}

export function providerOf(list: HTMLElement): Provider | null {
	if (list.dataset.forPage !== undefined) return "hn";
	if (list.dataset.forLang !== undefined) return "gh";
	if (list.dataset.forSub !== undefined) return "reddit";
	return null;
}

export function dataVersion(provider: Provider): number {
	return datasetInt(providerAge(provider), "ts");
}

export function tellSwVersions(): void {
	if (!("serviceWorker" in navigator)) return;
	const versions = Object.fromEntries(
		PROVIDERS.map((provider) => [provider, String(dataVersion(provider))]),
	);
	navigator.serviceWorker.ready
		.then((registration) => {
			registration.active?.postMessage({ type: "fragment-versions", versions });
		})
		.catch(() => {});
}

// Callers tell the service worker once after setting every changed provider.
export function setDataVersion(provider: Provider, version: number): void {
	const age = providerAge(provider);
	if (!age) return;
	age.dataset.ts = String(version);
	refreshProviderAge(age);
}

let onVersionChange = () => {};

export function setVersionListener(listener: () => void): void {
	onVersionChange = listener;
}

let onListSwap: (fresh: HTMLElement) => void = () => {};

// Called after a fetched list replaces the one in the page.
export function setListSwapListener(
	listener: (fresh: HTMLElement) => void,
): void {
	onListSwap = listener;
}

function adoptServerVersion(
	provider: Provider,
	serverVersion: number,
): boolean {
	if (serverVersion <= dataVersion(provider)) return false;
	setDataVersion(provider, serverVersion);
	tellSwVersions();
	setTimeout(() => onVersionChange(), 0);
	return true;
}

function fragmentUrl(list: HTMLElement, version: number): string | null {
	let base: string | null = null;
	const params = new URLSearchParams({ v: String(version) });
	if (list.dataset.forPage !== undefined) {
		base = `/f/hn/${encodeURIComponent(list.dataset.forPage)}`;
	} else if (list.dataset.forLang !== undefined) {
		const period = listPeriod(list);
		base = `/f/gh/${encodeURIComponent(period)}/${encodeURIComponent(list.dataset.forLang)}`;
		if (list.dataset.forLang === "mine") {
			const langs = load().langs;
			if (langs?.length) params.set("langs", langs.join(","));
		}
	} else if (list.dataset.forSub !== undefined) {
		base = `/f/reddit/${encodeURIComponent(list.dataset.forSub)}`;
		if (list.dataset.forSub === "all") {
			const subs = load().subs;
			if (subs?.length) params.set("subs", subs.join(","));
		}
	}
	return base ? `${base}?${params}` : null;
}

const listFetches = new WeakMap<HTMLElement, Promise<boolean>>();

// Retries a failed list within seconds instead of waiting for the next
// version poll.
const FAILURE_RETRY_MS = [2000, 5000, 15000] as const;
const failureRetryCounts = new WeakMap<HTMLElement, number>();

// A GitHub list's period, from the tab it sits in.
export function listPeriod(list: HTMLElement): string {
	const tab = list.closest<HTMLElement>(".tab-content");
	return tab ? tab.id.replace("gh-", "") : "daily";
}

// offsetParent is null for a list hidden by its own display, an inactive
// GitHub period tab, or a hidden panel.
export function isShown(list: HTMLElement): boolean {
	return list.isConnected && list.offsetParent !== null;
}

function scheduleFailureRetry(list: HTMLElement): void {
	if (!isShown(list)) return;
	const count = failureRetryCounts.get(list) ?? 0;
	const delay = FAILURE_RETRY_MS[count];
	if (delay === undefined) return;
	failureRetryCounts.set(list, count + 1);
	setTimeout(() => {
		if (isShown(list)) ensureList(list);
	}, delay);
}

function markFailed(list: HTMLElement | null): void {
	if (!list || list.dataset.loaded === "true") return;
	if (list.querySelector(".fragment-error")) return;
	const item = document.createElement("li");
	item.className = "empty-state fragment-error";
	item.textContent = navigator.onLine
		? "could not load"
		: "offline · not cached";
	list.append(item);
}

export function ensureList(
	list: HTMLElement | null,
	retries = 0,
): Promise<boolean> {
	if (!list) return Promise.resolve(true);
	if (!list.isConnected) return Promise.resolve(false);

	const provider = providerOf(list);
	if (!provider) return Promise.resolve(true);
	const version = dataVersion(provider);
	if (
		list.dataset.loaded === "true" &&
		list.dataset.version === String(version)
	)
		return Promise.resolve(true);

	const pending = listFetches.get(list);
	if (pending) return pending;
	const url = fragmentUrl(list, version);
	if (!url) return Promise.resolve(true);

	const request = (async () => {
		list.dataset.loading = "1";
		list.setAttribute("aria-busy", "true");
		let retryIn = -1;
		let failed = false;
		try {
			const response = await fetch(url).catch(() => null);
			const serverVersion = response
				? Number.parseInt(response.headers.get("x-data-version") || "0", 10) ||
					0
				: 0;
			if (!response?.ok) {
				markFailed(list);
				failed = true;
				adoptServerVersion(provider, serverVersion);
				return false;
			}
			const html = await response.text();
			if (!list.isConnected) return false;
			if (version !== dataVersion(provider)) {
				adoptServerVersion(provider, serverVersion);
				retryIn = 0;
				return false;
			}
			if (serverVersion && serverVersion !== version) {
				if (serverVersion > version) {
					adoptServerVersion(provider, serverVersion);
					retryIn = 0;
				} else if (retries < 8) {
					retryIn = 300;
				} else {
					markFailed(list);
				}
				return false;
			}
			const template = document.createElement("template");
			template.innerHTML = html.trim();
			const fresh = template.content.firstElementChild as HTMLElement | null;
			if (!fresh) {
				markFailed(list);
				failed = true;
				return false;
			}
			fresh.style.display = list.style.display;
			if (fresh.dataset.version === undefined)
				fresh.dataset.version = String(version);
			const scrollTop = list.dataset.loaded === "true" ? list.scrollTop : 0;
			list.replaceWith(fresh);
			if (scrollTop) fresh.scrollTop = scrollTop;
			onListSwap(fresh);
			refreshTimes(fresh);
			// Background prefetches stay hidden and cannot change a note.
			if (fresh.style.display !== "none") refreshStaleNotes();
			return true;
		} finally {
			delete list.dataset.loading;
			list.removeAttribute("aria-busy");
			listFetches.delete(list);
			if (failed) scheduleFailureRetry(list);
			if (retryIn >= 0 && list.isConnected)
				setTimeout(
					() => ensureList(list, retryIn ? retries + 1 : retries),
					retryIn,
				);
		}
	})();
	listFetches.set(list, request);
	return request;
}
