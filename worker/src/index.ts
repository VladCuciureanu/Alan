import type { Control } from "./control";
import { isHex, requestMessage, sha256Hex, verify } from "./crypto";
import { FORMAT } from "./docs";
import { ApiError, json } from "./errors";
import { addressKey, CLOCK, Counter, LIMITS } from "./limits";
import { invitePage } from "./page";

export { Control } from "./control";

export interface Env {
	CONTROL: DurableObjectNamespace<Control>;
	/** Public half of the Alan key. */
	ALAN_KEY: string;
	/** The devices of this front desk's owner, separated by commas. */
	ADMIN_IDS: string;
	DOWNLOAD_URL: string;
	/** For rooms that have none of their own. */
	RELAY_URL?: string;
}

const requests = new Counter(LIMITS.perAddressMinute, 60);

export default {
	async fetch(request, env): Promise<Response> {
		try {
			return await answer(request, env);
		} catch (error) {
			if (error instanceof ApiError) return error.response();
			// Anything unexpected, such as a used up daily quota: no detail.
			return json(new ApiError("limit").body(), 503);
		}
	},
} satisfies ExportedHandler<Env>;

async function answer(request: Request, env: Env): Promise<Response> {
	const url = new URL(request.url);
	if (request.method !== "GET") throw new ApiError("not_found");
	if (url.pathname === "/i") return invitePage(request, env.DOWNLOAD_URL);
	if (url.pathname === "/v1/health") return json({ ok: true });
	if (url.pathname !== "/v1/live" && url.pathname !== "/v1/desk") throw new ApiError("not_found");

	const now = Math.floor(Date.now() / 1000);
	const address = addressKey(request.headers.get("CF-Connecting-IP"));
	if (!requests.take(address, now)) throw new ApiError("limit");
	// Not the object "control": that one belongs to the first Alan, whose rooms had open names.
	const desk = env.CONTROL.get(env.CONTROL.idFromName("desk"));
	if (url.pathname === "/v1/desk") return json({ format: FORMAT, desk: await desk.deskKey() });

	const { headers } = request;
	const format = headers.get("Alan-Format") ?? "";
	if (!/^\d{1,9}$/.test(format)) throw new ApiError("bad_request");
	if (Number(format) !== FORMAT) throw new ApiError(Number(format) < FORMAT ? "older_format" : "newer_format");
	const id = headers.get("Alan-Id");
	const time = headers.get("Alan-Time") ?? "";
	const nonce = headers.get("Alan-Nonce");
	const signature = headers.get("Alan-Sig");
	const invite = headers.get("Alan-Invite") ?? "";
	const good =
		isHex(id, 32) && isHex(nonce, 16) && isHex(signature, 64) && /^\d{1,12}$/.test(time) && /^[0-9a-f.]{0,258}$/.test(invite);
	if (!good || headers.get("Upgrade")?.toLowerCase() !== "websocket") throw new ApiError("bad_request");
	if (Math.abs(now - Number(time)) > CLOCK) throw new ApiError("clock");
	const message = requestMessage("GET", url.pathname + url.search, time, nonce, await sha256Hex(new Uint8Array()));
	if (!(await verify(id, signature, message))) throw new ApiError("bad_signature");

	return desk.fetch("https://desk/live", {
		headers: { Upgrade: "websocket", "X-Id": id, "X-Time": time, "X-Nonce": nonce, "X-Address": address, "X-Invite": invite },
	});
}
