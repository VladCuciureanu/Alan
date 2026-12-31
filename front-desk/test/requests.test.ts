import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { helloMessage, verify } from "../src/crypto";
import { addressKey, Counter, LIMITS } from "../src/limits";
import { type Answer, control, Device, get, now, open, publishRegistry, registry, sign, TestRoom } from "./helpers";
import { ADMIN, OWNER, SETUP, testKey } from "./keys";

const nonce = () => crypto.randomUUID().replaceAll("-", "");
const attempt = async (headers: Record<string, string>): Promise<Answer> => (await open(headers)).answer;

describe("connecting", () => {
	it("answers health and its key without a signature, and nothing else", async () => {
		expect(await get("/v1/health")).toMatchObject({ status: 200, json: { ok: true } });
		const desk = (await get("/v1/desk")).json;
		expect(desk).toEqual({ format: 3, desk: expect.stringMatching(/^[0-9a-f]{64}$/), owned: false, setup: await SETUP.id() });
		await evictDurableObject(control());
		expect((await get("/v1/desk")).json).toEqual(desk);
		expect(await get("/v1/live")).toMatchObject({ status: 400, json: { error: "bad_request" } });
		for (const path of ["/", "/v1/registry", "/v1/rooms", "/v1/device"]) expect((await get(path)).status).toBe(404);
		expect((await get("/v1/live", {}, "POST")).status).toBe(404);
	});

	it("shows whose key the front desk has, for this device and this request", async () => {
		const device = await Device.create();
		const headers = await device.headers();
		const { hello } = await attempt(headers);
		expect(hello).toMatchObject({ kind: "hello", format: 3, desk: (await get("/v1/desk")).json.desk, relay: "https://relay.example", create: false, owner: false });
		expect(await verify(hello.desk, hello.sig, helloMessage(device.id, headers["Alan-Nonce"]))).toBe(true);
		expect(await verify(hello.desk, hello.sig, helloMessage(device.id, nonce()))).toBe(false);
	});

	it("tells an older and a newer Alan apart", async () => {
		const headers = await (await Device.create()).headers();
		expect(await attempt({ ...headers, "Alan-Format": "2" })).toMatchObject({ status: 426, error: "older_format" });
		expect(await attempt({ ...headers, "Alan-Format": "4" })).toMatchObject({ status: 426, error: "newer_format" });
		expect((await attempt({ ...headers, "Alan-Format": "x" })).error).toBe("bad_request");
		expect((await attempt(headers)).ok).toBe(true);
	});

	it.each(["Alan-Id", "Alan-Time", "Alan-Nonce", "Alan-Sig"])("needs a proper %s", async (name) => {
		const headers = await (await Device.create()).headers();
		expect((await attempt({ ...headers, [name]: "x" })).error).toBe("bad_request");
		const other = await (await Device.create()).headers({ time: now() - 30 });
		expect((await attempt({ ...headers, [name]: other[name] })).error).toBe("bad_signature");
	});

	it("takes no signature that was made for another front desk", async () => {
		const device = await Device.create();
		for (const host of ["other.test", "alan.test:8443", ""]) {
			expect((await attempt(await device.headers({ host }))).error).toBe("bad_signature");
		}
		expect((await attempt(await device.headers())).ok).toBe(true);
	});

	it("binds the signature to the path", async () => {
		const headers = await (await Device.create()).headers({ path: "/v1/live?x=1" });
		expect((await attempt(headers)).error).toBe("bad_signature");
	});

	it("needs a WebSocket", async () => {
		const { Upgrade, ...headers } = await (await Device.create()).headers();
		expect(Upgrade).toBe("websocket");
		expect((await attempt(headers)).error).toBe("bad_request");
	});

	it("refuses a wrong clock", async () => {
		const device = await Device.create();
		for (const off of [-130, 130]) expect((await attempt(await device.headers({ time: now() + off }))).error).toBe("clock");
		expect((await attempt(await device.headers({ time: now() - 110 }))).ok).toBe(true);
	});

	it("accepts a request once, also after the object was asleep", async () => {
		const headers = await (await Device.create()).headers();
		expect((await attempt(headers)).ok).toBe(true);
		expect((await attempt(headers)).error).toBe("replay");
		await evictDurableObject(control());
		expect((await attempt(headers)).error).toBe("replay");
	});

	it("accepts one of many copies sent at once", async () => {
		const headers = await (await Device.create()).headers();
		const answers = await Promise.all(Array.from({ length: 8 }, () => attempt(headers)));
		expect(answers.filter((a) => a.ok)).toHaveLength(1);
	});

	it("remembers nonces only as long as needed, and limits a device", async () => {
		const device = await Device.create();
		const store = (time: number) =>
			runInDurableObject(control(), (_, state) => {
				const all = Array.from({ length: LIMITS.perDevice }, () => [time, nonce()]);
				state.storage.sql.exec("UPDATE devices SET nonces = ? WHERE id = ?", JSON.stringify(all), device.id);
			});
		const stored = () =>
			runInDurableObject(control(), (_, state) =>
				JSON.parse(state.storage.sql.exec("SELECT nonces FROM devices WHERE id = ?", device.id).one().nonces as string),
			);
		await store(now() - 500);
		expect((await device.connect()).ok).toBe(true);
		expect(await stored()).toHaveLength(1);
		await store(now());
		expect(await device.connect()).toMatchObject({ status: 429, error: "limit" });
		expect(await stored()).toHaveLength(LIMITS.perDevice);
	});

	it("refuses devices that it does not know", async () => {
		expect(await (await Device.create(undefined, false)).connect()).toMatchObject({ status: 403, error: "not_allowed" });
	});

	it("limits requests per address, before anything else", async () => {
		const headers = { "CF-Connecting-IP": "203.0.113.7" };
		const many = async () => {
			let last = 0;
			for (let i = 0; i <= LIMITS.perAddressMinute; i++) last = (await get("/v1/live", headers)).status;
			return last;
		};
		// The minute may have changed on the way.
		expect((await many()) === 429 || (await many()) === 429).toBe(true);
	});

	it("keeps no internet address", async () => {
		const device = await Device.create();
		await device.connect();
		const everything = await runInDurableObject(control(), (_, state) =>
			["meta", "devices", "rooms", "access", "invites", "closed", "shares"].map((t) =>
				JSON.stringify(state.storage.sql.exec(`SELECT * FROM ${t}`).toArray()),
			).join(),
		);
		expect(everything).toContain(device.id);
		expect(everything).not.toContain(device.address);
	});
});

