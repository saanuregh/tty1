// Small Bun.WebView helpers for the browser smoke test.
import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

// To bump axe-core: change the version, then set the hash to the output of
// curl -s <AXE_URL> | openssl dgst -sha384 -binary | openssl base64 -A
const AXE_VERSION = "4.14.1";
const AXE_SHA384 =
	"sha384-xt1SFg49QaDwsyt0Xfs2XAyBtYPClXl3X2q5OOLeGAUmq9jZTYIMdztpF99WdhiH";
const AXE_URL = `https://cdn.jsdelivr.net/npm/axe-core@${AXE_VERSION}/axe.min.js`;

const openViews = new Set();
// cdp() allows one call in flight per view, so every call goes through a
// per-view serial queue.
const cdpQueues = new WeakMap();
let defaultErrors = null;

export function setDefaultErrorCollector(errors) {
	defaultErrors = errors;
}

export function cdp(view, method, params) {
	const previous = cdpQueues.get(view) || Promise.resolve();
	const call = previous.catch(() => {}).then(() => view.cdp(method, params));
	cdpQueues.set(view, call);
	return call;
}

function backend() {
	const path = process.env.CHROME_PATH;
	return path ? { type: "chrome", path } : { type: "chrome" };
}

// Opens a view on about:blank (cdp() needs a prior navigation), applies the
// emulation, and returns it. `fresh` clears the origin's storage, cookies,
// and service workers; all views share one Chrome profile.
export async function newView({
	origin,
	width = 1280,
	height = 900,
	mobile = false,
	touch = false,
	javaScriptEnabled = true,
	serviceWorkers = "allow",
	fresh = true,
	errors = defaultErrors,
} = {}) {
	const view = new Bun.WebView({
		width,
		height,
		backend: backend(),
		console: (type, ...args) => {
			if (errors && type === "error") errors.push(args.join(" "));
		},
	});
	openViews.add(view);
	await view.navigate("about:blank");
	if (errors) {
		view.addEventListener("Runtime.exceptionThrown", (event) => {
			const details = event.data.exceptionDetails;
			errors.push(details?.exception?.description || details?.text);
		});
		await cdp(view, "Runtime.enable");
	}
	if (fresh)
		await cdp(view, "Storage.clearDataForOrigin", {
			origin,
			storageTypes: "all",
		});
	if (mobile)
		await cdp(view, "Emulation.setDeviceMetricsOverride", {
			width,
			height,
			deviceScaleFactor: 1,
			mobile: true,
		});
	if (touch)
		await cdp(view, "Emulation.setTouchEmulationEnabled", {
			enabled: true,
			maxTouchPoints: 5,
		});
	if (!javaScriptEnabled)
		await cdp(view, "Emulation.setScriptExecutionDisabled", { value: true });
	if (serviceWorkers === "block") {
		await cdp(view, "Network.enable");
		await cdp(view, "Network.setBypassServiceWorker", { bypass: true });
	}
	return view;
}

export function closeView(view) {
	openViews.delete(view);
	view.close();
}

export function closeAllViews() {
	for (const view of openViews) view.close();
	openViews.clear();
}

export async function waitFor(view, expression, { timeout = 5000 } = {}) {
	const deadline = Date.now() + timeout;
	for (;;) {
		if (await view.evaluate(`Boolean(${expression})`)) return;
		if (Date.now() > deadline)
			throw new Error(
				`timed out after ${timeout} ms waiting for ${expression}`,
			);
		await Bun.sleep(50);
	}
}

const s = (value) => JSON.stringify(value);
// Same rule as Playwright: a non-empty box and not visibility:hidden.
const visibleExpression = (selector) =>
	`((el) => !!el && el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0 && getComputedStyle(el).visibility !== "hidden")(document.querySelector(${s(selector)}))`;

export function waitForSelector(
	view,
	selector,
	{ state = "visible", timeout } = {},
) {
	const expression =
		state === "attached"
			? `document.querySelector(${s(selector)})`
			: visibleExpression(selector);
	return waitFor(view, expression, { timeout });
}

export const isVisible = (view, selector) =>
	view.evaluate(visibleExpression(selector));

export const count = (view, selector) =>
	view.evaluate(`document.querySelectorAll(${s(selector)}).length`);

export const attr = (view, selector, name) =>
	view.evaluate(
		`document.querySelector(${s(selector)}).getAttribute(${s(name)})`,
	);

export const text = (view, selector) =>
	view.evaluate(`document.querySelector(${s(selector)}).textContent`);

export const focus = (view, selector) =>
	view.evaluate(`(document.querySelector(${s(selector)}).focus(), true)`);

