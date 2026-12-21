import { clearViewCookies, syncViewCookie } from "./common.ts";
import { startDashboard } from "./dashboard-app.ts";
import { serverSource } from "./source.ts";

startDashboard({
	source: serverSource(""),
	onProfileSaved: syncViewCookie,
	onProfileCleared: clearViewCookies,
	useServiceWorker: true,
	seenDwellMs: 0,
});
syncViewCookie();
