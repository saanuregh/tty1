/**
 * Cached server-backed `Source` + XSS-safe `DOMParser` allowlist sanitizer.
 * Uses the browser Cache API (`caches.open`) for instant New Tab paint and
 * offline fallback, and never touches `innerHTML` or `outerHTML`.
 */

import type { FragmentResult, Source } from "../../../src/static/js/source.ts";
import {
	isAllowedTag,
	isSvgTag,
	parseVersions,
	SVG_NS,
	sanitizeAttr,
	type Versions,
} from "../core/core.ts";

const CACHE_NAME = "tty1-ext-v1";
const TIMEOUT_MS = 10_000;
const DROP_SUBTREE = new Set([
	"script",
	"style",
	"iframe",
	"object",
	"embed",
	"template",
	"noscript",
]);

function cloneClean(source: Element, tag: string): Element {
	const el = isSvgTag(tag)
		? document.createElementNS(SVG_NS, tag)
		: document.createElement(tag);
	let hasHref = false;
	for (const attr of Array.from(source.attributes)) {
		const val = sanitizeAttr(tag, attr.name, attr.value);
		if (val === null) continue;
		const name = attr.name.toLowerCase();
		const out = name === "viewbox" ? "viewBox" : name;
		el.setAttribute(out, val);
		if (tag === "a" && out === "href") hasHref = true;
	}
	if (tag === "a") {
		el.setAttribute("rel", "noopener noreferrer");
		if (!hasHref) el.setAttribute("href", "#");
	}
	appendClean(source, el);
	return el;
}

function appendClean(source: Node, target: Element): void {
	for (const child of Array.from(source.childNodes)) {
		if (child.nodeType === Node.TEXT_NODE) {
			target.appendChild(document.createTextNode(child.nodeValue ?? ""));
		} else if (child.nodeType === Node.ELEMENT_NODE) {
			const el = child as Element;
			const tag = el.tagName.toLowerCase();
			if (DROP_SUBTREE.has(tag)) continue;
			if (isAllowedTag(tag)) target.appendChild(cloneClean(el, tag));
			else appendClean(el, target);
		}
	}
}

export function sanitizeFragmentHtml(html: string): HTMLElement | null {
	const root = new DOMParser()
		.parseFromString(html, "text/html")
		.body.querySelector("ol");
	return root ? (cloneClean(root, "ol") as HTMLElement) : null;
}

export function cacheUrl(origin: string, url: string): string {
	const parsed = new URL(url, origin);
	const params = Array.from(parsed.searchParams.entries())
		.filter(([k]) => k !== "v")
		.sort(([a, av], [b, bv]) =>
			a < b ? -1 : a > b ? 1 : av < bv ? -1 : av > bv ? 1 : 0,
		);
	const query = new URLSearchParams(params).toString();
	return `${origin}${parsed.pathname}${query ? `?${query}` : ""}`;
}

async function openCache(): Promise<Cache | null> {
	try {
		return typeof caches !== "undefined" ? await caches.open(CACHE_NAME) : null;
	} catch {
		return null;
	}
}

export async function clearServerCache(): Promise<void> {
	try {
		if (typeof caches !== "undefined") await caches.delete(CACHE_NAME);
	} catch {}
}

export async function readCachedVersions(
	origin: string,
	cache?: Cache | null,
): Promise<Versions | null> {
	const store = cache === undefined ? await openCache() : cache;
	const hit = await store
		?.match(`${origin}/api/version`)
		.catch(() => undefined);
	return hit ? parseVersions(await hit.json().catch(() => null)) : null;
}

export function createCachedServerSource(
	origin: string,
	opts?: {
		fetchImpl?: typeof fetch;
		cache?: Cache | null;
		parseFragment?: (html: string) => HTMLElement | null;
	},
): Source {
	const doFetch = opts?.fetchImpl ?? globalThis.fetch;
	const parseFragment = opts?.parseFragment ?? sanitizeFragmentHtml;
	const getCache = () =>
		opts?.cache !== undefined ? Promise.resolve(opts.cache) : openCache();

	async function versions(): Promise<Versions | null> {
		const cache = await getCache();
		try {
			const res = await doFetch(`${origin}/api/version`, {
				cache: "no-store",
				credentials: "omit",
				signal: AbortSignal.timeout(TIMEOUT_MS),
			});
			if (res.ok) {
				const parsed = parseVersions(await res.json().catch(() => null));
				if (parsed) {
					await cache
						?.put(
							`${origin}/api/version`,
							new Response(JSON.stringify({ versions: parsed }), {
								headers: { "content-type": "application/json" },
							}),
						)
						.catch(() => {});
					return parsed;
				}
			}
		} catch {}
		return readCachedVersions(origin, cache);
	}

	async function fragment(url: string): Promise<FragmentResult> {
		const requestedV =
			Number.parseInt(new URL(url, origin).searchParams.get("v") || "0", 10) ||
			0;
		const cache = await getCache();
		const key = cacheUrl(origin, url);
		const cachedRes = await cache?.match(key).catch(() => undefined);
		const cachedV = cachedRes
			? Number.parseInt(cachedRes.headers.get("x-data-version") || "0", 10) || 0
			: 0;

		const fromCache = async (
			stale: boolean,
		): Promise<FragmentResult | null> => {
			if (!cachedRes) return null;
			const element = parseFragment(await cachedRes.clone().text());
			return element
				? {
						ok: true,
						element,
						version: cachedV,
						...(stale ? { stale: true } : {}),
					}
				: null;
		};

		if (cachedRes && (requestedV === 0 || cachedV === requestedV)) {
			const hit = await fromCache(false);
			if (hit) return hit;
		}

		let res: Response;
		try {
			res = await doFetch(`${origin}${url}`, {
				credentials: "omit",
				signal: AbortSignal.timeout(TIMEOUT_MS),
			});
		} catch {
			return (
				(await fromCache(true)) ?? {
					ok: false,
					version: 0,
					reason: "network-error",
				}
			);
		}

		const serverV =
			Number.parseInt(res.headers.get("x-data-version") || "0", 10) || 0;
		if (!res.ok) {
			return (
				(await fromCache(true)) ?? {
					ok: false,
					version: serverV,
					reason: "http-error",
				}
			);
		}

		const html = await res.text().catch(() => null);
		if (html === null) {
			return (
				(await fromCache(true)) ?? {
					ok: false,
					version: serverV,
					reason: "network-error",
				}
			);
		}
		const element = parseFragment(html);
		if (!element) {
			return { ok: false, version: serverV, reason: "empty-fragment" };
		}

		await cache
			?.put(
				key,
				new Response(html, {
					headers: {
						"content-type": "text/html; charset=utf-8",
						"x-data-version": String(serverV),
					},
				}),
			)
			.catch(() => {});

		return { ok: true, element, version: serverV };
	}

	return { versions, fragment };
}