export function selectOption(view, selector, value) {
	return view.evaluate(`(() => {
		const select = document.querySelector(${s(selector)});
		select.value = ${s(value)};
		select.dispatchEvent(new Event("input", { bubbles: true }));
		select.dispatchEvent(new Event("change", { bubbles: true }));
		return true;
	})()`);
}

export async function setOffline(view, offline) {
	await cdp(view, "Network.enable");
	await cdp(view, "Network.emulateNetworkConditions", {
		offline,
		latency: 0,
		downloadThroughput: -1,
		uploadThroughput: -1,
	});
}

// Pauses every request to `origin` and answers it with what `handler`
// returns: { fulfill: { status, headers, body } }, { abort: true }, or
// nothing to continue. Requests a service worker answers skip this, so
// routed views should block service workers.
export async function route(view, origin, handler) {
	view.addEventListener("Fetch.requestPaused", async (event) => {
		const { requestId, request } = event.data;
		let action;
		try {
			action = await handler(request);
		} catch (error) {
			console.error(error);
		}
		let reply = ["Fetch.continueRequest", { requestId }];
		if (action?.abort)
			reply = ["Fetch.failRequest", { requestId, errorReason: "Failed" }];
		else if (action?.fulfill) {
			const { status = 200, headers = {}, body = "" } = action.fulfill;
			reply = [
				"Fetch.fulfillRequest",
				{
					requestId,
					responseCode: status,
					responseHeaders: Object.entries(headers).map(([name, value]) => ({
						name,
						value,
					})),
					body: Buffer.from(body).toString("base64"),
				},
			];
		}
		// A request cancelled or a view closed while paused rejects the reply;
		// that is not a test failure.
		await cdp(view, ...reply).catch(() => {});
	});
	await cdp(view, "Fetch.enable", {
		patterns: [{ urlPattern: `${origin}/*` }],
	});
}

let axeSource;
async function loadAxe() {
	if (!axeSource) {
		const cachePath = path.join(tmpdir(), `tty1-axe-${AXE_VERSION}.min.js`);
		const hashOf = (text) =>
			`sha384-${new Bun.CryptoHasher("sha384").update(text).digest("base64")}`;
		try {
			const cached = await readFile(cachePath, "utf8");
			if (hashOf(cached) === AXE_SHA384) {
				axeSource = cached;
				return axeSource;
			}
		} catch {}
		const response = await fetch(AXE_URL);
		assert.equal(response.status, 200, `fetch ${AXE_URL}`);
		const source = await response.text();
		assert.equal(hashOf(source), AXE_SHA384, `${AXE_URL} hash mismatch`);
		await writeFile(cachePath, source).catch(() => {});
		axeSource = source;
	}
	return axeSource;
}

// Intercepts /api/version and /f/hn/top with controllable version and row ids.
export function routeHnTop(view, base, realVersions, getState, renderRow) {
	return route(view, base, (request) => {
		const url = new URL(request.url);
		const { version, ids } = getState();
		if (url.pathname === "/api/version")
			return {
				fulfill: {
					headers: {
						"content-type": "application/json",
						"cache-control": "no-store",
					},
					body: JSON.stringify({ versions: { ...realVersions, hn: version } }),
				},
			};
		if (url.pathname.startsWith("/f/hn/top")) {
			const items = ids.map(renderRow).join("");
			return {
				fulfill: {
					headers: {
						"content-type": "text/html",
						"x-data-version": String(version),
					},
					body: `<ol class="stories" data-for-page="top" data-loaded="true" data-version="${version}"><li class="empty-state">no stories</li>${items}</ol>`,
				},
			};
		}
	});
}

export async function assertAccessible(view, label) {
	const source = await loadAxe();
	if (!(await view.evaluate("typeof window.axe === 'object'")))
		await view.evaluate(`(() => { ${source}; return true })()`);
	const violations = await view.evaluate(`axe.run().then((results) =>
		results.violations.map((violation) => ({
			id: violation.id,
			impact: violation.impact,
			targets: violation.nodes.map((node) => node.target),
		})))`);
	assert.deepEqual(violations, [], `${label} accessibility violations`);
}

// Bun.WebView has no network-idle wait; navigation resolves on load, then
// this lets hydration fetches settle.
export async function goto(view, url) {
	await view.navigate(url);
	await Bun.sleep(500);
}
// Waits out colour transitions so axe never sees a half-faded button.
export const setTheme = (view, theme) =>
	view.evaluate(`(() => {
		document.documentElement.dataset.theme = "${theme}";
		getComputedStyle(document.body).color;
		return Promise.all(document.getAnimations().map((a) => a.finished)).then(() => true);
	})()`);
