import { $, $$, getTheme, isTyping, setTheme } from "./common.ts";

type Cursor = { id: string | undefined; index: number };

let activePanel = 0;
// Each panel's last cursor, so returning to a panel or swapping in a
// refreshed list puts the cursor back on the same item.
const cursors = new Map<number, Cursor>();
// The radio that f or j/k focused; its group is a filter stop, also after an
// arrow key moves within it. A radio focused by a click is not, so j and k
// keep moving the cursor instead of the period.
let keyboardRadio: HTMLInputElement | null = null;

// Rows the cursor can sit on: the shown list's items without the empty or
// error row.
function rows(panelIndex: number): HTMLLIElement[] {
	const panel = $$(".panel")[panelIndex];
	if (!panel) return [];
	for (const list of panel.querySelectorAll<HTMLOListElement>("ol")) {
		if (list.style.display !== "none" && list.offsetParent !== null)
			return Array.from(
				list.querySelectorAll<HTMLLIElement>("li:not(.empty-state)"),
			);
	}
	return [];
}

function clearFocus(): void {
	$(".focused")?.classList.remove("focused");
}

function orderedVisiblePanels(): number[] {
	const panels = $$(".panel");
	const visible: number[] = [];
	for (const [index, panel] of panels.entries()) {
		if (!panel.classList.contains("panel-hidden")) visible.push(index);
	}
	visible.sort((a, b) => {
		const first = Number.parseInt(panels[a]?.style.order ?? "", 10) || 0;
		const second = Number.parseInt(panels[b]?.style.order ?? "", 10) || 0;
		return first - second;
	});
	return visible;
}

function setFocus(index: number, scroll = true): void {
	clearFocus();
	const item = rows(activePanel)[index];
	if (!item) return;
	cursors.set(activePanel, { id: item.dataset.id, index });
	item.classList.add("focused");
	if (scroll) item.scrollIntoView({ block: "nearest" });
}

function getFocusedItem(): HTMLLIElement | null {
	return (
		rows(activePanel).find((item) => item.classList.contains("focused")) ?? null
	);
}

function focusedIndex(): number {
	return rows(activePanel).findIndex((item) =>
		item.classList.contains("focused"),
	);
}

// The remembered item by id, else the remembered position clamped to the
// list; -1 when the panel has no cursor or no rows.
function rememberedIndex(panelIndex: number): number {
	const cursor = cursors.get(panelIndex);
	const items = rows(panelIndex);
	if (!cursor || items.length === 0) return -1;
	const byId =
		cursor.id === undefined
			? -1
			: items.findIndex((item) => item.dataset.id === cursor.id);
	return byId >= 0 ? byId : Math.min(cursor.index, items.length - 1);
}

export function restoreFocus(): void {
	const index = rememberedIndex(activePanel);
	if (index >= 0) setFocus(index, false);
}

// A keyboard switch always ends on a row when the panel has one; a pointer or
// focus switch shows only a cursor the panel already had.
function activatePanel(index: number, fromKeyboard: boolean): void {
	const panels = $$(".panel");
	activePanel = index;
	for (const [position, panel] of panels.entries())
		panel.classList.toggle("active-panel", position === index);
	clearFocus();
	const remembered = rememberedIndex(index);
	if (remembered >= 0) setFocus(remembered, fromKeyboard);
	else if (fromKeyboard && rows(index).length > 0) setFocus(0);
}

function activatePanelOf(event: Event): void {
	if (!(event.target instanceof Element)) return;
	const panel = event.target.closest(".panel");
	if (!panel) return;
	const index = Array.prototype.indexOf.call($$(".panel"), panel);
	if (index >= 0 && index !== activePanel) activatePanel(index, false);
}

// Links carry target="_blank", so a plain click opens a foreground tab on
// every platform; Shift opens the link in this tab.
function openLink(
	anchor: HTMLAnchorElement | null | undefined,
	sameTab: boolean,
): void {
	if (!anchor) return;
	if (sameTab) window.location.href = anchor.href;
	else anchor.click();
}

function isRadio(target: unknown): target is HTMLInputElement {
	return target instanceof HTMLInputElement && target.type === "radio";
}

function radioGroup(radio: HTMLInputElement): HTMLInputElement[] {
	const scope = radio.closest(".panel") ?? document;
	return Array.from(
		scope.querySelectorAll<HTMLInputElement>('input[type="radio"]'),
	).filter((other) => other.name === radio.name);
}

// A focused link, button, or summary keeps its own Enter and Space.
function isOwnControl(target: EventTarget | null): boolean {
	return (
		target instanceof Element && target.closest("a, button, summary") !== null
	);
}

// Moves a select or a radio group one step and reports it as a change.
function stepControl(
	control: HTMLSelectElement | HTMLInputElement,
	delta: number,
): void {
	let changed: HTMLElement;
	if (control instanceof HTMLSelectElement) {
		const index = control.selectedIndex + delta;
		if (index < 0 || index >= control.options.length) return;
		control.selectedIndex = index;
		changed = control;
	} else {
		const group = radioGroup(control);
		const next = group[group.indexOf(control) + delta];
		if (!next) return;
		next.checked = true;
		next.focus();
		keyboardRadio = next;
		changed = next;
	}
	changed.dispatchEvent(new Event("change", { bubbles: true }));
}

