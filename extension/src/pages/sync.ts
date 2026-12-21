/**
 * Synchronizes `localStorage["tty1"]` (blocking-paint mirror for `bootstrap.js`)
 * with `storage.sync` (`"profile"` and `"source"` keys), falling back to
 * `storage.local` if `storage.sync` is unavailable or throws.
 */

import {
	type ExtApi,
	isRecord,
	normalizeServerOrigin,
	originPermissionPattern,
	type Profile,
	profilesEqual,
	type SourceConfig,
} from "../core/core.ts";

const MIRROR_KEY = "tty1";
const DIRTY_KEY = "tty1-sync-dirty";
const PROFILE_KEY = "profile";
const SOURCE_KEY = "source";

export type LocalMirror = Pick<Storage, "getItem" | "setItem" | "removeItem">;

const defaultMirror = (): LocalMirror | undefined =>
	typeof localStorage !== "undefined" ? localStorage : undefined;

function readMirror(mirror: LocalMirror | undefined): Profile {
	try {
		const raw = mirror?.getItem(MIRROR_KEY);
		const parsed = raw ? (JSON.parse(raw) as unknown) : null;
		return isRecord(parsed) ? (parsed as Profile) : {};
	} catch {
		return {};
	}
}

function writeMirror(
	mirror: LocalMirror | undefined,
	profile: Profile | null,
): void {
	try {
		if (!profile || Object.keys(profile).length === 0)
			mirror?.removeItem(MIRROR_KEY);
		else mirror?.setItem(MIRROR_KEY, JSON.stringify(profile));
	} catch {}
}

function isDirty(mirror: LocalMirror | undefined): boolean {
	try {
		return mirror?.getItem(DIRTY_KEY) === "1";
	} catch {
		return false;
	}
}

function setDirty(mirror: LocalMirror | undefined, dirty: boolean): void {
	try {
		if (dirty) mirror?.setItem(DIRTY_KEY, "1");
		else mirror?.removeItem(DIRTY_KEY);
	} catch {}
}

function parseSource(raw: unknown): SourceConfig {
	if (!isRecord(raw) || typeof raw.server !== "string") return {};
	const server = normalizeServerOrigin(raw.server);
	return server ? { server } : {};
}

async function withSync<T>(
	api: ExtApi,
	op: (area: WebExtStorageArea) => Promise<T>,
): Promise<T> {
	if (api.storage.sync) {
		try {
			return await op(api.storage.sync);
		} catch {}
	}
	return op(api.storage.local);
}

export function hasOriginPermission(
	api: ExtApi,
	origin: string,
): Promise<boolean> {
	return api.permissions
		.contains({ origins: [originPermissionPattern(origin)] })
		.catch(() => false);
}

export async function hydrateMirror(
	api: ExtApi,
	mirror: LocalMirror | undefined = defaultMirror(),
): Promise<{
	profile: Profile;
	source: SourceConfig;
	profileChanged: boolean;
}> {
	const stored = await withSync(api, (area) =>
		area.get([PROFILE_KEY, SOURCE_KEY]),
	);
	const syncProfile = isRecord(stored[PROFILE_KEY])
		? (stored[PROFILE_KEY] as Profile)
		: null;
	const source = parseSource(stored[SOURCE_KEY]);
	const local = readMirror(mirror);

	// Push pending local edits if the previous page closed before debounce fired.
	if (isDirty(mirror)) {
		await withSync(api, (area) =>
			Object.keys(local).length === 0
				? area.remove(PROFILE_KEY)
				: area.set({ [PROFILE_KEY]: local }),
		)
			.then(() => {
				if (profilesEqual(readMirror(mirror), local)) setDirty(mirror, false);
			})
			.catch(() => {});
		return { profile: local, source, profileChanged: false };
	}

	const next = syncProfile ?? {};
	if (!profilesEqual(local, next)) {
		writeMirror(mirror, syncProfile);
		return { profile: next, source, profileChanged: true };
	}
	return { profile: next, source, profileChanged: false };
}

