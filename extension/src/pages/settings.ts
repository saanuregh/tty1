/** Extension Settings entrypoint + Data Source server connection form. */

import { $, applyTheme } from "../../../src/static/js/common.ts";
import { startSettings } from "../../../src/static/js/settings-app.ts";
import {
	getExtApi,
	normalizeServerOrigin,
	originPermissionPattern,
	parseVersions,
} from "../core/core.ts";
import { clearServerCache } from "./server.ts";
import {
	clearSourceConfig,
	createSyncWriter,
	flushOnExit,
	hasOriginPermission,
	hydrateMirror,
	saveSourceConfig,
	watchSyncChanges,
} from "./sync.ts";

const PROBE_TIMEOUT_MS = 10_000;
const LOOPBACK = new Set(["localhost", "127.0.0.1", "[::1]", "::1"]);

function statusText(origin: string, isDefault: boolean): string {
	const u = new URL(origin);
	if (isDefault) return `using default · ${u.host}.`;
	const note =
		u.protocol === "http:" && !LOOPBACK.has(u.hostname)
			? " note — plain http is not encrypted."
			: "";
	return `connected · using ${u.host}.${note}`;
}

async function main(): Promise<void> {
	const api = getExtApi();
	const hydrated = await hydrateMirror(api);
	if (hydrated.profileChanged) applyTheme(hydrated.profile.theme ?? "system");

	const formEl = $<HTMLFormElement>(".source-section .source-form");
	const inputEl = $<HTMLInputElement>("#source-url");
	const buttonEl = $<HTMLButtonElement>(".source-section .source-btn");
	const statusEl = $<HTMLElement>("#source-status");
	const defaultOrigin = normalizeServerOrigin(
		inputEl?.dataset.defaultServer ?? "",
	);

	let customOrigin: string | undefined = hydrated.source.server;
	let connectedOrigin: string | null = null;
	let usingDefault = false;
	let busy = false;
	let permGen = 0;

	const effectiveOrigin = () => customOrigin ?? defaultOrigin ?? null;

	const writer = createSyncWriter(api);
	flushOnExit(writer);
	const settings = startSettings({
		onProfileSaved: writer.scheduleSave,
		onProfileCleared: () => void writer.clearNow(),
		shareBase: () => {
			const origin = effectiveOrigin();
			return origin ? `${origin}/` : "";
		},
	});

	if (!formEl || !inputEl || !buttonEl || !statusEl) return;
	const form: HTMLFormElement = formEl;
	const input: HTMLInputElement = inputEl;
	const button: HTMLButtonElement = buttonEl;
	const status: HTMLElement = statusEl;
	form.noValidate = true;

	const clearErr = () => {
		input.removeAttribute("aria-invalid");
		delete status.dataset.state;
	};
	const setErr = (msg: string) => {
		input.setAttribute("aria-invalid", "true");
		status.dataset.state = "error";
		status.textContent = msg;
	};
	const setOk = (msg: string) => {
		clearErr();
		status.textContent = msg;
	};
	const setBusy = (next: boolean) => {
		busy = next;
		button.disabled = next;
		input.disabled = next;
	};

	const isResetInput = (trimmed: string, origin: string | null) =>
		Boolean(
			connectedOrigin &&
				!usingDefault &&
				(trimmed === "" || origin === connectedOrigin),
		);

	function updateBtn(): void {
		if (busy) return;
		const trimmed = input.value.trim();
		const typed = normalizeServerOrigin(trimmed);
		if (usingDefault && connectedOrigin) {
			const same = trimmed === "" || typed === connectedOrigin;
			button.textContent = same ? "connected" : "connect";
			button.disabled = same;
			return;
		}
		button.disabled = false;
		button.textContent = isResetInput(trimmed, typed)
			? defaultOrigin
				? "use default"
				: "disconnect"
			: "connect";
	}

	function renderSource(hasPermission: boolean): void {
		const effective = effectiveOrigin();
		const isDef = Boolean(defaultOrigin && effective === defaultOrigin);
		input.value = effective ?? "";
		if (!effective) {
			connectedOrigin = null;
			usingDefault = false;
			setOk("enter your tty1 server address (e.g. https://tty1.sregh.dev).");
		} else if (!hasPermission) {
			connectedOrigin = null;
			usingDefault = false;
			setOk(
				`${new URL(effective).host} needs access in this browser. press connect to allow it.`,
			);
		} else {
			connectedOrigin = effective;
			usingDefault = isDef;
			setOk(statusText(effective, isDef));
		}
		updateBtn();
	}

	async function revokeOld(
		oldOrigin: string,
		keepOrigin: string | null,
	): Promise<void> {
		const pat = originPermissionPattern(oldOrigin);
		if (defaultOrigin && pat === originPermissionPattern(defaultOrigin)) return;
		if (keepOrigin && pat === originPermissionPattern(keepOrigin)) return;
		await api.permissions.remove({ origins: [pat] }).catch(() => false);
	}

	async function connect(
		origin: string,
		permPromise: Promise<boolean>,
	): Promise<void> {
		const host = new URL(origin).host;
		const prev = connectedOrigin;
		const isDef = Boolean(defaultOrigin && origin === defaultOrigin);
		permGen++;
		setBusy(true);
		button.textContent = "checking…";
		setOk(`checking ${host}…`);

		try {
			if (!(await permPromise.catch(() => false))) {
				setErr(
					`failed — access to ${host} was not granted. press connect and choose allow.`,
				);
				return;
			}
			let res: Response;
			try {
				res = await fetch(`${origin}/api/version`, {
					cache: "no-store",
					credentials: "omit",
					signal: AbortSignal.timeout(PROBE_TIMEOUT_MS),
				});
			} catch {
				await revokeOld(origin, prev);
				setErr(
					`failed — could not reach ${origin}. check the address and that the server is running.`,
				);
				return;
			}
			const versions = res.ok
				? parseVersions(await res.json().catch(() => null))
				: null;
			if (!versions) {
				await revokeOld(origin, prev);
				setErr(
					`failed — ${origin} answered, but not as a tty1 server (no /api/version).`,
				);
				return;
			}
			if (isDef) await clearSourceConfig(api);
			else await saveSourceConfig(api, origin);
			if (prev && prev !== origin) {
				await clearServerCache();
				await revokeOld(prev, origin);
			}

			customOrigin = isDef ? undefined : origin;
			settings.refreshShareUrl();
			renderSource(true);
		} catch {
			await revokeOld(origin, prev);
			setErr("failed — could not save data source in this browser.");
		} finally {
			setBusy(false);
			updateBtn();
		}
	}

	async function resetToDefault(oldOrigin: string): Promise<void> {
		permGen++;
		setBusy(true);
		try {
			await clearSourceConfig(api);
			await clearServerCache();
			await revokeOld(oldOrigin, defaultOrigin);
			customOrigin = undefined;
			settings.refreshShareUrl();
			const ok = defaultOrigin
				? await hasOriginPermission(api, defaultOrigin)
				: false;
			renderSource(ok);
		} catch {
			setErr("failed — could not reset data source in this browser.");
		} finally {
			setBusy(false);
			updateBtn();
		}
	}

	input.addEventListener("input", () => {
		permGen++;
		if (status.dataset.state === "error") {
			setOk(
				connectedOrigin
					? statusText(connectedOrigin, usingDefault)
					: "enter your tty1 server address (e.g. https://tty1.sregh.dev).",
			);
		} else {
			clearErr();
		}
		updateBtn();
	});

	form.addEventListener("submit", (event) => {
		event.preventDefault();
		if (busy) return;
		const trimmed = input.value.trim();
		const origin = normalizeServerOrigin(trimmed);
		if (isResetInput(trimmed, origin) && connectedOrigin) {
			void resetToDefault(connectedOrigin);
			return;
		}
		if (
			usingDefault &&
			connectedOrigin &&
			(trimmed === "" || origin === connectedOrigin)
		) {
			return;
		}
		if (!origin) {
			permGen++;
			setErr(
				"failed — enter a full address such as https://tty1.sregh.dev or http://localhost:3000.",
			);
			return;
		}
		// Invoke synchronously before any await so Firefox preserves user gesture.
		const permPromise = api.permissions.request({
			origins: [originPermissionPattern(origin)],
		});
		void connect(origin, permPromise);
	});

	const refreshPermission = async (): Promise<void> => {
		if (busy) return;
		const reqGen = ++permGen;
		const eff = effectiveOrigin();
		if (!eff) {
			renderSource(false);
			return;
		}
		const ok = await hasOriginPermission(api, eff);
		if (!busy && reqGen === permGen) renderSource(ok);
	};

	watchSyncChanges(api, {
		onProfile: () => settings.syncFromStorage(),
		onSource(source) {
			customOrigin = source.server;
			settings.refreshShareUrl();
			void refreshPermission();
		},
	});
	api.permissions.onAdded?.addListener(() => void refreshPermission());

	await refreshPermission();
}

void main();
