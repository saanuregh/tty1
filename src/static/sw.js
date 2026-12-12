// Bump VERSION only to force-clear every cache. Stale-while-revalidate
// delivers ordinary changes on the next load.
const VERSION = "v10";
const CACHE_NAME = `tty1-${VERSION}`;

// "/" is absent on purpose: install may run during a cold start, and
// precaching the loading page would pin it as every later first paint.
// "/" is cached on its first navigation instead.
const PRECACHE = [
	"/manifest.json",
	"/icon-192.png",
	"/icon-512.png",
	"/icon-maskable-512.png",
	"/apple-touch-icon.png",
	"/favicon.svg",
];

const OFFLINE_FALLBACK =
	'<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">' +
	'<meta name="viewport" content="width=device-width,initial-scale=1">' +
	"<title>tty1 · offline</title><style>" +
	'body{background:#0a0a0a;color:#555;font-family:"JetBrains Mono","Fira Code","SF Mono","Cascadia Code","Consolas",monospace;display:flex;align-items:center;justify-content:center;height:100vh;margin:0;text-align:center}' +
	"</style></head><body><p>offline · no cached content</p></body></html>";

function isNoStore(response) {
	return (response.headers.get("cache-control") || "").includes("no-store");
}

function isPrivate(response) {
	return (response.headers.get("cache-control") || "").includes("private");
}

self.addEventListener("install", (event) => {
	event.waitUntil(
		(async () => {
			const cache = await caches.open(CACHE_NAME);
			await cache.addAll(PRECACHE);
			await self.skipWaiting();
		})(),
	);
});

self.addEventListener("activate", (event) => {
	event.waitUntil(
		(async () => {
			const names = await caches.keys();
			await Promise.all(
				names
					.filter((name) => name !== CACHE_NAME)
					.map((name) => caches.delete(name)),
			);
			await self.clients.claim();
		})(),
	);
});

self.addEventListener("fetch", (event) => {
	const url = new URL(event.request.url);
	if (event.request.method !== "GET" || url.origin !== self.location.origin)
		return;

	// Never cache API responses.
	if (url.pathname.startsWith("/api/")) return;

	// List fragments are versioned in the query string, so cache-first is safe
	// and makes repeat visits and offline filter switches instant.
	if (url.pathname.startsWith("/f/")) {
		event.respondWith(
			(async () => {
				const cache = await caches.open(CACHE_NAME);
				const cached = await cache.match(event.request);
				if (cached) return cached;
				let fresh;
				try {
					fresh = await fetch(event.request);
				} catch {
					return new Response("", { status: 503 });
				}
				const requestedVersion = url.searchParams.get("v");
				const isCustom = fresh.headers.get("x-tty1-custom") === "1";
				if (
					fresh.ok &&
					fresh.headers.get("x-data-version") === requestedVersion &&
					(!isPrivate(fresh) || isCustom)
				)
					await cache.put(event.request, fresh.clone());
				return fresh;
			})(),
		);
		return;
	}

	if (url.pathname === "/") {
		// Only navigations use the cache. The dashboard's fetch() of "/" must reach
		// the network, or the auto-update poll reads this cache back.
		if (event.request.mode !== "navigate") return;

		event.respondWith(
			(async () => {
				const cache = await caches.open(CACHE_NAME);
				// Key under "/" and ignore Vary: Cookie so filter changes or share URLs
				// never break offline reloads.
				const cached = await cache.match("/", { ignoreVary: true });
				const controller = new AbortController();
				const timer = setTimeout(() => controller.abort(), 10000);
				const refresh = fetch(event.request, {
					signal: controller.signal,
				})
					.then(async (response) => {
						if (response.ok && !isNoStore(response))
							await cache.put("/", response.clone());
						return response;
					})
					.catch(() => null)
					.finally(() => clearTimeout(timer));

				if (cached) {
					event.waitUntil(refresh);
					return cached;
				}

				const fresh = await refresh;
				if (fresh) return fresh;

				const fallback = await cache.match("/", { ignoreVary: true });
				if (fallback) return fallback;
				return new Response(OFFLINE_FALLBACK, {
					status: 503,
					headers: { "Content-Type": "text/html; charset=utf-8" },
				});
			})(),
		);
		return;
	}

	// Precache list only. Other paths, notably /settings, must reach the
	// network, or cache-first would pin an old page forever.
	if (!PRECACHE.includes(url.pathname)) return;

	event.respondWith(
		(async () => {
			const cache = await caches.open(CACHE_NAME);
			const cached = await cache.match(event.request);
			if (cached) return cached;
			let fresh;
			try {
				fresh = await fetch(event.request);
			} catch {
				return new Response("", { status: 503 });
			}
			if (fresh.ok) await cache.put(event.request, fresh.clone());
			return fresh;
		})(),
	);
});

// The page reports each provider's data version so fragments from older
// snapshots can be dropped instead of accumulating across days.
self.addEventListener("message", (event) => {
	const versions = event.data?.versions;
	if (event.data?.type !== "fragment-versions" || !versions) return;
	event.waitUntil(
		(async () => {
			const cache = await caches.open(CACHE_NAME);
			const requests = await cache.keys();
			await Promise.all(
				requests.map((request) => {
					const url = new URL(request.url);
					const provider = url.pathname.match(/^\/f\/([^/]+)\//)?.[1];
					const version = provider ? versions[provider] : undefined;
					if (version && url.searchParams.get("v") !== version)
						return cache.delete(request);
					return Promise.resolve(false);
				}),
			);
		})(),
	);
});
