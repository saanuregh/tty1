import { describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dir, "../..");
const EXT = path.join(ROOT, "extension");
const DIST = path.join(EXT, "dist");
const VERSION =
	readFileSync(path.join(ROOT, "Cargo.toml"), "utf8").match(
		/^version\s*=\s*"([^"]+)"/m,
	)?.[1] ?? "";

describe("extension build artifacts", () => {
	test("icons, manifests, bundles (zero innerHTML), and packed archives", () => {
		for (const s of [16, 32, 48, 128]) {
			const buf = readFileSync(path.join(EXT, "icons", `icon-${s}.png`));
			expect(buf.readUInt32BE(16)).toBe(s);
			expect(buf.readUInt32BE(20)).toBe(s);
		}

		for (const target of ["chrome", "firefox"] as const) {
			const dir = path.join(DIST, target);
			const m = JSON.parse(
				readFileSync(path.join(dir, "manifest.json"), "utf8"),
			);
			expect(m.version).toBe(VERSION);
			expect(m.homepage_url).toBe("https://github.com/saanuregh/tty1");
			expect(m.host_permissions).toEqual(["https://tty1.sregh.dev/*"]);
			expect(m.chrome_url_overrides).toEqual({ newtab: "newtab.html" });
			if (target === "firefox") {
				expect(m.browser_specific_settings.gecko.id).toBe("tty1@sregh.dev");
				expect(m.chrome_settings_overrides).toEqual({
					homepage: "newtab.html",
				});
				expect(existsSync(path.join(dir, "icons/favicon.svg"))).toBe(true);
			} else {
				expect(m.chrome_settings_overrides).toBeUndefined();
			}
			for (const js of [
				"bootstrap.js",
				"newtab.js",
				"settings.js",
				"background.js",
			]) {
				const content = readFileSync(path.join(dir, js), "utf8");
				expect(content.length).toBeGreaterThan(0);
				expect(content).not.toMatch(/\b(innerHTML|outerHTML)\b/);
			}
		}

		for (const file of [
			`tty1-chrome-v${VERSION}.zip`,
			`tty1-firefox-v${VERSION}.xpi`,
		]) {
			const buf = readFileSync(path.join(DIST, file));
			expect(buf.readUInt32LE(0)).toBe(0x04034b50); // local header PK\x03\x04
			expect(buf.includes(Buffer.from("manifest.json"))).toBe(true);
			expect(buf.readUInt32LE(buf.length - 22)).toBe(0x06054b50); // EOCD PK\x05\x06
		}
	});
});
