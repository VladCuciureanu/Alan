import { runInDurableObject } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { addressMessage, verify } from "../src/crypto";
import { LIMITS } from "../src/limits";
import { type Answer, call, change, control, Device, introduce, now, publishRegistry, sign, TestRoom } from "./helpers";
import { ADDRESS, ADMIN, type Key, randomKey } from "./keys";

const newDevice = (key?: Key) => Device.create(key, false);
const register = async (device: Device, room: string, invite: { key: Key; id: string }): Promise<Answer> =>
	device.send("POST", "/v1/device", await introduce(device, room, invite));
const sql = (query: string, ...values: unknown[]) =>
	runInDurableObject(control(), (_, state) => state.storage.sql.exec(query, ...values).toArray());
const everything = async () =>
	Promise.all(["meta", "devices", "rooms", "access", "invites", "closed", "shares"].map((t) => sql(`SELECT * FROM ${t}`)));

let creator: Device;
let host: Device;
let room: TestRoom;
beforeEach(async () => {
	[creator, host] = [await Device.create(), await Device.create()];
	room = await TestRoom.create(creator, { invite: "members" }, [host]);
});

describe("registering a new device", () => {
	it("works with an invite, which stays open for the join", async () => {
		const invite = await room.invite();
		const device = await newDevice();
		const answer = await register(device, room.id, invite);
		expect(answer).toMatchObject({ status: 200, json: { ip: expect.stringMatching(/^10\.213\.\d+\.\d+$/) } });
		Object.assign(device, answer.json);
		expect(await verify(await ADDRESS.id(), device.ip_sig, addressMessage(device.id, device.ip))).toBe(true);
		// Known from now on, with or without the invite.
		expect((await device.send("POST", "/v1/device", { version: "1.0" })).json).toEqual(answer.json);
		expect((await register(device, room.id, invite)).json).toEqual(answer.json);
		expect((await room.join(device, invite)).status).toBe(200);
	});

	it("needs no invite for a device in ADMIN_IDS", async () => {
		expect((await (await newDevice(ADMIN)).send("POST", "/v1/device", {})).status).toBe(200);
	});

	it("gives one answer for every refusal, and writes nothing", async () => {
		const good = await room.invite();
		const [used, closed, deleted, expired] = [await room.invite(), await room.invite(), await room.invite(), await room.invite()];
		const byHost = await room.invite({}, host.key);
		await room.join(await Device.create(), used);
		await room.setMembers({ closed_invites: [closed.id] });
		await creator.send("DELETE", room.path(`/invites/${deleted.id}`));
		const old = await sign("invite", { room: room.id, invite: expired.id, expires: now() - 1, label: "" }, room.key);
		await sql("UPDATE invites SET expires = ?, doc = ? WHERE key = ?", now() - 1, JSON.stringify(old), expired.id);
		await room.setMembers(room.without(host));
		const banned = await newDevice();
		await publishRegistry({ banned: [banned.id] }, creator);

		const other = await newDevice();
		const unknown = randomKey();
		const small = "01" + "00".repeat(31);
		type Make = (device: Device) => Promise<object> | object;
		const with_ = (invite: { key: Key; id: string }, id = room.id): Make => (d) => introduce(d, id, invite);
		const cases: [string, Make, Device?][] = [
			["no invite", () => ({})],
			["used", with_(used)],
			["closed", with_(closed)],
			["deleted", with_(deleted)],
			["expired", with_(expired)],
			["made by somebody who was removed", with_(byHost)],
			["unknown invite", with_({ key: unknown, id: await unknown.id() })],
			["unknown room", with_(good, "ab".repeat(32))],
			["another key's proof", with_({ key: unknown, id: good.id })],
			["proof for another device", () => introduce(other, room.id, good)],
			["key of small order", () => ({ invite: { room: room.id, invite: small, proof: small + "00".repeat(32) } })],
			["banned device", with_(good), banned],
		];
		const before = await everything();
		const answers = [];
		for (const [name, make, device = await newDevice()] of cases) {
			const { status, json } = await device.send("POST", "/v1/device", await make(device));
			answers.push([name, status, json]);
		}
		const same = { error: "not_allowed", message: "This device may not do that." };
		expect(answers).toEqual(cases.map(([name]) => [name, 403, same]));
		expect(await everything()).toEqual(before);
		expect((await register(other, room.id, good)).status).toBe(200);
		await publishRegistry({ banned: [] }, creator);
	});

	it("refuses a malformed invite", async () => {
		const device = await newDevice();
		const { invite } = await introduce(device, room.id, await room.invite());
		for (const bad of [null, [], "x", {}, { ...invite, extra: 1 }, { ...invite, proof: "00" }, { ...invite, room: 1 }]) {
			expect((await device.send("POST", "/v1/device", { invite: bad })).json.error).toBe("bad_request");
		}
	});

	it("takes three devices per invite, also when many come at once", async () => {
		const invite = await room.invite();
		const devices = await Promise.all(Array.from({ length: 8 }, () => newDevice()));
		const answers = await Promise.all(devices.map((d) => register(d, room.id, invite)));
		expect(answers.filter((a) => a.status === 200)).toHaveLength(LIMITS.devicesPerInvite);
		expect((await register(await newDevice(), room.id, invite)).json.error).toBe("not_allowed");
	});

	it("registers one device once when its requests arrive together", async () => {
		const invite = await room.invite();
		const device = await newDevice();
		const answers = await Promise.all(Array.from({ length: 5 }, () => register(device, room.id, invite)));
		expect(new Set(answers.map((a) => a.json.ip)).size).toBe(1);
		expect(await sql("SELECT devices FROM invites WHERE key = ?", invite.id)).toEqual([{ devices: 1 }]);
	});

	it("accepts the first request of a device once", async () => {
		const device = await newDevice();
		const body = JSON.stringify(await introduce(device, room.id, await room.invite()));
		const headers = await device.headers("POST", "/v1/device", body);
		const answers = await Promise.all([1, 2, 3].map(() => call("POST", "/v1/device", headers, body)));
		expect(answers.map((a) => a.json.error ?? "ok").sort()).toEqual(["ok", "replay", "replay"]);
	});
});

