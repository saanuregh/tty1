/**
 * MV3 background entrypoint: clicking the toolbar button focuses an existing
 * tty1 tab in the current window or opens a new one without `tabs` permission.
 */

import { type ExtApi, getExtApi } from "../core/core.ts";

export async function findTtyTab(
	api: ExtApi,
	windowId?: number,
): Promise<number | null> {
	const newtabUrl = api.runtime.getURL("newtab.html");

	if (typeof api.runtime.getContexts === "function") {
		try {
			const contexts = await api.runtime.getContexts({
				contextTypes: ["TAB"],
				...(windowId !== undefined ? { windowIds: [windowId] } : {}),
			});
			const hit = contexts.find(
				(c) =>
					typeof c.tabId === "number" &&
					c.tabId >= 0 &&
					c.documentUrl?.startsWith(newtabUrl),
			);
			if (hit?.tabId !== undefined) return hit.tabId;
		} catch {}
	}

	const tabs = await api.tabs.query({
		...(windowId !== undefined ? { windowId } : {}),
		url: `${newtabUrl}*`,
	});
	const match = tabs.find(
		(t) =>
			typeof t.id === "number" && t.id >= 0 && t.url?.startsWith(newtabUrl),
	);
	return match?.id ?? null;
}

export async function openOrFocusTtyTab(
	api: ExtApi,
	windowId?: number,
): Promise<void> {
	const existingId = await findTtyTab(api, windowId);
	if (existingId !== null) {
		try {
			await api.tabs.update(existingId, { active: true });
			return;
		} catch {}
	}
	await api.tabs.create({ url: api.runtime.getURL("newtab.html") });
}

if (globalThis.browser || globalThis.chrome) {
	const api = getExtApi();
	api.action.onClicked.addListener((tab) => {
		void openOrFocusTtyTab(api, tab.windowId);
	});
}
