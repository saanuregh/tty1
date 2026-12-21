/** Extension New Tab entrypoint. */

import { $, applyTheme } from "../../../src/static/js/common.ts";
import {
	type DashboardHandle,
	startDashboard,
} from "../../../src/static/js/dashboard-app.ts";
import { visibleLists } from "../../../src/static/js/filters.ts";
import {
	ensureList,
	PROVIDERS,
	setDataVersion,
} from "../../../src/static/js/fragments.ts";
import { getExtApi, normalizeServerOrigin } from "../core/core.ts";
import { createCachedServerSource, readCachedVersions } from "./server.ts";
import {
	createSyncWriter,
	flushOnExit,
	hasOriginPermission,
	hydrateMirror,
	watchSyncChanges,
} from "./sync.ts";

const PAINT_GATE_MS = 120;
const SEEN_DWELL_MS = 2000;

async function main(): Promise<void> {
	const api = getExtApi();
	const hydrated = await hydrateMirror(api);
	if (hydrated.profileChanged) applyTheme(hydrated.profile.theme ?? "system");

	const dashboardEl = $<HTMLElement>(".dashboard");
	const footerEl = $<HTMLElement>(".last-updated");
	const noticeEl = $<HTMLElement>(".setup-notice");
	const noticeText = $<HTMLElement>(".setup-notice-text");
	const skipLink = $<HTMLAnchorElement>(".skip-link");
	const defaultServer = normalizeServerOrigin(
		dashboardEl?.dataset.defaultServer ?? "",
	);
	const writer = createSyncWriter(api);
	flushOnExit(writer);

	let handle: DashboardHandle | null = null;
	let bootPromise: Promise<void> | null = null;
	let activeOrigin: string | null = null;
	let pendingOrigin: string | null =
		hydrated.source.server ?? defaultServer ?? null;

	const reveal = () => document.documentElement.classList.add("ready");

	function bootDashboard(origin: string): Promise<void> {
		if (bootPromise) return bootPromise;
		activeOrigin = origin;
		pendingOrigin = origin;

		bootPromise = (async () => {
			if (noticeEl) noticeEl.hidden = true;
			if (dashboardEl) dashboardEl.hidden = false;
			if (footerEl) footerEl.hidden = false;
			if (skipLink) skipLink.setAttribute("href", "#main-content");

			const cachedVersions = await readCachedVersions(origin).catch(() => null);
			if (cachedVersions) {
				for (const provider of PROVIDERS) {
					const v = cachedVersions[provider];
					if (v > 0) setDataVersion(provider, v);
				}
			}

			handle = startDashboard({
				source: createCachedServerSource(origin),
				onProfileSaved: writer.scheduleSave,
				onProfileCleared: () => void writer.clearNow(),
				onRefresh: () => void handle?.poll(),
				useServiceWorker: false,
				seenDwellMs: SEEN_DWELL_MS,
			});

			const lists = visibleLists();
			if (lists.length > 0) {
				await Promise.race([
					Promise.all(lists.map((list) => ensureList(list))),
					new Promise<void>((resolve) => setTimeout(resolve, PAINT_GATE_MS)),
				]);
			}
			reveal();
		})();
		return bootPromise;
	}

	function showNotice(origin: string | null): void {
		if (dashboardEl) dashboardEl.hidden = true;
		if (footerEl) footerEl.hidden = true;
		if (noticeEl) noticeEl.hidden = false;
		if (skipLink) skipLink.setAttribute("href", "#setup-notice");
		if (noticeText && origin) {
			noticeText.textContent = `${new URL(origin).host} needs access in this browser · `;
		}
		reveal();
	}

	function tryBoot(candidate: string | null): void {
		if (bootPromise) return;
		if (!candidate) {
			showNotice(null);
			return;
		}
		void hasOriginPermission(api, candidate).then((ok) => {
			if (bootPromise || candidate !== pendingOrigin) return;
			if (ok) void bootDashboard(candidate);
			else showNotice(candidate);
		});
	}

	watchSyncChanges(api, {
		onProfile(profile) {
			applyTheme(profile.theme ?? "system");
			handle?.reapply();
		},
		onSource(source) {
			const next = source.server ?? defaultServer ?? null;
			pendingOrigin = next;
			if (bootPromise) {
				if (next !== activeOrigin) window.location.reload();
				return;
			}
			tryBoot(next);
		},
	});

	api.permissions.onAdded?.addListener(() => {
		if (!bootPromise && pendingOrigin) tryBoot(pendingOrigin);
	});

	tryBoot(pendingOrigin);
}

void main();
