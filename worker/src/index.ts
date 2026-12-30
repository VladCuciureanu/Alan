import type { Control } from "./control";
import { isHex, requestMessage, sha256Hex, verify } from "./crypto";
import { FORMAT } from "./docs";
import { ApiError, json, unexpected } from "./errors";
import { addressKey, CLOCK, Counter, LIMITS } from "./limits";
import { linkPage } from "./page";

export { Control } from "./control";

export interface Env {
	CONTROL: DurableObjectNamespace<Control>;
	/** Public half of the key in the setup link, a dot, and the Unix time when it ends. Means nothing once there is an owner. */
	SETUP?: string;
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
			return json(unexpected("a request", error).body(), 503);
		}
	},
} satisfies ExportedHandler<Env>;

async function answer(request: Request, env: Env): Promise<Response> {
	const url = new URL(request.url);
	if (request.method !== "GET") throw new ApiError("not_found");
	if (url.pathname === "/i") return linkPage(request, env.DOWNLOAD_URL);
	if (url.pathname === "/v1/health") return json({ ok: true });
	if (url.pathname !== "/v1/live" && url.pathname !== "/v1/desk") throw new ApiError("not_found");

	const now = Math.floor(Date.now() / 1000);
	const address = addressKey(request.headers.get("CF-Connecting-IP"));
	if (!requests.take(address, now)) throw new ApiError("limit");
	// Not the object "control": that one belongs to the first Alan, whose rooms had open names.
	const desk = env.CONTROL.get(env.CONTROL.idFromName("desk"));
	if (url.pathname === "/v1/desk") return json({ format: FORMAT, ...(await desk.about()) });

	const { headers } = request;
	const format = headers.get("Alan-Format") ?? "";
	if (!/^\d{1,9}$/.test(format)) throw new ApiError("bad_request");
	if (Number(format) !== FORMAT) throw new ApiError(Number(format) < FORMAT ? "older_format" : "newer_format");
	const id = headers.get("Alan-Id");
	const time = headers.get("Alan-Time") ?? "";
	const nonce = headers.get("Alan-Nonce");
	const signature = headers.get("Alan-Sig");
	const shown = introduction(headers);
	const good = isHex(id, 32) && isHex(nonce, 16) && isHex(signature, 64) && /^\d{1,12}$/.test(time);
	if (!good || shown === null || headers.get("Upgrade")?.toLowerCase() !== "websocket") throw new ApiError("bad_request");
	if (Math.abs(now - Number(time)) > CLOCK) throw new ApiError("clock");
	const message = requestMessage("GET", url.host, url.pathname + url.search, time, nonce, await sha256Hex(new Uint8Array()));
	if (!(await verify(id, signature, message))) throw new ApiError("bad_signature");

	return desk.fetch("https://desk/live", {
		headers: { Upgrade: "websocket", "X-Id": id, "X-Time": time, "X-Nonce": nonce, "X-Address": address, "X-Shown": shown },
	});
}

/** What a device shows that is not known here: one of these, with its kind in front. */
const SHOWN = [
	["Alan-Invite", "invite.", /^([0-9a-f]{64}\.){2}[0-9a-f]{128}$/],
	["Alan-Pass", "pass.", /^[0-9a-f]{64}\.[0-9a-f]{128}$/],
	["Alan-Owner", "", /^(setup|owner)\.[0-9a-f]{128}$/],
] as const;

/** Null if it is not as it has to be. */
function introduction(headers: Headers): string | null {
	const shown = SHOWN.filter(([name]) => headers.has(name));
	if (!shown.length) return "";
	const [name, kind, form] = shown[0]!;
	const value = headers.get(name)!;
	return shown.length === 1 && form.test(value) ? kind + value : null;
}
