import { $, refreshTimes } from "./common.ts";
import { applyFilters, ensureVisibleLists } from "./filters.ts";
import {
	dataVersion,
	PROVIDERS,
	type Provider,
	providerAge,
	setDataVersion,
	tellSwVersions,
} from "./fragments.ts";

const POLL_INTERVAL_MS = 60000;
const POLL_THROTTLE_MS = 5000;
let lastPollAt = 0;

// The footer already holds each provider's version, so the poll compares
// against the DOM and needs no client-side etag bookkeeping.
export async function pollVersion(): Promise<void> {
	const now = Date.now();
	if (now - lastPollAt < POLL_THROTTLE_MS) return;
	lastPollAt = now;

	const response = await fetch("/api/version", { cache: "no-store" }).catch(
		() => null,
	);
	if (!response?.ok) return;
	const data = (await response.json().catch(() => null)) as {
		versions?: Partial<Record<Provider, unknown>>;
	} | null;
	const versions = data?.versions;
	if (!versions) return;
	// A lower version also counts: after an unclean restart the server can hold
	// older data than this page, and lists must follow it or never load.
	const changed = PROVIDERS.filter((provider) => {
		const version = versions[provider];
		return typeof version === "number" && version !== dataVersion(provider);
	});
	for (const provider of changed)
		setDataVersion(provider, versions[provider] as number);
	tellSwVersions();
	if (changed.length) {
		refreshData(changed);
	}
	// Re-ensures any visible list left behind by a failed refresh; a no-op for
	// lists already at the current version.
	else ensureVisibleLists();
}

function refreshData(changed: Provider[]): void {
	applyFilters();
	refreshTimes(document, false);
	for (const provider of changed) {
		const time = providerAge(provider)?.querySelector("time");
		if (!time) continue;
		time.classList.remove("refreshed");
		void time.offsetWidth;
		time.classList.add("refreshed");
	}
}

const offlineText = $(".offline-text");

function setOffline(offline: boolean): void {
	if (offlineText) offlineText.hidden = !offline;
}

export function initPolling(): void {
	setInterval(refreshTimes, 60000);
	setInterval(pollVersion, POLL_INTERVAL_MS);
	document.addEventListener("visibilitychange", () => {
		if (document.visibilityState === "visible") void pollVersion();
	});
	window.addEventListener("online", () => {
		setOffline(false);
		void pollVersion();
	});
	window.addEventListener("offline", () => setOffline(true));
	setOffline(!navigator.onLine);
}