export interface SyncWriter {
	scheduleSave(profile: Profile): void;
	clearNow(): Promise<void>;
	flush(): Promise<void>;
}

export function createSyncWriter(
	api: ExtApi,
	debounceMs = 500,
	mirror: LocalMirror | undefined = defaultMirror(),
): SyncWriter {
	let timer: ReturnType<typeof setTimeout> | undefined;
	let pending: Profile | null = null;
	let gen = 0;
	let queue: Promise<void> = Promise.resolve();

	function enqueue(
		targetGen: number,
		targetSnapshot: Profile,
		op: (area: WebExtStorageArea) => Promise<void>,
	): Promise<void> {
		queue = queue.then(() =>
			withSync(api, op)
				.then(() => {
					if (
						gen === targetGen &&
						profilesEqual(readMirror(mirror), targetSnapshot)
					) {
						setDirty(mirror, false);
					}
				})
				.catch(() => {}),
		);
		return queue;
	}

	function flush(): Promise<void> {
		clearTimeout(timer);
		timer = undefined;
		if (!pending) return queue;
		const snapshot = pending;
		const targetGen = gen;
		pending = null;
		return enqueue(targetGen, snapshot, (area) =>
			area.set({ [PROFILE_KEY]: snapshot }),
		);
	}

	return {
		scheduleSave(profile: Profile) {
			gen++;
			pending = structuredClone(profile);
			setDirty(mirror, true);
			clearTimeout(timer);
			timer = setTimeout(() => void flush(), debounceMs);
		},
		clearNow() {
			clearTimeout(timer);
			timer = undefined;
			pending = null;
			const targetGen = ++gen;
			setDirty(mirror, true);
			return enqueue(targetGen, {}, (area) => area.remove(PROFILE_KEY));
		},
		flush,
	};
}

export function flushOnExit(writer: SyncWriter): void {
	window.addEventListener("pagehide", () => void writer.flush());
	document.addEventListener("visibilitychange", () => {
		if (document.visibilityState === "hidden") void writer.flush();
	});
}

export const saveSourceConfig = (api: ExtApi, server: string): Promise<void> =>
	withSync(api, (area) =>
		area.set({
			[SOURCE_KEY]: { server: normalizeServerOrigin(server) ?? server },
		}),
	);

export const clearSourceConfig = (api: ExtApi): Promise<void> =>
	withSync(api, (area) => area.remove(SOURCE_KEY));

export function watchSyncChanges(
	api: ExtApi,
	handlers: {
		onProfile(profile: Profile): void;
		onSource(source: SourceConfig): void;
	},
	mirror: LocalMirror | undefined = defaultMirror(),
): () => void {
	const listener: WebExtStorageChangedListener = (changes, areaName) => {
		if (areaName !== "sync" && areaName !== "local") return;
		if (Object.hasOwn(changes, PROFILE_KEY) && !isDirty(mirror)) {
			const raw = changes[PROFILE_KEY]?.newValue;
			const next = isRecord(raw) ? (raw as Profile) : {};
			if (!profilesEqual(readMirror(mirror), next)) {
				writeMirror(mirror, raw === undefined ? null : next);
				handlers.onProfile(next);
			}
		}
		if (Object.hasOwn(changes, SOURCE_KEY)) {
			handlers.onSource(parseSource(changes[SOURCE_KEY]?.newValue));
		}
	};
	api.storage.onChanged.addListener(listener);
	const onStorage = (event: StorageEvent) => {
		if (event.key === MIRROR_KEY || event.key === null) {
			handlers.onProfile(readMirror(mirror));
		}
	};
	const hasWindow =
		typeof window !== "undefined" &&
		typeof window.addEventListener === "function";
	if (hasWindow) window.addEventListener("storage", onStorage);
	return () => {
		api.storage.onChanged.removeListener(listener);
		if (hasWindow) window.removeEventListener("storage", onStorage);
	};
}
