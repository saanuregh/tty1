#!/usr/bin/env bun
/**
 * Builds unpacked Chrome and Firefox MV3 extensions (`--pack` also writes
 * deterministic `.zip` / `.xpi` archives; `--icons` regenerates committed icons).
 */

import {
	cpSync,
	existsSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	writeFileSync,
} from "node:fs";
import path from "node:path";
import { deflateRawSync } from "node:zlib";

const ROOT = path.resolve(import.meta.dir, "../..");
const EXT_DIR = path.join(ROOT, "extension");
const DIST_DIR = path.join(EXT_DIR, "dist");
const GENERATED = path.join(DIST_DIR, "generated");
const ICONS_DIR = path.join(EXT_DIR, "icons");
const SIZES = [16, 32, 48, 128] as const;
const DOS_DATE = ((2025 - 1980) << 9) | (1 << 5) | 1;

const ICON_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" rx="4" fill="#0a0a0a"/><path d="M12 17h6M6 15l4-4-4-4" fill="none" stroke="#e0e0e0" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>\n`;

function run(cmd: string[]): void {
	const proc = Bun.spawnSync(cmd, {
		cwd: ROOT,
		stdout: "inherit",
		stderr: "inherit",
	});
	if (proc.exitCode !== 0) {
		throw new Error(`command failed (${proc.exitCode}): ${cmd.join(" ")}`);
	}
}

function generateIcons(): void {
	const src = path.join(ROOT, "src/static/icons/icon-512.png");
	mkdirSync(ICONS_DIR, { recursive: true });
	writeFileSync(path.join(ICONS_DIR, "icon.svg"), ICON_SVG);
	for (const s of SIZES) {
		run([
			"magick",
			src,
			"-filter",
			"Lanczos",
			"-resize",
			`${s}x${s}`,
			"-strip",
			path.join(ICONS_DIR, `icon-${s}.png`),
		]);
	}
}

function buildAll(): string {
	rmSync(GENERATED, { recursive: true, force: true });
	mkdirSync(GENERATED, { recursive: true });
	run([
		"cargo",
		"run",
		"--locked",
		"--quiet",
		"--",
		"export-extension",
		GENERATED,
	]);
	const version = (
		JSON.parse(
			readFileSync(path.join(GENERATED, "chrome.manifest.json"), "utf8"),
		) as { version: string }
	).version;

	const stage = path.join(DIST_DIR, ".bundle");
	rmSync(stage, { recursive: true, force: true });
	mkdirSync(stage, { recursive: true });

	const js: ReadonlyArray<readonly [string, string]> = [
		["src/background/main.ts", "background.js"],
		["src/pages/newtab.ts", "newtab.js"],
		["src/pages/settings.ts", "settings.js"],
	];
	const css: ReadonlyArray<readonly [string, string]> = [
		["src/pages/newtab.css", "newtab.css"],
		["src/pages/settings.css", "settings.css"],
	];
	for (const [entry, out] of js) {
		run([
			process.execPath,
			"build",
			path.join(EXT_DIR, entry),
			"--target=browser",
			"--format=iife",
			"--outfile",
			path.join(stage, out),
		]);
	}
	for (const [entry, out] of css) {
		run([
			process.execPath,
			"build",
			path.join(EXT_DIR, entry),
			"--minify",
			"--outfile",
			path.join(stage, out),
		]);
	}

	for (const target of ["chrome", "firefox"] as const) {
		const dir = path.join(DIST_DIR, target);
		rmSync(dir, { recursive: true, force: true });
		mkdirSync(path.join(dir, "icons"), { recursive: true });
		for (const f of ["newtab.html", "settings.html", "bootstrap.js"]) {
			cpSync(path.join(GENERATED, f), path.join(dir, f));
		}
		for (const [, out] of [...js, ...css]) {
			cpSync(path.join(stage, out), path.join(dir, out));
		}
		cpSync(
			path.join(ROOT, "src/static/icons/favicon.svg"),
			path.join(dir, "favicon.svg"),
		);
		for (const s of SIZES) {
			const src = path.join(ICONS_DIR, `icon-${s}.png`);
			if (!existsSync(src)) throw new Error(`missing ${src}; run ext-icons`);
			cpSync(src, path.join(dir, "icons", `icon-${s}.png`));
		}
		if (target === "firefox") {
			cpSync(
				path.join(ICONS_DIR, "icon.svg"),
				path.join(dir, "icons/favicon.svg"),
			);
		}
		cpSync(
			path.join(GENERATED, `${target}.manifest.json`),
			path.join(dir, "manifest.json"),
		);
	}
	rmSync(stage, { recursive: true, force: true });
	return version;
}

