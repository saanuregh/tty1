import { describe, expect, test } from "bun:test";
import { findTtyTab, openOrFocusTtyTab } from "../src/background/main.ts";
import {
	type ExtApi,
	getExtApi,
	isAllowedTag,
	isHexColor,
	isSvgTag,
	normalizeServerOrigin,
	originPermissionPattern,
	parseVersions,
	profilesEqual,
	SVG_NS,
	safeHttpUrl,
	sanitizeAttr,
} from "../src/core/core.ts";
import { cacheUrl, createCachedServerSource } from "../src/pages/server.ts";
import {
	createSyncWriter,
	hydrateMirror,
	type LocalMirror,
	watchSyncChanges,
} from "../src/pages/sync.ts";

const NEWTAB = "chrome-extension://ext-id/newtab.html";
const ORIGIN = "https://tty1.example.com";

function fakeApi(opts?: {
	sync?: Record<string, unknown>;
	syncThrows?: boolean;
	contexts?: WebExtContext[] | (() => Promise<WebExtContext[]>);
	queryTabs?: WebExtTab[];
	updateThrows?: boolean;
}) {
	const ls = new Set<WebExtStorageChangedListener>();
	const makeArea = (
		name: string,
		init: Record<string, unknown> = {},
		fail = false,
	) => {
		const map = new Map(Object.entries(structuredClone(init)));
		const failIf = () => {
			if (fail) throw new Error("fail");
		};
		return {
			map,
			api: {
				async get(keys?: string | string[] | null) {
					failIf();
					const ks = keys == null ? [...map.keys()] : [keys].flat();
					return Object.fromEntries(
						ks
							.filter((k) => map.has(k))
							.map((k) => [k, structuredClone(map.get(k))]),
					);
				},
				async set(items: Record<string, unknown>) {
					failIf();
					const ch: WebExtStorageChanges = {};
					for (const [k, v] of Object.entries(items)) {
						ch[k] = { oldValue: map.get(k), newValue: structuredClone(v) };
						map.set(k, structuredClone(v));
					}
					for (const fn of ls) fn(ch, name);
				},
				async remove(keys: string | string[]) {
					failIf();
					const ch: WebExtStorageChanges = {};
					for (const k of [keys].flat()) {
						if (map.delete(k)) ch[k] = {};
					}
					if (Object.keys(ch).length) for (const fn of ls) fn(ch, name);
				},
			},
		};
	};
	const local = makeArea("local");
	const sync = makeArea("sync", opts?.sync, opts?.syncThrows);
	const updated: number[] = [];
	const created: string[] = [];
	const api: ExtApi = {
		storage: {
			local: local.api,
			sync: sync.api,
			onChanged: {
				addListener: (f) => ls.add(f),
				removeListener: (f) => ls.delete(f),
			},
		},
		permissions: {
			contains: async () => true,
			request: async () => true,
			remove: async () => true,
		},
		runtime: {
			getURL: (p) => `chrome-extension://ext-id/${p}`,
			...(opts?.contexts !== undefined
				? {
						getContexts: async () =>
							typeof opts.contexts === "function"
								? opts.contexts()
								: (opts.contexts ?? []),
					}
				: {}),
		},
		tabs: {
			query: async () => opts?.queryTabs ?? [],
			update: async (id) => {
				if (opts?.updateThrows) throw new Error("closed");
				updated.push(id);
			},
			create: async ({ url }) => {
				if (url) created.push(url);
			},
		},
		action: { onClicked: { addListener() {}, removeListener() {} } },
	};
	return { api, local: local.map, sync: sync.map, updated, created };
}

function fakeMirror(init: Record<string, string> = {}): LocalMirror {
	const m = new Map(Object.entries(init));
	return {
		getItem: (k) => m.get(k) ?? null,
		setItem: (k, v) => void m.set(k, v),
		removeItem: (k) => void m.delete(k),
	};
}

describe("core", () => {
	test("validators and sanitizer allowlist", () => {
		expect(safeHttpUrl("https://example.com/a")).toBe("https://example.com/a");
		for (const bad of ["javascript:alert(1)", "data:text/html,x", "https://"])
			expect(safeHttpUrl(bad)).toBeNull();
		expect(
			isHexColor("#dea584") && isHexColor("#fff") && !isHexColor("red"),
		).toBe(true);
		expect(normalizeServerOrigin(" http://localhost:3000/x?a=1 ")).toBe(
			"http://localhost:3000",
		);
		for (const bad of [
			"",
			"ftp://x.com",
			"https://u:p@x.com",
			"chrome-extension://a",
		])
			expect(normalizeServerOrigin(bad)).toBeNull();
		expect(originPermissionPattern("http://localhost:3000")).toBe(
			"http://localhost/*",
		);

		expect(SVG_NS).toBe("http://www.w3.org/2000/svg");
		expect(
			isAllowedTag("ol") && isSvgTag("circle") && !isAllowedTag("script"),
		).toBe(true);
		expect(sanitizeAttr("a", "href", "https://a.com")).toBe("https://a.com");
		expect(sanitizeAttr("a", "href", "javascript:1")).toBeNull();
		expect(sanitizeAttr("a", "onclick", "1")).toBeNull();
		expect(sanitizeAttr("div", "style", "color:red")).toBeNull();
		expect(sanitizeAttr("svg", "viewBox", "0 0 8 8")).toBe("0 0 8 8");
		expect(sanitizeAttr("circle", "fill", "#dea584")).toBe("#dea584");
		expect(sanitizeAttr("circle", "fill", "url(#x)")).toBeNull();

		expect(parseVersions({ versions: { hn: 1, gh: 2, reddit: 3 } })).toEqual({
			hn: 1,
			gh: 2,
			reddit: 3,
		});
		expect(
			parseVersions({ versions: { hn: -1, gh: 0, reddit: 0 } }),
		).toBeNull();
		expect(
			profilesEqual(
				{ theme: "dark", panels: ["hn"] },
				{ panels: ["hn"], theme: "dark" },
			),
		).toBe(true);
		expect(profilesEqual({ panels: ["hn"] }, { panels: ["gh"] })).toBe(false);
	});
});

