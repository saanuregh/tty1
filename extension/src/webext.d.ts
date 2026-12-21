/** Minimal MV3 WebExtension ambient declarations (Chrome & Firefox). */

interface WebExtEvent<T extends (...args: never[]) => void> {
	addListener(callback: T): void;
	removeListener(callback: T): void;
}

interface WebExtStorageArea {
	get(keys?: string | string[] | null): Promise<Record<string, unknown>>;
	set(items: Record<string, unknown>): Promise<void>;
	remove(keys: string | string[]): Promise<void>;
}

type WebExtStorageChanges = Record<
	string,
	{ oldValue?: unknown; newValue?: unknown }
>;
type WebExtStorageChangedListener = (
	changes: WebExtStorageChanges,
	areaName: string,
) => void;

interface WebExtPermissionsRequest {
	origins?: string[];
}

interface WebExtContext {
	documentUrl?: string;
	tabId?: number;
}

interface WebExtTab {
	id?: number;
	windowId?: number;
	url?: string;
}

interface WebExtNamespace {
	storage: {
		local: WebExtStorageArea;
		sync?: WebExtStorageArea;
		onChanged: WebExtEvent<WebExtStorageChangedListener>;
	};
	permissions: {
		contains(p: WebExtPermissionsRequest): Promise<boolean>;
		request(p: WebExtPermissionsRequest): Promise<boolean>;
		remove(p: WebExtPermissionsRequest): Promise<boolean>;
		onAdded?: WebExtEvent<(p: WebExtPermissionsRequest) => void>;
	};
	runtime: {
		getURL(path: string): string;
		getContexts?: (filter: {
			contextTypes?: string[];
			windowIds?: number[];
		}) => Promise<WebExtContext[]>;
	};
	tabs: {
		query(info: { windowId?: number; url?: string }): Promise<WebExtTab[]>;
		update(tabId: number, props: { active?: boolean }): Promise<unknown>;
		create(props: { url?: string }): Promise<unknown>;
	};
	action: {
		onClicked: WebExtEvent<(tab: WebExtTab) => void>;
	};
}

declare var browser: WebExtNamespace | undefined;
declare var chrome: WebExtNamespace | undefined;
