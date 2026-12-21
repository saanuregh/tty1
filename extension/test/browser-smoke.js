import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { cp, mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
	assertAccessible,
	cdp,
	closeAllViews,
	closeView,
	goto,
	isVisible,
	newView,
	route,
	setDefaultErrorCollector,
	setTheme,
	text,
	waitFor,
} from "../../tests/browser/webview.js";

const root = path.resolve(
	path.dirname(fileURLToPath(import.meta.url)),
	"../..",
);
const distDir = path.join(root, "extension", "dist", "chrome");
const [apiPort, extPort] = [3988, 3989];
const [apiBase, extBase] = [
	`http://127.0.0.1:${apiPort}`,
	`http://127.0.0.1:${extPort}`,
];
const MIME = {
	".html": "text/html; charset=utf-8",
	".js": "application/javascript",
	".css": "text/css",
	".svg": "image/svg+xml",
	".png": "image/png",
};

const stateDir = await mkdtemp(path.join(tmpdir(), "tty1-ext-browser-"));
await cp(path.join(root, "tests", "fixtures", "state"), stateDir, {
	recursive: true,
});
const server = spawn(path.join(root, "target", "debug", "tty1"), [], {
	env: {
		...process.env,
		PORT: String(apiPort),
		STATE_DIR: stateDir,
		DISABLE_SCRAPERS: "1",
		DISABLE_REDDIT: "1",
		RUST_LOG: "error",
	},
	stdio: ["ignore", "pipe", "pipe"],
});

const ext = { sync: {}, local: {}, grants: new Set(), denyNext: false };
const staticServer = Bun.serve({
	hostname: "127.0.0.1",
	port: extPort,
	async fetch(req) {
		const u = new URL(req.url);
		if (u.pathname === "/__shim") {
			const b = await req.json();
			const a = b.area === "sync" ? ext.sync : ext.local;
			if (b.op === "get") {
				const ks = b.keys == null ? Object.keys(a) : [b.keys].flat();
				return Response.json(
					Object.fromEntries(ks.filter((k) => k in a).map((k) => [k, a[k]])),
				);
			}
			if (b.op === "set") {
				Object.assign(a, b.items);
				return Response.json(true);
			}
			if (b.op === "remove") {
				for (const k of [b.keys].flat()) delete a[k];
				return Response.json(true);
			}
			if (b.op === "perm-contains") {
				return Response.json((b.origins || []).every((o) => ext.grants.has(o)));
			}
			if (b.op === "perm-request") {
				if (ext.denyNext) {
					ext.denyNext = false;
					return Response.json(false);
				}
				for (const o of b.origins || []) ext.grants.add(o);
				return Response.json(true);
			}
			if (b.op === "perm-remove") {
				for (const o of b.origins || []) ext.grants.delete(o);
				return Response.json(true);
			}
		}
		if (u.pathname.startsWith("/api/") || u.pathname.startsWith("/f/")) {
			const up = await fetch(`${apiBase}${u.pathname}${u.search}`);
			const h = new Headers(up.headers);
			h.delete("content-encoding");
			h.delete("content-length");
			return new Response(await up.arrayBuffer(), {
				status: up.status,
				headers: h,
			});
		}
		const rel = u.pathname === "/" ? "newtab.html" : u.pathname.slice(1);
		try {
			return new Response(await readFile(path.join(distDir, rel)), {
				headers: {
					"content-type": MIME[path.extname(rel)] || "application/octet-stream",
					"cache-control": "no-store",
				},
			});
		} catch {
			return new Response("not found", { status: 404 });
		}
	},
});