describe("background & pages", () => {
	test("findTtyTab and openOrFocusTtyTab", async () => {
		const a = fakeApi({
			contexts: [{ documentUrl: `${NEWTAB}?p=1`, tabId: 42 }],
		});
		await openOrFocusTtyTab(a.api, 1);
		expect(a.updated).toEqual([42]);

		const b = fakeApi({
			contexts: async () => {
				throw new Error("no");
			},
			queryTabs: [
				{ id: 1 },
				{ id: 2, url: "https://x.com/" },
				{ id: 9, url: NEWTAB },
			],
		});
		expect(await findTtyTab(b.api)).toBe(9);

		const c = fakeApi({
			contexts: [{ documentUrl: NEWTAB, tabId: 8 }],
			updateThrows: true,
		});
		await openOrFocusTtyTab(c.api);
		expect(c.created).toEqual([NEWTAB]);
		expect(() => getExtApi({})).toThrow();
	});

	test("sync hydrates, pushes dirty local edits, and falls back to local", async () => {
		const { api, sync } = fakeApi({
			sync: { profile: { theme: "dark" }, source: { server: `${ORIGIN}/` } },
		});
		const mirror = fakeMirror({ tty1: JSON.stringify({ theme: "light" }) });
		const h = await hydrateMirror(api, mirror);
		expect(h.profileChanged).toBe(true);
		expect(h.source).toEqual({ server: ORIGIN });

		mirror.setItem("tty1", JSON.stringify({ theme: "light" }));
		const w = createSyncWriter(api, 60_000, mirror);
		w.scheduleSave({ theme: "light" });
		expect((await hydrateMirror(api, mirror)).profile).toEqual({
			theme: "light",
		});
		expect(sync.get("profile")).toEqual({ theme: "light" });
		mirror.removeItem("tty1");
		await w.clearNow();
		const otherDevice = fakeMirror({
			tty1: JSON.stringify({ theme: "light" }),
		});
		expect(await hydrateMirror(api, otherDevice)).toEqual({
			profile: {},
			source: { server: ORIGIN },
			profileChanged: true,
		});

		const fb = fakeApi({ syncThrows: true });
		const seen: unknown[] = [];
		const shared = fakeMirror({ tty1: JSON.stringify({ theme: "dark" }) });
		const unsubSelf = watchSyncChanges(
			fb.api,
			{ onProfile: (p) => seen.push(p), onSource: () => {} },
			shared,
		);
		const wSelf = createSyncWriter(fb.api, 60_000, shared);
		wSelf.scheduleSave({ theme: "light" });
		await fb.api.storage.local.set({ profile: { theme: "dark" } });
		expect(seen).toEqual([]);
		unsubSelf();
		await wSelf.flush();

		const unsub = watchSyncChanges(
			fb.api,
			{ onProfile: (p) => seen.push(p), onSource: () => {} },
			fakeMirror(),
		);
		const w2 = createSyncWriter(fb.api, 10, fakeMirror());
		w2.scheduleSave({ panels: ["hn"] });
		await w2.flush();
		expect(fb.local.get("profile")).toEqual({ panels: ["hn"] });
		expect(seen).toEqual([{ panels: ["hn"] }]);
		unsub();
	});

	test("Cache API server source caches hits and returns stale:true offline", async () => {
		expect(cacheUrl(ORIGIN, "/f/reddit/all?v=5&subs=rust,go")).toBe(
			`${ORIGIN}/f/reddit/all?subs=rust%2Cgo`,
		);
		const map = new Map<string, Response>();
		const cache = {
			match: async (k: RequestInfo | URL) => map.get(String(k))?.clone(),
			put: async (k: RequestInfo | URL, r: Response) =>
				void map.set(String(k), r.clone()),
		} as unknown as Cache;
		const parse = (html: string) =>
			html.startsWith("<ol") ? ({ html } as unknown as HTMLElement) : null;

		let calls = 0;
		const online = createCachedServerSource(ORIGIN, {
			cache,
			parseFragment: parse,
			fetchImpl: (async (url: string | URL | Request) => {
				calls++;
				return String(url).endsWith("/api/version")
					? new Response(
							JSON.stringify({ versions: { hn: 100, gh: 200, reddit: 300 } }),
						)
					: new Response("<ol>ok</ol>", {
							headers: { "x-data-version": "100" },
						});
			}) as typeof fetch,
		});
		expect(await online.versions()).toEqual({ hn: 100, gh: 200, reddit: 300 });
		expect((await online.fragment("/f/hn/top?v=100")).ok).toBe(true);
		expect((await online.fragment("/f/hn/top?v=100")).ok).toBe(true);
		expect(calls).toBe(2);

		const offline = createCachedServerSource(ORIGIN, {
			cache,
			parseFragment: parse,
			fetchImpl: (async () => {
				throw new Error("offline");
			}) as typeof fetch,
		});
		expect(await offline.versions()).toEqual({ hn: 100, gh: 200, reddit: 300 });
		const stale = await offline.fragment("/f/hn/top?v=200");
		expect(stale.ok && stale.stale && stale.version === 100).toBe(true);
		expect((await offline.fragment("/f/hn/new?v=200")).ok).toBe(false);
	});
});