// The panel's filter stops: the checked radio of each radio group, then each
// select.
function filterStops(panel: HTMLElement): HTMLElement[] {
	const radios = Array.from(
		panel.querySelectorAll<HTMLInputElement>('input[type="radio"]'),
	);
	const groups = [...new Set(radios.map((radio) => radio.name))];
	const checked = groups.flatMap((name) => {
		const group = radios.filter((radio) => radio.name === name);
		return group.find((radio) => radio.checked) ?? group[0] ?? [];
	});
	return [...checked, ...panel.querySelectorAll<HTMLElement>("select")];
}

function focusNextFilter(): void {
	const panel = $$(".panel")[activePanel];
	if (!panel) return;
	const stops = filterStops(panel);
	if (stops.length === 0) return;
	const current = stops.findIndex((stop) => stop === document.activeElement);
	const next = stops[(current + 1) % stops.length];
	next?.focus();
	keyboardRadio = isRadio(next) ? next : null;
}

// Space expands the focused row's description; on a summary the browser
// toggles it, and on a row without one Space keeps scrolling.
function toggleDescription(event: KeyboardEvent): void {
	const details =
		getFocusedItem()?.querySelector<HTMLDetailsElement>("details.repo-desc");
	if (!details) return;
	event.preventDefault();
	details.open = !details.open;
}

function onKeyDown(event: KeyboardEvent): void {
	// Browser shortcuts such as Ctrl+F, Ctrl+C, and Cmd+1 stay the browser's.
	if (event.ctrlKey || event.metaKey || event.altKey) return;
	if (event.key === "Escape" && document.activeElement instanceof HTMLElement) {
		document.activeElement.blur();
		return;
	}
	const target = event.target;
	if (
		target instanceof HTMLSelectElement ||
		(isRadio(target) && target.name === keyboardRadio?.name)
	) {
		if (event.key === "j" || event.key === "k") {
			event.preventDefault();
			stepControl(target, event.key === "j" ? 1 : -1);
			return;
		}
		if (event.key === "h" || event.key === "l") target.blur();
		else if (event.key !== "f") return;
	}
	if (isTyping(event)) return;

	// Shift picks this tab for Enter and c; g and G are different keys.
	const key = event.key.toLowerCase();
	const item = getFocusedItem();
	const visible = orderedVisiblePanels();
	if (event.key === "h" || event.key === "l") {
		event.preventDefault();
		if (visible.length === 0) return;
		const current = visible.indexOf(activePanel);
		const delta = event.key === "h" ? -1 : 1;
		const next =
			current === -1 ? 0 : (current + delta + visible.length) % visible.length;
		const nextPanel = visible[next];
		if (nextPanel !== undefined) activatePanel(nextPanel, true);
	} else if (event.key === "1" || event.key === "2" || event.key === "3") {
		event.preventDefault();
		const panel = visible[Number(event.key) - 1];
		if (panel !== undefined) activatePanel(panel, true);
	} else if (event.key === "f") {
		event.preventDefault();
		focusNextFilter();
	} else if (event.key === "j") {
		event.preventDefault();
		const count = rows(activePanel).length;
		if (count > 0) setFocus(Math.min(focusedIndex() + 1, count - 1));
	} else if (event.key === "k") {
		event.preventDefault();
		const index = focusedIndex();
		if (index > 0) setFocus(index - 1);
	} else if (event.key === "g" || event.key === "G") {
		event.preventDefault();
		const count = rows(activePanel).length;
		if (count > 0) setFocus(event.key === "g" ? 0 : count - 1);
	} else if (event.key === " " && !event.shiftKey && !isOwnControl(target)) {
		toggleDescription(event);
	} else if (key === "enter" && item && !isOwnControl(target)) {
		event.preventDefault();
		openLink(item.querySelector("a"), event.shiftKey);
	} else if (key === "c" && item) {
		event.preventDefault();
		openLink(
			item.querySelector<HTMLAnchorElement>("a.comments") ??
				item.querySelector("a"),
			event.shiftKey,
		);
	} else if (event.key === "r") {
		event.preventDefault();
		window.location.reload();
	} else if (event.key === "t") {
		setTheme(getTheme() === "dark" ? "light" : "dark");
	} else if (event.key === ",") {
		window.location.href = "/settings";
	}
}

// The shown list changed (a filter), so the active panel's cursor starts over.
export function resetFocus(): void {
	clearFocus();
	cursors.delete(activePanel);
}

export function initKeyboard(): void {
	const first = orderedVisiblePanels()[0];
	activatePanel(first ?? activePanel, false);
	document.addEventListener("keydown", onKeyDown);
	document.addEventListener("pointerdown", (event) => {
		keyboardRadio = null;
		activatePanelOf(event);
	});
	document.addEventListener("focusin", activatePanelOf);
}