function collectFiles(root: string, prefix = ""): string[] {
	return readdirSync(root)
		.sort()
		.flatMap((name) => {
			const full = path.join(root, name);
			const rel = prefix ? `${prefix}/${name}` : name;
			return statSync(full).isDirectory() ? collectFiles(full, rel) : [rel];
		});
}

function packZip(srcDir: string, outFile: string): void {
	const files = collectFiles(srcDir);
	const locals: Buffer[] = [];
	const centrals: Buffer[] = [];
	let offset = 0;

	for (const rel of files) {
		const name = Buffer.from(rel, "utf8");
		const data = readFileSync(path.join(srcDir, rel));
		const crc = Bun.hash.crc32(data) >>> 0;
		const deflated = deflateRawSync(data, { level: 9 });
		const useDeflate = deflated.length < data.length;
		const body = useDeflate ? deflated : data;
		const method = useDeflate ? 8 : 0;

		const lh = Buffer.alloc(30);
		lh.writeUInt32LE(0x04034b50, 0);
		lh.writeUInt16LE(20, 4);
		lh.writeUInt16LE(0x0800, 6);
		lh.writeUInt16LE(method, 8);
		lh.writeUInt16LE(DOS_DATE, 12);
		lh.writeUInt32LE(crc, 14);
		lh.writeUInt32LE(body.length, 18);
		lh.writeUInt32LE(data.length, 22);
		lh.writeUInt16LE(name.length, 26);

		const ch = Buffer.alloc(46);
		ch.writeUInt32LE(0x02014b50, 0);
		ch.writeUInt16LE((3 << 8) | 20, 4);
		ch.writeUInt16LE(20, 6);
		ch.writeUInt16LE(0x0800, 8);
		ch.writeUInt16LE(method, 10);
		ch.writeUInt16LE(DOS_DATE, 14);
		ch.writeUInt32LE(crc, 16);
		ch.writeUInt32LE(body.length, 20);
		ch.writeUInt32LE(data.length, 24);
		ch.writeUInt16LE(name.length, 28);
		ch.writeUInt32LE((0o100644 << 16) >>> 0, 38);
		ch.writeUInt32LE(offset, 42);

		locals.push(lh, name, body);
		centrals.push(ch, name);
		offset += lh.length + name.length + body.length;
	}

	const cd = Buffer.concat(centrals);
	const eocd = Buffer.alloc(22);
	eocd.writeUInt32LE(0x06054b50, 0);
	eocd.writeUInt16LE(files.length, 8);
	eocd.writeUInt16LE(files.length, 10);
	eocd.writeUInt32LE(cd.length, 12);
	eocd.writeUInt32LE(offset, 16);
	writeFileSync(outFile, Buffer.concat([...locals, cd, eocd]));
}

if (import.meta.main) {
	if (process.argv.includes("--icons")) {
		generateIcons();
		console.log("generated icons");
	} else {
		const version = buildAll();
		if (process.argv.includes("--pack")) {
			packZip(
				path.join(DIST_DIR, "chrome"),
				path.join(DIST_DIR, `tty1-chrome-v${version}.zip`),
			);
			packZip(
				path.join(DIST_DIR, "firefox"),
				path.join(DIST_DIR, `tty1-firefox-v${version}.xpi`),
			);
			console.log(`packed extension v${version}`);
		} else {
			console.log(`built extension v${version}`);
		}
	}
}
