import { exports } from "cloudflare:workers";
import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { addressKey, Counter, LIMITS } from "../src/limits";
import { call, control, Device, now, publishRegistry, registry, sign, TestRoom } from "./helpers";
import { ADMIN, ALAN, testKey } from "./keys";

const nonce = () => crypto.randomUUID().replaceAll("-", "");

describe("signed requests", () => {
	it("answers health without a signature, and nothing else", async () => {
		expect(await call("GET", "/v1/health", {})).toMatchObject({ status: 200, json: { ok: true } });
		expect(await call("GET", "/v1/registry", {})).toMatchObject({ status: 400, json: { error: "bad_request" } });
		expect((await call("GET", "/", {})).status).toBe(404);
		expect((await call("PATCH", "/v1/registry", {})).status).toBe(404);
	});

	it("gives a device the same address every time", async () => {
		const device = await Device.create();
		expect(device.ip).toMatch(/^10\.213\.\d+\.\d+$/);
		expect((await device.send("POST", "/v1/device", { version: "1.2.3" })).json).toEqual({ ip: device.ip, ip_sig: device.ip_sig });
		expect((await device.send("POST", "/v1/device", { other: 1 })).json.error).toBe("bad_request");
		expect((await Device.create()).ip).not.toBe(device.ip);
	});

	it.each(["Alan-Id", "Alan-Time", "Alan-Nonce", "Alan-Sig"])("needs a proper %s", async (name) => {
		const device = await Device.create();
		const headers = await device.headers("GET", "/v1/registry");
		expect((await call("GET", "/v1/registry", { ...headers, [name]: "x" })).json.error).toBe("bad_request");
		const other = await (await Device.create()).headers("GET", "/v1/registry", "", { time: now() - 30 });
		expect((await call("GET", "/v1/registry", { ...headers, [name]: other[name] })).json.error).toBe("bad_signature");
	});

	it("binds the signature to method, path, query and body", async () => {
		const device = await Device.create();
		const headers = await device.headers("POST", "/v1/device", "{}");
		expect((await call("POST", "/v1/device", headers, '{"version":"1"}')).json.error).toBe("bad_signature");
		expect((await call("POST", "/v1/device?x=1", headers, "{}")).json.error).toBe("bad_signature");
		expect((await call("PUT", "/v1/registry", headers, "{}")).json.error).toBe("bad_signature");
		expect((await call("POST", "/v1/device", headers, "{}")).status).toBe(200);
	});

	it("refuses a wrong clock", async () => {
		const device = await Device.create();
		for (const off of [-130, 130]) {
			expect((await device.send("GET", "/v1/registry", undefined, { time: now() + off })).json.error).toBe("clock");
		}
		expect((await device.send("POST", "/v1/device", {}, { time: now() - 110 })).status).toBe(200);
	});

	it("accepts a request once, also after the object was asleep", async () => {
		const device = await Device.create();
		const headers = await device.headers("POST", "/v1/device", "{}");
		expect((await call("POST", "/v1/device", headers, "{}")).status).toBe(200);
		expect((await call("POST", "/v1/device", headers, "{}")).json.error).toBe("replay");
		await evictDurableObject(control());
		expect((await call("POST", "/v1/device", headers, "{}")).json.error).toBe("replay");
	});

	it("accepts one of many copies sent at once", async () => {
		const device = await Device.create();
		const headers = await device.headers("POST", "/v1/device", "{}");
		const answers = await Promise.all(Array.from({ length: 8 }, () => call("POST", "/v1/device", headers, "{}")));
		expect(answers.filter((a) => a.status === 200)).toHaveLength(1);
	});

	it("remembers nonces only as long as needed, and limits a device", async () => {
		const device = await Device.create();
		const stored = () =>
			runInDurableObject(control(), (_, state) =>
				JSON.parse(state.storage.sql.exec("SELECT nonces FROM devices WHERE id = ?", device.id).one().nonces as string),
			);
		await runInDurableObject(control(), (_, state) => {
			const old = Array.from({ length: LIMITS.perDevice }, () => [now() - 500, nonce()]);
			state.storage.sql.exec("UPDATE devices SET nonces = ? WHERE id = ?", JSON.stringify(old), device.id);
		});
		expect((await device.send("POST", "/v1/device", {})).status).toBe(200);
		expect(await stored()).toHaveLength(1);
		await runInDurableObject(control(), (_, state) => {
			const recent = Array.from({ length: LIMITS.perDevice }, () => [now(), nonce()]);
			state.storage.sql.exec("UPDATE devices SET nonces = ? WHERE id = ?", JSON.stringify(recent), device.id);
		});
		expect(await device.send("POST", "/v1/device", {})).toMatchObject({ status: 429, json: { error: "limit" } });
		expect(await stored()).toHaveLength(LIMITS.perDevice);
	});

	it("refuses devices that did not register, whatever they ask", async () => {
		const stranger = await Device.create(undefined, false);
		for (const path of ["/v1/registry", `/v1/rooms/${"ab".repeat(32)}`, "/v1/admin/rooms"]) {
			expect((await stranger.send("GET", path)).json.error).toBe("not_allowed");
		}
	});

	it("limits the size of a body, with and without its length", async () => {
		const device = await Device.create();
		const big = JSON.stringify({ version: "x".repeat(1100) });
		const headers = await device.headers("POST", "/v1/device", big);
		expect((await call("POST", "/v1/device", headers, big)).status).toBe(413);
		const stream = new ReadableStream({
			start(c) {
				c.enqueue(new TextEncoder().encode(big));
				c.close();
			},
		});
		const response = await exports.default.fetch(
			new Request("https://alan.test/v1/device", { method: "POST", headers, body: stream }),
		);
		expect(response.status).toBe(413);
	});

	it("limits requests per address, before anything else", async () => {
		const headers = { "CF-Connecting-IP": "203.0.113.7" };
		let last = 0;
		for (let i = 0; i <= LIMITS.perAddressMinute; i++) last = (await call("GET", "/v1/registry", headers)).status;
		// The minute may have changed on the way.
		if (last !== 429) for (let i = 0; i <= LIMITS.perAddressMinute; i++) last = (await call("GET", "/v1/registry", headers)).status;
		expect(last).toBe(429);
	});

	it("keeps no internet address", async () => {
		const device = await Device.create();
		const everything = await runInDurableObject(control(), (_, state) =>
			["meta", "devices", "rooms", "access", "invites", "closed"].map((t) =>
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
	it("takes only newer ones signed by the Alan key, and shows them only to those who belong", async () => {
		const [creator, stranger] = [await Device.create(), await Device.create()];
		expect((await publishRegistry({ creators: [creator.id] }, stranger)).status).toBe(204);
		const stored = await creator.send("GET", "/v1/registry");
		expect(stored).toMatchObject({ status: 200, json: { type: "registry", by: await ALAN.id() } });
		expect((await stranger.send("GET", "/v1/registry")).json.error).toBe("not_found");

		const body = { version: 50, creators: [stranger.id], banned: [], names: {} };
		const forged = await sign("registry", body, testKey(5));
		expect((await stranger.send("PUT", "/v1/registry", forged)).json.error).toBe("not_allowed");
		expect((await stranger.send("PUT", "/v1/registry", { ...forged, by: await ALAN.id() })).json.error).toBe("bad_signature");

		expect((await creator.send("PUT", "/v1/registry", stored.json)).status).toBe(204);
		const older = await sign("registry", { ...body, version: 1 }, ALAN);
		expect(await creator.send("PUT", "/v1/registry", older)).toMatchObject({
			status: 409,
			json: { error: "conflict", current: stored.json },
		});
	});

	it("refuses versions from the future", async () => {
		const creator = await Device.create();
		const doc = await sign("registry", { ...registry, version: now() + 1000 }, ALAN);
		expect((await creator.send("PUT", "/v1/registry", doc)).json.error).toBe("bad_request");
		expect((await publishRegistry({}, creator)).status).toBe(204);
	});

	it("shuts a banned device out", async () => {
		const [creator, banned] = [await Device.create(), await Device.create()];
		const room = await TestRoom.create(creator, {}, [banned]);
		expect((await room.view(banned)).status).toBe(200);
		await publishRegistry({ banned: [banned.id] }, creator);
		expect((await room.view(banned)).json.error).toBe("not_allowed");
		expect((await banned.send("POST", "/v1/device", {})).json.error).toBe("not_allowed");
		await publishRegistry({ banned: [] }, creator);
		expect((await room.view(banned)).status).toBe(200);
	});
});

describe("admin", () => {
	it("shows the overview to the devices in ADMIN_IDS only", async () => {
		const [admin, creator] = [await Device.create(ADMIN), await Device.create()];
		await creator.send("POST", "/v1/device", { version: "0.3.1" });
		const room = await TestRoom.create(creator);
		for (const path of ["/v1/admin/rooms", "/v1/admin/devices"]) {
			expect((await creator.send("GET", path)).json.error).toBe("not_allowed");
		}
		const rooms = (await admin.send("GET", "/v1/admin/rooms")).json.rooms;
		expect(rooms.find((r: any) => r.id === room.id)).toMatchObject({
			name: "treehouse", created_by: creator.id, members: [{ id: creator.id, name: "creator", ip: creator.ip }], online: [],
		});
		const devices = (await admin.send("GET", "/v1/admin/devices")).json.devices;
		expect(devices.find((d: any) => d.id === creator.id)).toMatchObject({ ip: creator.ip, version: "0.3.1", online: false });
	});

	it("may close any room but not read it", async () => {
		const [admin, creator] = [await Device.create(ADMIN), await Device.create()];
		const room = await TestRoom.create(creator);
		expect((await room.view(admin)).json.error).toBe("not_found");
		expect((await admin.send("DELETE", room.path())).status).toBe(204);
		expect((await room.view()).json.error).toBe("not_found");
	});
});