describe("strangers without an invite", () => {
	it("cannot keep a friend out, nor fill the storage", async () => {
		const invite = await room.invite();
		const friend = await newDevice();
		const strangers = await Promise.all(Array.from({ length: LIMITS.devicesPerDay + 50 }, () => newDevice()));
		const before = await everything();
		const flood = strangers.map((d, i) => (i % 2 ? register(d, room.id, { key: d.key, id: d.id }) : d.send("POST", "/v1/device", {})));
		const [mine, ...theirs] = await Promise.all([register(friend, room.id, invite), ...flood]);
		expect(mine.status).toBe(200);
		expect(new Set(theirs.map((a) => a.json.error))).toEqual(new Set(["not_allowed"]));
		const after = await everything();
		expect(after[1].length).toBe(before[1].length + 1);
		const count = (rows: any[]) => rows.find((r) => r.key === "devices")?.count ?? 0;
		expect(count(after[6]) - count(before[6])).toBe(1);
	});

	it("are stopped after some attempts from one address; successes do not count", async () => {
		const from = async (address: string, device: Device, body: object) => {
			const text = JSON.stringify(body);
			return call("POST", "/v1/device", { ...(await device.headers("POST", "/v1/device", text)), "CF-Connecting-IP": address }, text);
		};
		const codes = [];
		for (let i = 0; i <= LIMITS.failedDevicesPerAddressHour; i++) {
			codes.push((await from("203.0.113.8", await newDevice(), {})).json.error);
		}
		expect(codes.pop()).toBe("limit");
		expect(new Set(codes)).toEqual(new Set(["not_allowed"]));
		expect((await from("203.0.113.8", creator, {})).status).toBe(200);

		for (let i = 0; i <= LIMITS.failedDevicesPerAddressHour; i++) {
			const device = await newDevice();
			const invite = await room.invite({}, host.key, i % 2 ? host : creator);
			expect((await from("203.0.113.9", device, await introduce(device, room.id, invite))).status).toBe(200);
		}
	});
});

