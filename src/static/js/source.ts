export const PROVIDERS = ["hn", "gh", "reddit"] as const;
export type Provider = (typeof PROVIDERS)[number];

export type Versions = Partial<Record<Provider, number>>;

export type FragmentResult =
	| { ok: true; element: HTMLElement; version: number; stale?: boolean }
	| { ok: false; version: number; reason?: string };

export interface Source {
	versions(): Promise<Versions | null>;
	fragment(url: string): Promise<FragmentResult>;
}

/**
 * Default web-app source: fetches `/api/version` and `/f/*` HTML fragments
 * from the given origin (`""` for same-origin web app).
 */
export function serverSource(origin: string): Source {
	return {
		async versions() {
			const response = await fetch(`${origin}/api/version`, {
				cache: "no-store",
			}).catch(() => null);
			if (!response?.ok) return null;
			const data = (await response.json().catch(() => null)) as {
				versions?: Partial<Record<Provider, unknown>>;
			} | null;
			if (!data?.versions) return null;
			const versions: Versions = {};
			for (const provider of PROVIDERS) {
				const value = data.versions[provider];
				if (typeof value === "number") versions[provider] = value;
			}
			return versions;
		},

		async fragment(url: string): Promise<FragmentResult> {
			const response = await fetch(`${origin}${url}`).catch(() => null);
			const serverVersion = response
				? Number.parseInt(response.headers.get("x-data-version") || "0", 10) ||
					0
				: 0;
			if (!response?.ok) {
				return { ok: false, version: serverVersion, reason: "http-error" };
			}
			const html = await response.text();
			const template = document.createElement("template");
			template.innerHTML = html.trim();
			const element = template.content.firstElementChild as HTMLElement | null;
			if (!element) {
				return { ok: false, version: serverVersion, reason: "empty-fragment" };
			}
			return { ok: true, element, version: serverVersion };
		},
	};
}