describe("limits in memory", () => {
	it("starts again with the next window", () => {
		const counter = new Counter(2, 60);
		expect([counter.take("a", 0), counter.take("a", 1), counter.take("a", 2), counter.take("b", 2)]).toEqual([true, true, false, true]);
		expect(counter.take("a", 60)).toBe(true);
	});

	it("counts an IPv6 network as one address", () => {
		expect(addressKey("2001:db8:1:2:aaaa::1")).toBe(addressKey("2001:db8:1:2::5"));
		expect(addressKey("2001:db8:1:2::5")).not.toBe(addressKey("2001:db8:1:3::5"));
		expect(addressKey("2001:db8::1")).toBe(addressKey("2001:0db8:0:0:1::"));
		expect(addressKey("198.51.100.7")).toBe("198.51.100.7");
	});
});

describe("registry", () => {
	it("takes only newer ones signed by the owner key, from the owner's device", async () => {
		const [creator, owner] = [await Device.create(), await Device.create(ADMIN)];
		expect((await publishRegistry({ creators: [creator.id] })).ok).toBe(true);
		const { doc: stored } = await owner.ask("registry");
		expect(stored).toMatchObject({ type: "registry", by: await OWNER.id() });
		expect((await creator.ask("set_registry", { doc: stored })).error).toBe("not_allowed");

		const set = async (doc: unknown) => owner.ask("set_registry", { doc });
		const body = { ...registry, version: 50 };
		const forged = await sign("registry", body, testKey(5));
		expect((await set(forged)).error).toBe("not_allowed");
		expect((await set({ ...forged, by: await OWNER.id() })).error).toBe("bad_signature");
		expect((await set(stored)).ok).toBe(true);
		expect(await set(await sign("registry", { ...body, version: 1, banned: [creator.id] }, OWNER))).toMatchObject({ error: "conflict", current: stored });
		expect((await set(await sign("registry", { ...body, version: now() + 1000 }, OWNER))).error).toBe("bad_request");
		expect((await publishRegistry({})).ok).toBe(true);
	});

	it("shuts a blocked device out", async () => {
		const [creator, banned] = [await Device.create(), await Device.create()];
		const room = await TestRoom.create(creator, {}, [banned]);
		expect((await room.view(banned)).ok).toBe(true);
		await publishRegistry({ banned: [banned.id] });
		expect((await room.view(banned)).error).toMatch(/not_allowed|closed/);
		expect((await banned.connect()).error).toBe("not_allowed");
		await publishRegistry({ banned: [] });
		expect((await room.view(banned)).ok).toBe(true);
	});
});
