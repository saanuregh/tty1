import { clearViewCookies, syncViewCookie } from "./common.ts";
import { startSettings } from "./settings-app.ts";

startSettings({
	onProfileSaved: syncViewCookie,
	onProfileCleared: clearViewCookies,
});
syncViewCookie();
