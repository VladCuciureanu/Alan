import type { Control } from "./control";
import { isHex, requestMessage, sha256Hex, verify } from "./crypto";
import { MAX_ENVELOPE } from "./docs";
import { ApiError, toResponse } from "./errors";
import { addressKey, CLOCK, Counter, LIMITS } from "./limits";
import { invitePage } from "./page";

export { Control } from "./control";

export interface Env {
	CONTROL: DurableObjectNamespace<Control>;
	/** Public half of the Alan key. */
	ALAN_KEY: string;
	/** Device ids, separated by commas. */
	ADMIN_IDS: string;
	DOWNLOAD_URL: string;
	/** Secret: the seed of the address key, 64 hex digits. */
	ADDRESS_KEY?: string;
}

/** A request whose signature is good. */
export interface Signed {
	method: string;
	path: string;
	id: string;
	time: number;
	nonce: string;
	address: string;
	body: Uint8Array;
}

const DOC = MAX_ENVELOPE + 1024;
const ROOM = "/v1/rooms/[0-9a-f]{64}";
const ROUTES: [method: string, path: RegExp, maxBody: number][] = [
	["POST", /^\/v1\/device$/, 1024],
	["GET", /^\/v1\/registry$/, 0],
	["PUT", /^\/v1\/registry$/, DOC],
	["POST", /^\/v1\/rooms$/, DOC],
	["GET", new RegExp(`^${ROOM}$`), 0],
	["DELETE", new RegExp(`^${ROOM}$`), 0],
	["PUT", new RegExp(`^${ROOM}/(room|rules|members)$`), DOC],
	["POST", new RegExp(`^${ROOM}/invites$`), 4096],
	["DELETE", new RegExp(`^${ROOM}/invites/[0-9a-f]{64}$`), 0],
	["POST", /^\/v1\/join$/, 4096],
	["GET", /^\/v1\/admin\/(rooms|devices)$/, 0],
	["GET", /^\/v1\/live$/, 0],
];

const requests = new Counter(LIMITS.perAddressMinute, 60);

export default {
	async fetch(request, env): Promise<Response> {
		try {
			return await answer(request, env);
		} catch (error) {
			// Anything unexpected, such as a used up daily quota: no detail.
			return toResponse((error instanceof ApiError ? error : new ApiError("limit", { status: 503 })).reply());
		}
	},
} satisfies ExportedHandler<Env>;

async function answer(request: Request, env: Env): Promise<Response> {
	const url = new URL(request.url);
	const { method } = request;
	if (method === "GET" && url.pathname === "/i") return invitePage(request, env.DOWNLOAD_URL);
	if (method === "GET" && url.pathname === "/v1/health") return Response.json({ ok: true });

	const route = ROUTES.find(([m, path]) => m === method && path.test(url.pathname));
	if (!route) throw new ApiError("not_found");
	const now = Math.floor(Date.now() / 1000);
	const address = addressKey(request.headers.get("CF-Connecting-IP"));
	if (!requests.take(address, now)) throw new ApiError("limit");

	const id = request.headers.get("Alan-Id");
	const time = request.headers.get("Alan-Time") ?? "";
	const nonce = request.headers.get("Alan-Nonce");
	const signature = request.headers.get("Alan-Sig");
	if (!isHex(id, 32) || !isHex(nonce, 16) || !isHex(signature, 64) || !/^\d{1,12}$/.test(time)) {
		throw new ApiError("bad_request");
	}
	if (Math.abs(now - Number(time)) > CLOCK) throw new ApiError("clock");

	const body = await readBody(request, route[2]);
	const path = url.pathname + url.search;
	if (!(await verify(id, signature, requestMessage(method, path, time, nonce, await sha256Hex(body))))) {
		throw new ApiError("bad_signature");
	}

	const control = env.CONTROL.get(env.CONTROL.idFromName("control"));
	const signed: Signed = { method, path: url.pathname, id, time: Number(time), nonce, address, body };
	if (url.pathname !== "/v1/live") return toResponse(await control.handle(signed));

	if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") throw new ApiError("bad_request");
	return control.fetch("https://control/live", {
		headers: { Upgrade: "websocket", "X-Id": id, "X-Time": time, "X-Nonce": nonce },
	});
}

async function readBody(request: Request, max: number): Promise<Uint8Array<ArrayBuffer>> {
	const tooLarge = () => new ApiError("limit", { status: 413 });
	if (Number(request.headers.get("Content-Length") ?? 0) > max) throw tooLarge();
	if (!request.body) return new Uint8Array();
	const chunks: Uint8Array[] = [];
	let size = 0;
	for await (const chunk of request.body) {
		size += chunk.length;
		if (size > max) throw tooLarge();
		chunks.push(chunk);
	}
	const out = new Uint8Array(size);
	let at = 0;
	for (const chunk of chunks) {
		out.set(chunk, at);
		at += chunk.length;
	}
	return out;
}
