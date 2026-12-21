import {
	$,
	$$,
	DEFAULT_ORDER,
	load,
	type Profile,
	SELECTORS,
	save,
	update,
} from "./common.ts";

const PANELS: ReadonlyArray<readonly [string, string, string]> = [
	["hn", ".hn-panel", ".dot-hn"],
	["gh", ".gh-panel", ".dot-gh"],
	["reddit", ".reddit-panel", ".dot-reddit"],
];

function findOption(
	select: HTMLSelectElement | null,
	value: string,
	caseInsensitive = false,
): HTMLOptionElement | null {
	if (!select) return null;
	const needle = caseInsensitive ? value.toLowerCase() : value;
	for (const option of select.options) {
		const candidate = caseInsensitive
			? option.value.toLowerCase()
			: option.value;
		if (candidate === needle) return option;
	}
	return null;
}

function validKeys(raw: string, allowed: readonly string[]): string[] {
	return raw.split(",").filter((key) => allowed.includes(key));
}

function parseUrlProfile(): Profile {
	const params = new URLSearchParams(window.location.search);
	const profile: Profile = {};
	const langSelect = $<HTMLSelectElement>(".lang-select");
	const subSelect = $<HTMLSelectElement>(".subreddit-select");

	const panels = params.get("panels");
	if (panels) {
		const keys = validKeys(panels, DEFAULT_ORDER);
		if (keys.length) profile.panels = keys;
	}

	const order = params.get("order");
	if (order) {
		const keys = validKeys(order, DEFAULT_ORDER);
		if (keys.length) profile.order = keys;
	}

	const subs = params.get("subs");
	if (subs) {
		const values = subs.split(",").flatMap((value) => {
			const option = findOption(subSelect, value);
			return option && option.value !== "all" ? [option.value] : [];
		});
		if (values.length) profile.subs = values;
	}

	const langs = params.get("langs");
	if (langs) {
		// Normalize to the option's display text (e.g. "Rust") to match settings checkboxes.
		const values = langs.split(",").flatMap((value) => {
			const option = findOption(langSelect, value, true);
			const label = option?.textContent?.trim();
			return option && option.value !== "all" && label ? [label] : [];
		});
		if (values.length) profile.langs = values;
	}

	const page = params.get("hn");
	if (page && document.getElementById(`hn-page-${page}`))
		profile["hn-select"] = page;

	const singles = [
		["lang", langSelect, "lang-select"],
		["sub", subSelect, "subreddit-select"],
	] as const;
	for (const [param, select, key] of singles) {
		const value = params.get(param);
		const option = value ? findOption(select, value) : null;
		if (option) profile[key] = option.value;
	}

	const period = params.get("period");
	if (period && document.getElementById(`gh-tab-${period}`))
		profile.gh = `gh-tab-${period}`;

	return profile;
}

export function applyUrlProfile(): void {
	const profile = parseUrlProfile();
	if (Object.keys(profile).length === 0) return;
	save(Object.assign(load(), profile));
	history.replaceState({}, "", window.location.pathname);
}

export function applyProfile(): void {
	const profile = load();
	const { panels, subs, langs, order } = profile;

	for (const selector of SELECTORS) {
		const element = $<HTMLSelectElement>(`.${selector}`);
		if (!element) continue;
		const value = profile[selector];
		if (value && findOption(element, value)) element.value = value;
		else if (!value && findOption(element, "all")) element.value = "all";
	}

	const storedPage = profile["hn-select"];
	const pageRadio = storedPage
		? document.getElementById(`hn-page-${storedPage}`)
		: null;
	if (pageRadio instanceof HTMLInputElement) pageRadio.checked = true;
	else {
		const firstPage =
			document.querySelector<HTMLInputElement>('[name="hn-page"]');
		if (firstPage) firstPage.checked = true;
	}
	const githubRadio = profile.gh ? document.getElementById(profile.gh) : null;
	if (githubRadio instanceof HTMLInputElement) githubRadio.checked = true;
	else {
		const firstRadio =
			document.querySelector<HTMLInputElement>('[name="gh-tab"]');
		if (firstRadio) firstRadio.checked = true;
	}

	const dashboard = $(".dashboard");
	const panelOrder: readonly string[] = order || DEFAULT_ORDER;
	let visibleCount = 0;
	for (const [key, panelSelector, dotSelector] of PANELS) {
		const show = !panels || panels.includes(key);
		const index = panelOrder.indexOf(key);
		const panel = $(panelSelector);
		const dot = $(dotSelector);
		if (panel) {
			panel.classList.toggle("panel-hidden", !show);
			panel.style.order = String(index);
		}
		if (dot) {
			dot.classList.toggle("dot-hidden", !show);
			dot.style.order = String(index);
		}
		if (show) visibleCount++;
	}
	if (dashboard) dashboard.dataset.visible = String(visibleCount);

	const subredditSelect = $<HTMLSelectElement>(".subreddit-select");
	if (subredditSelect) {
		if (subs) {
			for (const option of subredditSelect.options) {
				if (option.value !== "all") {
					const included = subs.includes(option.value);
					option.hidden = !included;
					option.disabled = !included;
				}
			}
			const allList = $('.reddit-posts[data-for-sub="all"]');
			if (allList) {
				delete allList.dataset.loaded;
				delete allList.dataset.version;
			}
			if (
				subredditSelect.value !== "all" &&
				!subs.includes(subredditSelect.value)
			) {
				subredditSelect.value = "all";
				update((stored) => {
					stored["subreddit-select"] = "all";
				});
			}
		} else {
			for (const option of subredditSelect.options) {
				option.hidden = false;
				option.disabled = false;
			}
			const allList = $('.reddit-posts[data-for-sub="all"]');
			if (allList?.dataset.custom === "true") {
				delete allList.dataset.loaded;
				delete allList.dataset.version;
				delete allList.dataset.custom;
			}
		}
	}

	const languageSelect = $<HTMLSelectElement>(".lang-select");
	if (languageSelect) {
		const hasMine = languageSelect.querySelector<HTMLOptionElement>(
			'option[value="mine"]',
		);
		if (langs?.length) {
			if (!hasMine) {
				const option = document.createElement("option");
				option.value = "mine";
				option.textContent = "mine";
				const firstOption = languageSelect.options[0];
				if (firstOption) firstOption.after(option);
				else languageSelect.append(option);
			}
			const storedLanguage = profile["lang-select"];
			if (storedLanguage && findOption(languageSelect, storedLanguage))
				languageSelect.value = storedLanguage;
			for (const tab of $$(".tab-content")) {
				tab.querySelector('.repos[data-for-lang="mine"]')?.remove();
				const list = document.createElement("ol");
				list.className = "repos";
				list.dataset.forLang = "mine";
				list.style.display = "none";
				tab.appendChild(list);
			}
		} else {
			if (
				(hasMine && languageSelect.value === "mine") ||
				(!hasMine && profile["lang-select"] === "mine")
			) {
				languageSelect.value = "all";
				update((stored) => {
					stored["lang-select"] = "all";
				});
			}
			hasMine?.remove();
			for (const list of $$('.repos[data-for-lang="mine"]')) list.remove();
		}
	}
}