describe("daily shares", () => {
	const fill = (key: string, count: number) =>
		sql("INSERT INTO shares VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET count = excluded.count", key, count);
	const next = async (r = room, signer = r.key, by = r.creator) => {
		const answer = await register(await newDevice(), r.id, await r.invite({}, signer, by));
		return answer.json.error ?? "ok";
	};

	it("keep one inviter from using up everything by posting and deleting invites", async () => {
		const codes = [];
		for (let i = 0; i <= LIMITS.devicesPerInviterDay / LIMITS.devicesPerInvite; i++) {
			const invite = await room.invite({}, host.key, host);
			for (let n = 0; n < LIMITS.devicesPerInvite; n++) codes.push((await register(await newDevice(), room.id, invite)).json.error);
			expect((await host.send("DELETE", room.path(`/invites/${invite.id}`))).status).toBe(204);
		}
		expect(codes.filter((c) => !c)).toHaveLength(LIMITS.devicesPerInviterDay);
		expect(codes.at(-1)).toBe("limit");
		// Others in the room and elsewhere are not affected.
		expect(await next()).toBe("ok");
		const other = await Device.create();
		expect(await next(await TestRoom.create(other))).toBe("ok");
	});

	it("count for the signer and for the device that posts, so that neither can be swapped", async () => {
		await fill(`by ${host.id}`, LIMITS.devicesPerInviterDay);
		expect(await next(room, host.key, creator)).toBe("limit");
		expect(await next(room, room.key, host)).toBe("limit");
		expect(await next(room, room.key, creator)).toBe("ok");
	});

	it("limit a room, and all rooms that one device has made", async () => {
		await fill(`into ${room.id}`, LIMITS.devicesPerRoomDay);
		expect(await next()).toBe("limit");
		const second = await TestRoom.create(creator, { invite: "members" }, [host]);
		expect(await next(second, host.key, host)).toBe("ok");
		await fill(`made by ${creator.id}`, LIMITS.devicesPerCreatorDay);
		expect(await next(second, host.key, host)).toBe("limit");
	});

	it("write nothing when refused, and start again the next day", async () => {
		await next();
		await fill("devices", LIMITS.devicesPerDay);
		const invite = await room.invite();
		const before = await everything();
		const late = await newDevice();
		expect((await register(late, room.id, invite)).json.error).toBe("limit");
		expect(await everything()).toEqual(before);
		expect((await host.send("POST", "/v1/device", {})).status).toBe(200);
		await sql("UPDATE meta SET value = '1' WHERE key = 'day'");
		expect((await register(late, room.id, invite)).status).toBe(200);
		expect(await sql("SELECT count FROM shares WHERE key = 'devices'")).toEqual([{ count: 1 }]);
	});

	it("stop somebody who makes and deletes rooms", async () => {
		await fill(`rooms of ${creator.id}`, LIMITS.roomsPerCreatorDay);
		expect((await (await TestRoom.draft(creator)).post()).json.error).toBe("limit");
	});
});

it("never gives an address to a second device, whose signature would still count", async () => {
	const invite = await room.invite();
	const device = await newDevice();
	const { ip } = (await register(device, room.id, invite)).json;
	await sql("UPDATE devices SET seen = 5 WHERE id = ?", device.id);
	await sql("UPDATE meta SET value = '1' WHERE key = 'day'");
	await register(await newDevice(), room.id, invite);
	expect((await device.send("POST", "/v1/device", {})).json.ip).toBe(ip);
	await sql("UPDATE meta SET value = ? WHERE key = 'devices'", String(LIMITS.devices));
	expect((await register(await newDevice(), room.id, invite)).json.error).toBe("limit");
	await sql("UPDATE meta SET value = '100' WHERE key = 'devices'");
});

it.each([undefined, "", "abc", "Z".repeat(64)])("refuses to work unsigned with the address key %s", async (value) => {
	const invite = await room.invite();
	const guest = await Device.create();
	const set = (seed: string | undefined) =>
		change((object) => {
			object.env = { ...object.env, ADDRESS_KEY: seed };
			object.signer = undefined;
		});
	await set(value);
	try {
		const before = await everything();
		const newcomer = await newDevice();
		for (const answer of [
			await register(newcomer, room.id, invite),
			await register(guest, room.id, invite),
			await room.join(guest, invite),
		]) {
			expect(answer).toMatchObject({ status: 503, json: { error: "limit" } });
			expect(answer.json.ip).toBeUndefined();
		}
		expect((await everything())[4]).toEqual(before[4]);
		expect(await sql("SELECT * FROM devices WHERE id = ?", newcomer.id)).toEqual([]);
	} finally {
		await set(ADDRESS.seed);
	}
	expect((await register(guest, room.id, invite)).status).toBe(200);
});
