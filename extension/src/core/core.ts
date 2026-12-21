/** DOM-free core types, URL/origin validators, version checks, profile equality, and sanitizer allowlist. */

export type Provider = "hn" | "gh" | "reddit";
export type Versions = Record<Provider, number>;
export type ExtApi = WebExtNamespace;

/** Returns the native Promise-based WebExtension namespace (`browser ?? chrome`). */
export function getExtApi(
	root: { browser?: WebExtNamespace; chrome?: WebExtNamespace } = globalThis,
): ExtApi {
	const api = root.browser ?? root.chrome;
	if (!api) throw new Error("WebExtension API is not available");
	return api;
}

export interface Profile {
	theme?: "light" | "dark";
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

export interface SourceConfig {
	server?: string;
}

export const SVG_NS = "http://www.w3.org/2000/svg";

const ALLOWED_HTML = new Set([
	"ol",
	"li",
	"span",
	"a",
	"div",
	"time",
	"details",
	"summary",
]);
const ALLOWED_SVG = new Set(["svg", "circle"]);
const HEX_RE = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/;
const DATA_ATTR_RE = /^data-[a-z0-9-]+$/;
const VIEWBOX_RE = /^-?\d+(?:\.\d+)?(?:\s+-?\d+(?:\.\d+)?){3}$/;
const COORD_RE = /^-?\d+(?:\.\d+)?$/;
const RADIUS_RE = /^\d+(?:\.\d+)?$/;

export function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null && !Array.isArray(value);
}

function hasControlChar(value: string): boolean {
	for (let i = 0; i < value.length; i++) {
		const c = value.charCodeAt(i);
		if (c <= 0x1f || (c >= 0x7f && c <= 0x9f)) return true;
	}
	return false;
}

export function safeHttpUrl(raw: string): string | null {
	const trimmed = raw.trim();
	const sep = trimmed.indexOf("://");
	if (sep === -1) return null;
	const scheme = trimmed.slice(0, sep).toLowerCase();
	if (scheme !== "http" && scheme !== "https") return null;
	const rest = trimmed.slice(sep + 3);
	if (
		!rest ||
		rest.startsWith("/") ||
		/^\s/.test(rest) ||
		hasControlChar(trimmed)
	)
		return null;
	return trimmed;
}

export function isHexColor(value: string): boolean {
	return HEX_RE.test(value);
}

export function normalizeServerOrigin(raw: string): string | null {
	const trimmed = raw.trim();
	if (!trimmed || hasControlChar(trimmed)) return null;
	const sep = trimmed.indexOf("://");
	if (sep === -1) return null;
	const after = trimmed.slice(sep + 3);
	const authority = after.split(/[/?#]/, 1)[0] ?? "";
	if (!authority || authority.includes("@")) return null;
	try {
		const u = new URL(trimmed);
		if (
			(u.protocol !== "http:" && u.protocol !== "https:") ||
			u.username ||
			u.password ||
			!u.hostname ||
			u.origin === "null"
		) {
			return null;
		}
		return u.origin;
	} catch {
		return null;
	}
}

/** Portless MV3 host pattern (`https://host/*`) valid in both Chrome and Firefox. */
export function originPermissionPattern(origin: string): string {
	const u = new URL(origin);
	return `${u.protocol}//${u.hostname}/*`;
}

export function parseVersions(data: unknown): Versions | null {
	if (!isRecord(data) || !isRecord(data.versions)) return null;
	const { hn, gh, reddit } = data.versions;
	for (const v of [hn, gh, reddit]) {
		if (typeof v !== "number" || !Number.isFinite(v) || v < 0) return null;
	}
	return { hn: hn as number, gh: gh as number, reddit: reddit as number };
}

export function profilesEqual(a: Profile, b: Profile): boolean {
	const keys = new Set([...Object.keys(a), ...Object.keys(b)]) as Set<
		keyof Profile
	>;
	for (const k of keys) {
		const av = a[k];
		const bv = b[k];
		if (av === bv) continue;
		if (
			Array.isArray(av) &&
			Array.isArray(bv) &&
			av.length === bv.length &&
			av.every((v, i) => v === bv[i])
		) {
			continue;
		}
		return false;
	}
	return true;
}

export function isAllowedTag(tag: string): boolean {
	const t = tag.toLowerCase();
	return ALLOWED_HTML.has(t) || ALLOWED_SVG.has(t);
}

export function isSvgTag(tag: string): boolean {
	return ALLOWED_SVG.has(tag.toLowerCase());
}

export function sanitizeAttr(
	tag: string,
	name: string,
	value: string,
): string | null {
	const t = tag.toLowerCase();
	if (!isAllowedTag(t)) return null;
	const n = name.toLowerCase();
	if (n === "class" || DATA_ATTR_RE.test(n)) return value;
	if (n === "hidden") {
		const v = value.trim().toLowerCase();
		return v === "" || v === "hidden" ? "" : null;
	}
	if (n === "aria-hidden")
		return value === "true" || value === "false" ? value : null;
	if (t === "a") {
		if (n === "href") return safeHttpUrl(value);
		if (n === "target") return value === "_blank" ? "_blank" : null;
		if (n === "rel") {
			const toks = value.trim().toLowerCase().split(/\s+/).filter(Boolean);
			return toks.length > 0 &&
				toks.every((tok) => tok === "noopener" || tok === "noreferrer")
				? toks.join(" ")
				: null;
		}
	}
	if (t === "svg" && n === "viewbox") {
		const v = value.trim();
		return VIEWBOX_RE.test(v) ? v : null;
	}
	if (t === "circle") {
		const v = value.trim();
		if (n === "cx" || n === "cy") return COORD_RE.test(v) ? v : null;
		if (n === "r") return RADIUS_RE.test(v) ? v : null;
		if (n === "fill") return isHexColor(v) ? v : null;
	}
	return null;
}
