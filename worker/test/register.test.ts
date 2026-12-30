import { runInDurableObject } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { LIMITS } from "../src/limits";
import { type Answer, control, Device, introduce, inviteOf, now, open, publishRegistry, sign, TestRoom } from "./helpers";
import { ADMIN, type Key, randomKey } from "./keys";

const newDevice = (key?: Key) => Device.create(key, false);
const register = async (device: Device, room: string, invite: { key: Key; id: string }): Promise<Answer> =>
	device.connect(await introduce(device, room, invite));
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
		expect((await room.join(device, invite)).error).toBe("not_allowed");
		expect((await register(device, room.id, invite)).ok).toBe(true);
		// Known from now on, with or without the invite.
		expect((await device.connect()).ok).toBe(true);
		expect((await register(device, room.id, invite)).ok).toBe(true);
		expect((await room.join(device, invite)).ok).toBe(true);
	});

	it("needs no invite for the owner's device", async () => {
		expect((await (await newDevice(ADMIN)).connect()).hello).toMatchObject({ owner: true });
	});

	it("lets somebody in who has the key of a room", async () => {
		const device = await newDevice();
		const wrong = randomKey();
		expect((await register(device, room.id, { key: wrong, id: room.id })).error).toBe("not_allowed");
		expect((await register(device, await wrong.id(), { key: wrong, id: await wrong.id() })).error).toBe("not_allowed");
		expect((await register(device, room.id, { key: room.key, id: room.id })).ok).toBe(true);
		expect((await room.view(device)).error).toBe("not_found");
	});

	it("gives one answer for every refusal, and writes nothing", async () => {
		const good = await room.invite();
		const [used, closed, deleted, expired] = [await room.invite(), await room.invite(), await room.invite(), await room.invite()];
		const byHost = await room.invite({}, host.key);
		await room.join(await Device.create(), used);
		await room.setMembers({ closed_invites: [closed.id] });
		await creator.ask("uninvite", { room: room.id, invite: deleted.id });
		const old = await sign("invite", inviteOf(room.id, expired.id, { expires: now() - 1 }), room.key);
		await sql("UPDATE invites SET expires = ?, doc = ? WHERE key = ?", now() - 1, JSON.stringify(old), expired.id);
		await room.setMembers(room.without(host));
		const banned = await newDevice();
		await publishRegistry({ banned: [banned.id] });

		const other = await newDevice();
		const unknown = randomKey();
		const small = "01" + "00".repeat(31);
		type Make = (device: Device) => Promise<string> | string;
		const with_ = (invite: { key: Key; id: string }, id = room.id): Make => (d) => introduce(d, id, invite);
		const cases: [string, Make, Device?][] = [
			["no invite", () => ""],
			["used", with_(used)],
			["closed", with_(closed)],
			["deleted", with_(deleted)],
			["expired", with_(expired)],
			["made by somebody who was removed", with_(byHost)],
			["unknown invite", with_({ key: unknown, id: await unknown.id() })],
			["unknown room", with_(good, "ab".repeat(32))],
			["another key's proof", with_({ key: unknown, id: good.id })],
			["proof for another device", () => introduce(other, room.id, good)],
			["key of small order", () => [room.id, small, small + "00".repeat(32)].join(".")],
			["banned device", with_(good), banned],
		];
		const before = await everything();
		const answers = [];
		for (const [name, make, device = await newDevice()] of cases) {
			answers.push([name, await device.connect(await make(device))]);
		}
		const same = { ok: false, status: 403, error: "not_allowed", message: "This device may not do that." };
		expect(answers).toEqual(cases.map(([name]) => [name, same]));
		expect(await everything()).toEqual(before);
		expect((await register(other, room.id, good)).ok).toBe(true);
		await publishRegistry({ banned: [] });
	});

	it("refuses a malformed invite", async () => {
		const device = await newDevice();
		const invite = await introduce(device, room.id, await room.invite());
		for (const bad of ["x", "..", invite.slice(1), `${invite}.${room.id}`, invite.toUpperCase(), `${room.id}.${room.id}`]) {
			expect((await device.connect(bad)).error).toBe("bad_request");
		}
	});

	it("takes three devices per invite, also when many come at once", async () => {
		const invite = await room.invite();
		const devices = await Promise.all(Array.from({ length: 8 }, () => newDevice()));
		const answers = await Promise.all(devices.map((d) => register(d, room.id, invite)));
		expect(answers.filter((a) => a.ok)).toHaveLength(LIMITS.devicesPerInvite);
		expect((await register(await newDevice(), room.id, invite)).error).toBe("not_allowed");
	});

	it("registers one device once when its requests arrive together", async () => {
		const invite = await room.invite();
		const device = await newDevice();
		const answers = await Promise.all(Array.from({ length: 5 }, () => register(device, room.id, invite)));
		expect(answers.map((a) => a.ok)).toEqual(Array(5).fill(true));
		expect(await sql("SELECT devices FROM invites WHERE key = ?", invite.id)).toEqual([{ devices: 1 }]);
	});

	it("accepts the first request of a device once", async () => {
		const device = await newDevice();
		const headers = { ...(await device.headers()), "Alan-Invite": await introduce(device, room.id, await room.invite()) };
		const answers = await Promise.all([1, 2, 3].map(() => open(headers)));
		expect(answers.map(({ answer }) => answer.error ?? "ok").sort()).toEqual(["ok", "replay", "replay"]);
	});
});

