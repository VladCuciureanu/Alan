import { runInDurableObject } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { LIMITS } from "../src/limits";
import { type Answer, call, control, DAY, Device, introduce, now, publishRegistry, sign, TestRoom } from "./helpers";
import { ADMIN, type Key, randomKey } from "./keys";

const newDevice = (key?: Key) => Device.create(key, false);
const register = async (device: Device, room: string, invite: { key: Key; id: string }): Promise<Answer> =>
	device.send("POST", "/v1/device", await introduce(device, room, invite));
const sql = (query: string, ...values: unknown[]) =>
	runInDurableObject(control(), (_, state) => state.storage.sql.exec(query, ...values).toArray());
const everything = async () =>
	Promise.all(["meta", "devices", "rooms", "access", "invites", "closed"].map((t) => sql(`SELECT * FROM ${t}`)));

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
		device.ip = answer.json.ip;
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
		// Forgetting the devices does not give the places back.
		await sql("DELETE FROM devices WHERE used = 0");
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
		const count = (rows: any[]) => Number((rows.find((r) => r.key === "new_devices")?.value ?? "0:0").split(":")[1]);
		expect(count(after[0]) - count(before[0])).toBe(1);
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
			const invite = await room.invite();
			expect((await from("203.0.113.9", device, await introduce(device, room.id, invite))).status).toBe(200);
		}
	});
});

it("limits new devices per day and forgets idle ones that never were in a room", async () => {
	const invite = await room.invite({ expires: now() + DAY });
	const [idle, next] = [await Device.create(), await newDevice()];
	await register(await newDevice(), room.id, invite);
	await sql("UPDATE meta SET value = ? WHERE key = 'new_devices'", `${Math.floor(now() / DAY)}:${LIMITS.devicesPerDay}`);
	expect((await register(next, room.id, invite)).json.error).toBe("limit");
	expect((await idle.send("POST", "/v1/device", {})).status).toBe(200);
	await sql("UPDATE meta SET value = '1:5' WHERE key = 'new_devices'");
	await sql("UPDATE devices SET seen = 5 WHERE id = ?", idle.id);
	expect((await register(next, room.id, invite)).status).toBe(200);
	expect((await idle.send("GET", "/v1/registry")).json.error).toBe("not_allowed");
});
