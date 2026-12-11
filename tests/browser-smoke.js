import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { cp, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
	checkCustomListsAndSwipe,
	checkDashboard,
} from "./browser/dashboard.js";
import { checkKeyboard } from "./browser/keyboard.js";
import { checkLayout } from "./browser/layout.js";
import { checkLoadingAndRefresh, checkPrefetch } from "./browser/lists.js";
import { checkOfflineWord } from "./browser/offline.js";
import { checkPhoneLayout } from "./browser/phone.js";
import { checkSeen } from "./browser/seen.js";
import { checkSettings } from "./browser/settings.js";
import {
	closeAllViews,
	newView,
	setDefaultErrorCollector,
} from "./browser/webview.js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const binary = path.join(root, "target", "debug", "tty1");
const port = 3987;
const base = `http://127.0.0.1:${port}`;
const stateDir = await mkdtemp(path.join(tmpdir(), "tty1-browser-"));
await cp(path.join(root, "tests", "fixtures", "state"), stateDir, {
	recursive: true,
});

const server = spawn(binary, [], {
	env: {
		...process.env,
		PORT: String(port),
		STATE_DIR: stateDir,
		DISABLE_SCRAPERS: "1",
		DISABLE_REDDIT: "1",
		RUST_LOG: "error",
	},
	stdio: ["ignore", "pipe", "pipe"],
});
let serverError = "";
server.stderr.on("data", (chunk) => {
	serverError += chunk.toString();
});

async function waitForHealth() {
	const deadline = Date.now() + 15000;
	while (Date.now() < deadline) {
		if (server.exitCode !== null) {
			throw new Error(`server exited early:\n${serverError}`);
		}
		try {
			const response = await fetch(`${base}/api/health`);
			if (response.status === 200) return;
		} catch {}
		await new Promise((resolve) => setTimeout(resolve, 100));
	}
	throw new Error(`server did not become healthy:\n${serverError}`);
}

try {
	await waitForHealth();
	const errors = [];
	setDefaultErrorCollector(errors);
	const page = await newView({
		origin: base,
		width: 1280,
		height: 900,
	});

	await checkDashboard(page, base);
	await checkSettings(page, base);
	await checkCustomListsAndSwipe(page, base);
	await checkPhoneLayout(base);
	await checkOfflineWord(base);
	await checkLoadingAndRefresh(base);
	await checkKeyboard(base);
	await checkPrefetch(base);
	await checkSeen(base);

	await checkLayout(base);

	const unexpected = errors.filter(
		(error) => !error.includes("ERR_INTERNET_DISCONNECTED"),
	);
	assert.deepEqual(unexpected, [], `browser errors:\n${unexpected.join("\n")}`);
	console.log("browser smoke: ok");
} finally {
	closeAllViews();
	if (server.exitCode === null) {
		server.kill("SIGTERM");
		await new Promise((resolve) => server.once("exit", resolve));
	}
	await rm(stateDir, { recursive: true, force: true });
}