describe("strangers without an invite", () => {
	it("cannot keep a friend out, nor fill the storage", async () => {
		const invite = await room.invite();
		const friend = await newDevice();
		const strangers = await Promise.all(Array.from({ length: LIMITS.devicesPerDay + 50 }, () => newDevice()));
		const before = await everything();
		const flood = strangers.map((d, i) => (i % 2 ? register(d, room.id, { key: d.key, id: d.id }) : d.connect()));
		const [mine, ...theirs] = await Promise.all([register(friend, room.id, invite), ...flood]);
		expect(mine.ok).toBe(true);
		expect(new Set(theirs.map((a) => a.error))).toEqual(new Set(["not_allowed"]));
		const after = await everything();
		expect(after[1].length).toBe(before[1].length + 1);
		const count = (rows: any[]) => rows.find((r) => r.key === "devices")?.count ?? 0;
		expect(count(after[6]) - count(before[6])).toBe(1);
	});

	it("are stopped after some attempts from one address; successes do not count", async () => {
		const from = async (address: string, device: Device, invite?: string) => {
			const headers = { ...(await device.headers()), "CF-Connecting-IP": address, ...(invite && { "Alan-Invite": invite }) };
			return (await open(headers)).answer;
		};
		const codes = [];
		for (let i = 0; i <= LIMITS.failedDevicesPerAddressHour; i++) {
			codes.push((await from("203.0.113.8", await newDevice())).error);
		}
		expect(codes.pop()).toBe("limit");
		expect(new Set(codes)).toEqual(new Set(["not_allowed"]));
		expect((await from("203.0.113.8", creator)).ok).toBe(true);

		for (let i = 0; i <= LIMITS.failedDevicesPerAddressHour; i++) {
			const device = await newDevice();
			const invite = await room.invite({}, host.key, i % 2 ? host : creator);
			expect((await from("203.0.113.9", device, await introduce(device, room.id, invite))).ok).toBe(true);
		}
	});
});

describe("daily shares", () => {
	const fill = (key: string, count: number) =>
		sql("INSERT INTO shares VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET count = excluded.count", key, count);
	const next = async (r = room, signer = r.key, by = r.creator) => {
		const answer = await register(await newDevice(), r.id, await r.invite({}, signer, by));
		return answer.error ?? "ok";
	};

	it("keep one inviter from using up everything by posting and deleting invites", async () => {
		const codes = [];
		for (let i = 0; i <= LIMITS.devicesPerInviterDay / LIMITS.devicesPerInvite; i++) {
			const invite = await room.invite({}, host.key, host);
			for (let n = 0; n < LIMITS.devicesPerInvite; n++) codes.push((await register(await newDevice(), room.id, invite)).error);
			expect((await host.ask("uninvite", { room: room.id, invite: invite.id })).ok).toBe(true);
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
		expect((await register(late, room.id, invite)).error).toBe("limit");
		expect(await everything()).toEqual(before);
		expect((await host.connect()).ok).toBe(true);
		await sql("UPDATE meta SET value = '1' WHERE key = 'day'");
		expect((await register(late, room.id, invite)).ok).toBe(true);
		expect(await sql("SELECT count FROM shares WHERE key = 'devices'")).toEqual([{ count: 1 }]);
	});

	it("stop somebody who makes and deletes rooms", async () => {
		await fill(`rooms of ${creator.id}`, LIMITS.roomsPerCreatorDay);
		expect((await (await TestRoom.draft(creator)).post()).error).toBe("limit");
	});
});

it("takes no more devices than it can keep, and forgets none", async () => {
	const device = await newDevice();
	expect((await register(device, room.id, await room.invite())).ok).toBe(true);
	await sql("UPDATE devices SET seen = 5 WHERE id = ?", device.id);
	const before = await sql("SELECT value FROM meta WHERE key = 'devices'");
	await sql("UPDATE meta SET value = ? WHERE key = 'devices'", String(LIMITS.devices));
	expect((await register(await newDevice(), room.id, await room.invite())).error).toBe("limit");
	expect((await device.connect()).ok).toBe(true);
	await sql("UPDATE meta SET value = ? WHERE key = 'devices'", before[0].value);
});