const SHIM = `(() => {
	const call = (p) => fetch("/__shim", { method: "POST", body: JSON.stringify(p) }).then((r) => r.json());
	const ls = new Set();
	const area = (a) => ({
		get: (keys) => call({ op: "get", area: a, keys }),
		set: async (items) => { await call({ op: "set", area: a, items }); for (const f of ls) f(Object.fromEntries(Object.entries(items).map(([k, v]) => [k, { newValue: v }])), a); },
		remove: async (keys) => { await call({ op: "remove", area: a, keys }); for (const f of ls) f(Object.fromEntries([keys].flat().map((k) => [k, {}])), a); },
	});
	window.chrome = {
		storage: { local: area("local"), sync: area("sync"), onChanged: { addListener: (f) => ls.add(f), removeListener: (f) => ls.delete(f) } },
		permissions: { contains: ({ origins }) => call({ op: "perm-contains", origins }), request: ({ origins }) => call({ op: "perm-request", origins }), remove: ({ origins }) => call({ op: "perm-remove", origins }) },
		runtime: { getURL: (p) => new URL(p, location.origin).href },
		tabs: { query: async () => [], update: async () => {}, create: async () => ({}) },
		action: { onClicked: { addListener() {}, removeListener() {} } },
	};
})();`;

async function openView(opts = {}) {
	const v = await newView({
		origin: extBase,
		serviceWorkers: "block",
		...opts,
	});
	await cdp(v, "Page.enable");
	await cdp(v, "Page.addScriptToEvaluateOnNewDocument", { source: SHIM });
	return v;
}

const submit = (v, sel, val) =>
	v.evaluate(
		`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.value = ${JSON.stringify(val)}; el.dispatchEvent(new Event("input", { bubbles: true })); el.form.requestSubmit(); return true; })()`,
	);

async function checkThemes(v, label) {
	await setTheme(v, "dark");
	await assertAccessible(v, `${label} (dark)`);
	await setTheme(v, "light");
	await assertAccessible(v, `${label} (light)`);
}

try {
	for (
		let i = 0;
		i < 100 &&
		(await fetch(`${apiBase}/api/health`).catch(() => null))?.status !== 200;
		i++
	)
		await Bun.sleep(100);
	const errors = [];
	setDefaultErrorCollector(errors);
	const page = await openView();

	// 1. Revoked permission notice + axe.
	await goto(page, `${extBase}/newtab.html`);
	await waitFor(page, `document.documentElement.classList.contains("ready")`);
	assert.equal(await isVisible(page, ".setup-notice"), true);
	await checkThemes(page, "notice");

	// 2. Settings: error + zero layout shift, denied permission, connect local fixture server + axe.
	await goto(page, `${extBase}/settings.html`);
	const top = () =>
		page.evaluate(
			`document.querySelectorAll(".settings-col .settings-section")[1].getBoundingClientRect().top`,
		);
	const before = await top();
	await submit(page, "#source-url", "ftp://bad.example");
	await waitFor(
		page,
		`document.querySelector("#source-status").textContent.startsWith("failed —")`,
	);
	assert.ok(Math.abs((await top()) - before) <= 1, "zero layout shift");

	ext.denyNext = true;
	await submit(page, "#source-url", extBase);
	await waitFor(
		page,
		`document.querySelector("#source-status").textContent.includes("was not granted")`,
	);

	await submit(page, "#source-url", extBase);
	await waitFor(
		page,
		`document.querySelector("#source-status").textContent.includes("connected")`,
	);
	assert.equal(await text(page, ".source-btn"), "use default");
	await checkThemes(page, "settings");

	// 3. Connected New Tab: live fragments, SVG .lang-dot, rel, keyboard + seenDwellMs, axe.
	await goto(page, `${extBase}/newtab.html`);
	await waitFor(
		page,
		`document.querySelectorAll(".story").length > 0 && document.querySelectorAll(".repo").length > 0 && document.querySelectorAll(".reddit-post").length > 0`,
		{ timeout: 8000 },
	);
	assert.equal(
		await page.evaluate(
			`(() => { const c = document.querySelector("svg.lang-dot circle"); const r = c?.closest("svg")?.getBoundingClientRect(); return c?.namespaceURI === "http://www.w3.org/2000/svg" && r.width > 0; })()`,
		),
		true,
	);
	assert.equal(
		await page.evaluate(
			`[...document.querySelectorAll("ol a[href]")].every((a) => a.rel === "noopener noreferrer")`,
		),
		true,
	);
	await checkThemes(page, "dashboard");
	await page.evaluate(
		`document.dispatchEvent(new KeyboardEvent("keydown", { key: "j", bubbles: true }))`,
	);
	await waitFor(page, `document.querySelector(".story.focused") !== null`);
	assert.ok(await page.evaluate(`localStorage.getItem("tty1-seen")`));

	// 4. Offline Cache API stale-version fallback.
	await page.evaluate(
		`(async () => { const c = await caches.open("tty1-ext-v1"); const v = await (await c.match(location.origin + "/api/version")).json(); v.versions.hn += 999; await c.put(location.origin + "/api/version", new Response(JSON.stringify(v))); })()`,
	);
	const offline = await openView({ fresh: false });
	await route(offline, extBase, (r) =>
		/^\/(api|f)\//.test(new URL(r.url).pathname) ? { abort: true } : undefined,
	);
	await goto(offline, `${extBase}/newtab.html`);
	await waitFor(
		offline,
		`document.querySelectorAll(".story").length > 0 && document.querySelectorAll(".repo").length > 0`,
	);
	closeView(offline);

	// 5. XSS sanitization against hostile remote fragment.
	const xss = await openView({ fresh: false });
	await route(xss, extBase, (r) => {
		const p = new URL(r.url).pathname;
		if (p === "/api/version")
			return {
				fulfill: {
					headers: { "content-type": "application/json" },
					body: JSON.stringify({
						versions: { hn: 9999999999, gh: 1, reddit: 1 },
					}),
				},
			};
		if (p.startsWith("/f/hn/top"))
			return {
				fulfill: {
					headers: {
						"content-type": "text/html",
						"x-data-version": "9999999999",
					},
					body: `<ol class="stories" data-for-page="top" data-loaded="true" data-version="9999999999"><li class="story" data-id="xss"><script>window.__xss=1</script><span class="story-title"><a href="javascript:alert(1)" onclick="window.__xss=2" style="color:red">Safe</a></span><img src="x" onerror="window.__xss=3"></li></ol>`,
				},
			};
	});
	await goto(xss, `${extBase}/newtab.html`);
	await waitFor(xss, `document.querySelector('li[data-id="xss"]') !== null`);
	assert.deepEqual(
		await xss.evaluate(
			`(() => { const row = document.querySelector('li[data-id="xss"]'); const a = row.querySelector("a"); return { xss: Boolean(window.__xss), scripts: row.querySelectorAll("script").length, imgs: row.querySelectorAll("img").length, href: a.getAttribute("href"), onclick: a.getAttribute("onclick"), style: a.getAttribute("style"), title: a.textContent }; })()`,
		),
		{
			xss: false,
			scripts: 0,
			imgs: 0,
			href: "#",
			onclick: null,
			style: null,
			title: "Safe",
		},
	);
	closeView(xss);

	// 6. Reset to default restores https://tty1.sregh.dev.
	ext.grants.add("https://tty1.sregh.dev/*");
	await goto(page, `${extBase}/settings.html`);
	await submit(page, "#source-url", "");
	await waitFor(
		page,
		`document.querySelector("#source-url").value === "https://tty1.sregh.dev"`,
	);
	assert.equal(await text(page, ".source-btn"), "connected");
	assert.equal(ext.sync.source, undefined);

	assert.deepEqual(
		errors.filter(
			(e) => !/ERR_FAILED|Failed to fetch|ERR_INTERNET_DISCONNECTED/.test(e),
		),
		[],
	);
	console.log("extension browser smoke: ok");
} finally {
	closeAllViews();
	staticServer.stop(true);
	if (server.exitCode === null) {
		server.kill("SIGTERM");
		await new Promise((resolve) => server.once("exit", resolve));
	}
	await rm(stateDir, { recursive: true, force: true });
}
