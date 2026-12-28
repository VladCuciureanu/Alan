import { env } from "cloudflare:workers";
import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import type { Members, Rules } from "../src/docs";
import { LIMITS } from "../src/limits";
import { checkMembers } from "../src/rooms";
import { addressMessage, joiningMessage } from "../src/crypto";
import { change, DAY, Device, now, publishRegistry, registry, sign, TestRoom } from "./helpers";
import { randomKey } from "./keys";

const control = () => env.CONTROL.get(env.CONTROL.idFromName("control"));
const sql = (query: string, ...values: unknown[]) =>
	runInDurableObject(control(), (_, state) => state.storage.sql.exec(query, ...values).toArray());

let creator: Device;
let admin: Device;
let member: Device;
beforeEach(async () => {
	[creator, admin, member] = [await Device.create(), await Device.create(), await Device.create()];
});
const newRoom = (rules = {}) => TestRoom.create(creator, { admins: [admin.id], ...rules }, [admin, member]);

describe("creating a room", () => {
	it("needs a creator from the registry", async () => {
		const stranger = await Device.create();
		const room = await TestRoom.draft(stranger);
		expect((await room.post()).json.error).toBe("not_allowed");
		await publishRegistry({ creators: [...registry.creators, stranger.id] }, stranger);
		expect(await room.post()).toMatchObject({ status: 201, json: await room.envelopes() });
		expect((await room.post()).json.error).toBe("conflict");
	});

	it("needs documents that fit together", async () => {
		await newRoom();
		const room = await TestRoom.draft(creator, {}, [member]);
		const good = await room.envelopes();
		const other = await (await TestRoom.draft(creator)).envelopes();
		const post = async (change: object) => (await creator.send("POST", "/v1/rooms", { ...good, ...change })).json.error;
		expect(await post({ rules: other.rules })).toBe("bad_request");
		expect(await post({ members: other.members })).toBe("bad_request");
		expect(await post({ extra: 1 })).toBe("bad_request");
		expect(await post({ room: (await room.envelopes(member.id)).room })).toBe("not_allowed");
		expect(await post({ members: await sign("members", room.members, member.key) })).toBe("not_allowed");
		const list = (change: Partial<Members>) => sign("members", { ...room.members, ...change }, room.key);
		expect(await post({ members: await list({ members: [member.member()] }) })).toBe("bad_request");
		expect(await post({ members: await list({ expires: now() + 32 * DAY }) })).toBe("bad_request");
		expect(await post({ members: await list({ version: now() + 1000 }) })).toBe("bad_request");
		expect(await post({})).toBeUndefined();
	});

	it("refuses an address that is not the device's own", async () => {
		await newRoom();
		const room = await TestRoom.draft(creator);
		room.members.members.push({ ...member.member(), ip: admin.ip });
		expect((await room.post()).json.error).toBe("bad_request");
		const unknown = await Device.create(undefined, false);
		room.members.members = [creator.member(), { ...member.member(), id: unknown.id, ip: "10.213.9.9" }];
		expect((await room.post()).json.error).toBe("bad_request");
	});

	it("needs addresses that the address key signed", async () => {
		await newRoom();
		const room = await TestRoom.draft(creator, {}, [admin]);
		const stolen = await member.key.sign(addressMessage(member.id, member.ip));
		room.members.members.push({ ...member.member(), ip_sig: stolen });
		expect(await room.post()).toMatchObject({ status: 400, json: { error: "bad_request", ids: [member.id] } });
		room.members.members[2].ip_sig = admin.ip_sig;
		expect((await room.post()).json.ids).toEqual([member.id]);
		room.members.members[2] = member.member();
		expect((await room.post()).status).toBe(201);
	});

	it("limits rooms per creator", async () => {
		const many = await Device.create();
		const room = await TestRoom.create(many);
		for (let i = 1; i < LIMITS.roomsPerCreator; i++) {
			await sql("INSERT INTO rooms SELECT ?, made_by, created_by, room, rules, members FROM rooms WHERE id = ?", `x${i}`, room.id);
		}
		expect((await (await TestRoom.draft(many)).post()).json.error).toBe("limit");
		await sql("DELETE FROM rooms WHERE id LIKE 'x%'");
	});
});

describe("who sees a room", () => {
	it("looks the same to outsiders as one that does not exist", async () => {
		const room = await newRoom();
		const stranger = await Device.create();
		const ghost = "ab".repeat(32);
		const invite = await sign("invite", { room: room.id, invite: ghost, expires: now() + DAY, label: "" }, stranger.key);
		const calls: [string, string, unknown?][] = [
			["GET", ""],
			["DELETE", ""],
			["PUT", "/room", (await room.envelopes()).room],
			["PUT", "/rules", (await room.envelopes()).rules],
			["PUT", "/members", (await room.envelopes()).members],
			["POST", "/invites", invite],
			["DELETE", `/invites/${ghost}`],
		];
		for (const [method, rest, body] of calls) {
			const real = await stranger.send(method, room.path(rest), body);
			const none = await stranger.send(method, `/v1/rooms/${ghost}${rest}`, body);
			expect([real.status, real.json]).toEqual([404, none.json]);
			expect(none.status).toBe(404);
		}
	});

	it("gives members everything", async () => {
		const room = await newRoom();
		const { doc } = await room.invite();
		expect((await room.view(member)).json).toEqual({ ...(await room.envelopes()), invites: [doc], joins: [] });
	});
});

describe("changing a room", () => {
	it("takes exactly the next version, and the same one again", async () => {
		const room = await newRoom();
		const first = room.members;
		expect((await room.setMembers({}, admin.key, member)).status).toBe(204);
		const { json } = await room.view();
		expect(await room.setMembers({ version: 4 }, admin.key)).toMatchObject({ status: 409, json: { error: "conflict", current: json.members } });
		expect((await room.setMembers({ version: 1 })).status).toBe(409);
		expect((await room.setMembers({ version: 2, expires: first.expires - 5 })).status).toBe(409);
		expect((await creator.send("PUT", room.path("/members"), json.members)).status).toBe(204);
		expect((await room.setRules({ version: 1, name: "cabin" })).json.current).toEqual(json.rules);
		expect((await room.setRules({ name: "cabin" })).status).toBe(204);
	});

	it("lets the room key skip versions, but not beyond the time", async () => {
		const room = await newRoom();
		expect((await room.setMembers({ version: 9 }, admin.key)).json.error).toBe("conflict");
		expect((await room.setMembers({ version: 9 })).status).toBe(204);
		expect((await room.setMembers({ version: 5 })).json.error).toBe("conflict");
		expect((await room.setMembers({}, admin.key)).status).toBe(204);
		expect((await room.setRules({ version: 7 })).status).toBe(204);
		expect((await room.setRules({ version: 6 })).json.error).toBe("conflict");
		expect((await room.setRules({ version: now() + 500 })).json.error).toBe("bad_request");
		expect((await room.setMembers({ version: now() + 500 })).json.error).toBe("bad_request");
		const doc = await sign("room", { room: room.id, version: 5, created_by: creator.id }, room.key);
		expect((await creator.send("PUT", room.path("/room"), doc)).status).toBe(204);
	});

	it("ties a list to the rules it was made under", async () => {
		const room = await newRoom();
		const { json } = await room.view();
		// The rules have to come first.
		expect(await room.setMembers({ rules: 2 })).toMatchObject({ status: 409, json: { current: json.rules } });
		await room.setRules({ name: "cabin" });
		expect((await room.setMembers({ rules: 1 })).status).toBe(204);
		expect((await room.setMembers({ rules: 2 }, admin.key)).status).toBe(204);
		const { members } = (await room.view()).json;
		for (const signer of [admin.key, room.key]) {
			expect(await room.setMembers({ rules: 1 }, signer)).toMatchObject({ status: 409, json: { current: members } });
		}
		const draft = await TestRoom.draft(creator);
		draft.members.rules = 2;
		expect((await draft.post()).json.error).toBe("conflict");
	});

	it("lets one of two admins win who write at once", async () => {
		const room = await newRoom();
		const [a, b] = await Promise.all([
			creator.send("PUT", room.path("/members"), await sign("members", { ...room.members, version: 2, expires: now() + DAY }, room.key)),
			admin.send("PUT", room.path("/members"), await sign("members", { ...room.members, version: 2, expires: now() + 2 * DAY }, admin.key)),
		]);
		expect([a.status, b.status].sort()).toEqual([204, 409]);
		const loser = a.status === 409 ? a : b;
		const stored = (await room.view()).json.members;
		expect(loser.json.current).toEqual(stored);
		expect(stored.by).toBe(a.status === 204 ? room.id : admin.id);
	});

	it("lets only one of twenty win", async () => {
		const room = await newRoom();
		const docs = await Promise.all(
			Array.from({ length: 20 }, (_, i) => sign("members", { ...room.members, version: 2, expires: now() + DAY + i }, room.key)),
		);
		const answers = await Promise.all(docs.map((doc) => creator.send("PUT", room.path("/members"), doc)));
		expect(answers.filter((a) => a.status === 204)).toHaveLength(1);
		expect(answers.filter((a) => a.status === 409)).toHaveLength(19);
	});

	it("takes documents only from those who may sign", async () => {
		const room = await newRoom();
		const other = await newRoom();
		expect((await room.setMembers({}, member.key)).json.error).toBe("not_allowed");
		expect((await room.setRules({}, admin.key)).json.error).toBe("not_allowed");
		expect((await room.setMembers({}, other.key)).json.error).toBe("not_allowed");
		const foreign = await sign("members", { ...other.members, version: 2 }, other.key);
		expect((await creator.send("PUT", room.path("/members"), foreign)).json.error).toBe("bad_request");
		const rules = await sign("rules", { ...room.rules, version: 2 }, room.key);
		expect((await creator.send("PUT", room.path("/members"), rules)).json.error).toBe("bad_request");
		expect((await creator.send("PUT", room.path("/members"), { ...rules, sig: "0".repeat(128) })).json.error).toBe("bad_request");
	});

	it("refuses new lists of an admin whom the rules no longer name, but keeps the old one", async () => {
		const room = await newRoom();
		expect((await room.setMembers({}, admin.key)).status).toBe(204);
		expect((await room.setRules({ admins: [] })).status).toBe(204);
		expect((await room.view()).json.members.by).toBe(admin.id);
		expect((await room.setMembers({}, admin.key)).json.error).toBe("not_allowed");
	});

	it("moves the creator's place to another device with the room key only", async () => {
		const room = await newRoom();
		const doc = (key: typeof room.key) => sign("room", { room: room.id, version: 2, created_by: member.id }, key);
		await publishRegistry({ creators: [...registry.creators, member.id] }, creator);
		expect((await admin.send("PUT", room.path("/room"), await doc(admin.key))).json.error).toBe("not_allowed");
		expect((await creator.send("PUT", room.path("/room"), await doc(room.key))).status).toBe(204);
		expect((await creator.send("DELETE", room.path())).json.error).toBe("not_allowed");
		expect((await member.send("DELETE", room.path())).status).toBe(204);
	});

	it("lets nobody pass the limit of rooms by naming another creator", async () => {
		const [maker, other] = [await Device.create(), await Device.create()];
		await publishRegistry({ creators: [...registry.creators, maker.id, other.id] }, maker);
		const first = await TestRoom.create(maker, {}, [other, member]);
		const hand = async (room: TestRoom, version: number, to: Device) =>
			maker.send("PUT", room.path("/room"), await sign("room", { room: room.id, version, created_by: to.id }, room.key));
		// Somebody who could not have made the room, or is not in it.
		expect((await hand(first, 2, member)).json.error).toBe("not_allowed");
		expect((await hand(first, 2, creator)).json.error).toBe("not_allowed");
		expect((await hand(first, 2, other)).status).toBe(204);
		for (let i = 1; i < LIMITS.roomsPerCreator; i++) {
			await sql("INSERT INTO rooms SELECT ?, made_by, created_by, room, rules, members FROM rooms WHERE id = ?", `x${i}`, first.id);
		}
		// All of them count for their maker, and none stops the one who was named.
		expect((await (await TestRoom.draft(maker)).post()).json.error).toBe("limit");
		const own = await TestRoom.create(other, {}, [maker]);
		const back = await sign("room", { room: own.id, version: 2, created_by: maker.id }, own.key);
		expect((await other.send("PUT", own.path("/room"), back)).json.error).toBe("limit");
		await sql("DELETE FROM rooms WHERE id LIKE 'x%'");
	});

	it("deletes for the creator only, and never lets the room come back", async () => {
		const room = await newRoom();
		expect((await admin.send("DELETE", room.path())).json.error).toBe("not_allowed");
		expect((await creator.send("DELETE", room.path())).status).toBe(204);
		expect((await room.view()).json.error).toBe("not_found");
		expect((await room.post()).json.error).toBe("conflict");
		expect(await sql("SELECT * FROM access WHERE room = ?", room.id)).toEqual([]);
	});

	it("still serves a room whose list has expired, so that it can be renewed", async () => {
		const room = await newRoom();
		const old = await sign("members", { ...room.members, expires: now() - 5 }, room.key);
		await sql("UPDATE rooms SET members = ? WHERE id = ?", JSON.stringify(old), room.id);
		const invite = await room.invite();
		const newcomer = await Device.create();
		expect((await room.join(newcomer, invite)).json.error).toBe("expired");
		expect((await room.setMembers({}, admin.key, admin)).status).toBe(204);
		expect((await room.join(newcomer, invite)).status).toBe(200);
	});
});

describe("a list that is refused because of its entries", () => {
	it("names them, so that an admin's app can go on without them", async () => {
		const room = await newRoom();
		const ghost = await Device.create(undefined, false);
		const guest = await Device.create();
		const unknown = { ...guest.member(), id: ghost.id, ip: "10.213.9.9" };
		const forged = { ...guest.member(), ip_sig: await ghost.key.sign(addressMessage(guest.id, guest.ip)) };
		const add = (...more: object[]) => ({ members: [...room.members.members, ...(more as Members["members"])] });
		expect(await room.setMembers(add(unknown), admin.key)).toMatchObject({ status: 400, json: { error: "bad_request", ids: [ghost.id] } });
		expect((await room.setMembers(add({ ...guest.member(), ip: "10.213.9.8" }), room.key)).json.ids).toEqual([guest.id]);
		expect((await room.setMembers(add(forged), admin.key)).json.ids).toEqual([guest.id]);
		expect((await room.setMembers(add(guest.member()), admin.key)).status).toBe(204);
		// Also when only the signature of an old entry is exchanged.
		const members = room.members.members.map((m) => (m.id === guest.id ? forged : m));
		expect((await room.setMembers({ members }, room.key)).json.ids).toEqual([guest.id]);
	});

	it("does not name anybody to those who may not sign", async () => {
		const room = await newRoom();
		const members = [...room.members.members, { ...member.member(), id: "ab".repeat(32), ip: "10.213.9.9" }];
		expect((await room.setMembers({ members }, member.key)).json).toEqual({ error: "not_allowed", message: expect.any(String) });
	});
});

describe("what outsiders can make the storage read", () => {
	it("is a few rows, however large the room is", async () => {
		const room = await newRoom({ invite: "members" });
		const { doc } = await room.invite();
		for (let i = 0; i < 180; i++) {
			await sql("INSERT INTO invites (room, key, expires, doc, posted_by) VALUES (?, ?, ?, ?, ?)", room.id, `x${i}`, now() + DAY, JSON.stringify(doc), creator.id);
		}
		const stranger = await Device.create();
		const reads = async (act: () => Promise<unknown>) => {
			const start = await change((object) => {
				const sql = (object.realSql ??= object.sql);
				const cursors: any[] = [];
				object.sql = { exec: (...a: [string]) => (cursors.push(sql.exec(...a)), cursors.at(-1)) };
				return cursors;
			});
			await act();
			await change((object) => {
				object.sql = object.realSql;
			});
			return start.reduce((sum, c) => sum + c.rowsRead, 0);
		};
		const fake = { key: randomKey(), id: "" };
		fake.id = await fake.key.id();
		expect(await reads(() => room.view())).toBeGreaterThan(180);
		for (const act of [
			() => room.view(stranger),
			() => stranger.send("DELETE", room.path()),
			() => room.setMembers({}, room.key, stranger),
			() => room.invite({}, room.key, stranger),
			() => room.join(stranger, fake),
		]) {
			expect(await reads(act)).toBeLessThan(10);
		}
		await publishRegistry({ creators: [...registry.creators, stranger.id] }, creator);
		const live = await stranger.live();
		const many = await reads(async () => {
			live.watch(room.id);
			await live.next((m) => m.kind === "closed");
		});
		expect(many).toBeLessThan(10);
	});
});

describe("what an admin's list may change", () => {
	const ids = { room: "00".repeat(32), creator: "01".repeat(32), a: "0a".repeat(32), b: "0b".repeat(32), m: "0c".repeat(32), n: "0d".repeat(32) };
	const who = (id: string, n: number) => ({ id, name: `m${n}`, ip: `10.213.7.${n}`, ip_sig: "00".repeat(64) });
	const old: Members = {
		room: ids.room, version: 1, rules: 1, expires: now() + DAY,
		members: [who(ids.creator, 1), who(ids.a, 2), who(ids.b, 3), who(ids.m, 4)],
		removed: ["ee".repeat(32)], closed_invites: [], names: { game: { id: ids.b }, disk: { id: ids.m } },
	};
	const check = (change: Partial<Members>, by = ids.a, rules = {}) => {
		const body = { ...old, version: 2, ...change };
		const all = { room: ids.room, version: 1, name: "x", admins: [ids.a, ids.b], invite: "admins", remove: "admins", names_by: "admins", relays: [], ...rules } as Rules;
		try {
			checkMembers({ by, body, envelope: null! }, old, { room: ids.room, version: 1, created_by: ids.creator }, all, null, now());
			return "ok";
		} catch (error) {
			return (error as { reason: string }).reason;
		}
	};
	const edit = (id: string, change: object) => old.members.map((m) => (m.id === id ? { ...m, ...change } : m));
	const drop = (...gone: string[]) => old.members.filter((m) => !gone.includes(m.id));

	it.each<[string, Partial<Members>, object, string]>([
		["renew", { expires: now() + 5 * DAY }, {}, "ok"],
		["add somebody", { members: [...old.members, who(ids.n, 9)] }, {}, "ok"],
		["remove a member", { members: drop(ids.m), removed: [...old.removed, ids.m], names: { game: { id: ids.b } } }, {}, "ok"],
		["remove a member if only the owner may", { members: drop(ids.m), names: { game: { id: ids.b } } }, { remove: "owner" }, "not_allowed"],
		["block somebody if only the owner may", { removed: [...old.removed, ids.n] }, { remove: "owner" }, "not_allowed"],
		["readmit", { removed: [] }, {}, "ok"],
		["readmit if only the owner may", { removed: [] }, { remove: "owner" }, "not_allowed"],
		["remove the creator", { members: drop(ids.creator) }, {}, "protected"],
		["remove another admin", { members: drop(ids.b), names: { disk: { id: ids.m } } }, {}, "protected"],
		["mark another admin as removed", { members: drop(ids.b), removed: [...old.removed, ids.b], names: {} }, {}, "protected"],
		["leave out itself", { members: drop(ids.a) }, {}, "not_allowed"],
		["rename a member", { members: edit(ids.m, { name: "other" }) }, {}, "not_allowed"],
		["rename itself", { members: edit(ids.a, { name: "other" }) }, {}, "ok"],
		["change an address", { members: edit(ids.m, { ip: "10.213.7.99" }) }, {}, "not_allowed"],
		["isolate a member", { members: edit(ids.m, { only: [ids.a] }) }, {}, "ok"],
		["isolate a member if only the owner may remove", { members: edit(ids.m, { only: [ids.a] }) }, { remove: "owner" }, "not_allowed"],
		["isolate the creator", { members: edit(ids.creator, { only: [ids.a] }) }, {}, "not_allowed"],
		["change names", { names: {} }, {}, "ok"],
		["change names if only the owner may", { names: {} }, { names_by: "owner" }, "not_allowed"],
	])("%s", (_, change, rules, expected) => {
		expect(check(change, ids.a, rules)).toBe(expected);
		if (expected !== "ok") expect(check(change, ids.room, rules)).toBe("ok");
	});

	it("nothing by a member or by an admin who was removed", () => {
		expect(check({}, ids.m)).toBe("not_allowed");
		expect(check({ removed: [] }, "ee".repeat(32), { admins: ["ee".repeat(32)] })).toBe("not_allowed");
	});
});

describe("invites", () => {
	it("may be made by whom the rules name", async () => {
		const make = async (room: TestRoom, signer: { key: typeof room.key }) =>
			(await room.invite({}, signer.key, member)).answer.json?.error ?? "ok";
		const owner = await newRoom({ invite: "owner" });
		expect([await make(owner, owner), await make(owner, admin), await make(owner, member)]).toEqual(["ok", "not_allowed", "not_allowed"]);
		const admins = await newRoom({ invite: "admins" });
		expect([await make(admins, admins), await make(admins, admin), await make(admins, member)]).toEqual(["ok", "ok", "not_allowed"]);
		const all = await newRoom({ invite: "members" });
		const stranger = await Device.create();
		expect([await make(all, all), await make(all, member), await make(all, stranger)]).toEqual(["ok", "ok", "not_allowed"]);
	});

	it("must be valid now, but not for longer than a list", async () => {
		const room = await newRoom();
		expect((await room.invite({ expires: now() - 1 })).answer.json.error).toBe("expired");
		expect((await room.invite({ expires: now() + 32 * DAY })).answer.json.error).toBe("bad_request");
		expect((await room.invite({ room: "ab".repeat(32) })).answer.json.error).toBe("bad_request");
	});

	it("last 72 hours at most if a plain member made them", async () => {
		const room = await newRoom({ invite: "members" });
		const long = { expires: now() + 4 * DAY };
		expect((await room.invite(long, member.key)).answer.json.error).toBe("bad_request");
		expect((await room.invite({ expires: now() + 3 * DAY - 5 }, member.key)).answer.status).toBe(201);
		expect((await room.invite(long, admin.key)).answer.status).toBe(201);
		expect((await room.invite(long)).answer.status).toBe(201);
	});

	it("can be sent twice, but not with another content", async () => {
		const room = await newRoom();
		const { id, doc } = await room.invite();
		expect((await creator.send("POST", room.path("/invites"), doc)).status).toBe(201);
		const changed = await sign("invite", { room: room.id, invite: id, expires: now() + 60, label: "other" }, room.key);
		expect((await creator.send("POST", room.path("/invites"), changed)).json.error).toBe("conflict");
		expect((await room.view()).json.invites).toEqual([doc]);
	});

	it("are limited for a member who is no admin", async () => {
		const room = await newRoom({ invite: "members" });
		for (let i = 0; i < LIMITS.invitesOfMember; i++) expect((await room.invite({}, member.key)).answer.status).toBe(201);
		expect((await room.invite({}, member.key)).answer.json.error).toBe("limit");
		expect((await room.invite({}, admin.key)).answer.status).toBe(201);
	});

	it("can be taken back", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const path = room.path(`/invites/${invite.id}`);
		expect((await member.send("DELETE", path)).json.error).toBe("not_allowed");
		expect((await admin.send("DELETE", path)).status).toBe(204);
		expect((await admin.send("DELETE", path)).json.error).toBe("not_found");
		expect((await room.join(await Device.create(), invite)).json.error).toBe("not_found");
	});

	it("end when their signer may no longer invite, and do not come back", async () => {
		const room = await newRoom();
		const invite = await room.invite({}, admin.key);
		await room.setRules({ invite: "owner" });
		await room.setRules({ invite: "admins" });
		expect((await room.join(await Device.create(), invite)).json.error).toBe("not_found");
	});
});

describe("joining", () => {
	it("works with the owner offline, once per invite", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const [first, second] = [await Device.create(), await Device.create()];
		const answer = await room.join(first, invite);
		expect(answer).toMatchObject({ status: 200, json: { invites: [invite.doc], joins: [{ type: "join", by: invite.id }] } });
		expect((await room.view(first)).json).toEqual(answer.json);
		expect((await room.join(second, invite)).json.error).toBe("used");
		expect((await room.join(first, invite)).json).toEqual(answer.json);
		expect((await room.view(second)).status).toBe(404);
	});

	it("lets one of many win who use an invite at once", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const devices = await Promise.all(Array.from({ length: 10 }, () => Device.create()));
		const answers = await Promise.all(devices.map((d) => room.join(d, invite)));
		expect(answers.filter((a) => a.status === 200)).toHaveLength(1);
		expect(answers.filter((a) => a.json.error === "used")).toHaveLength(9);
		const views = await Promise.all(devices.map((d) => room.view(d)));
		expect(views.map((v) => v.status === 200)).toEqual(answers.map((a) => a.status === 200));
		expect((await room.view()).json.joins).toHaveLength(1);
	});

	it("needs the invite's key, the caller's own id and its own address", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const [device, other] = [await Device.create(), await Device.create()];
		expect((await room.join(device, { id: invite.id, key: randomKey() })).json.error).toBe("not_allowed");
		expect((await room.join(device, invite, { id: other.id })).json.error).toBe("bad_signature");
		const theirs = await other.key.sign(joiningMessage(room.id, invite.id, other.id, other.ip));
		const asOther = { id: other.id, ip: other.ip, device_sig: theirs };
		expect((await room.join(device, invite, asOther)).json.error).toBe("not_allowed");
		expect((await room.join(device, invite, { device_sig: "0".repeat(128) })).json.error).toBe("bad_signature");
		const second = await room.invite();
		const elsewhereSigned = await device.key.sign(joiningMessage(room.id, second.id, device.id, device.ip));
		expect((await room.join(device, invite, { device_sig: elsewhereSigned })).json.error).toBe("bad_signature");
		expect((await room.join(device, invite, { ip: other.ip })).json.error).toBe("bad_request");
		const elsewhere = await newRoom();
		expect((await room.join(device, invite, { room: elsewhere.id })).json.error).toBe("not_found");
		expect((await room.join(device, invite, { room: "ab".repeat(32) })).json.error).toBe("not_found");
		expect((await room.join(device, invite)).status).toBe(200);
	});

	it("does not use up the invite of somebody who is a member already", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		expect((await room.join(member, invite)).status).toBe(200);
		expect((await room.join(await Device.create(), invite)).status).toBe(200);
	});

	it("is refused with an expired or closed invite, and after a removal", async () => {
		const room = await newRoom();
		const device = await Device.create();
		const [short, closed] = [await room.invite(), await room.invite()];
		await sql("UPDATE invites SET expires = ? WHERE key = ?", now() - 1, short.id);
		const doc = await sign("invite", { room: room.id, invite: short.id, expires: now() - 1, label: "" }, room.key);
		await sql("UPDATE invites SET doc = ? WHERE key = ?", JSON.stringify(doc), short.id);
		expect((await room.join(device, short)).json.error).toBe("expired");
		await room.setMembers({ closed_invites: [closed.id] });
		expect((await room.join(device, closed)).json.error).toBe("used");
		expect((await creator.send("POST", room.path("/invites"), closed.doc)).json.error).toBe("used");
		await room.setMembers({ removed: [device.id] });
		expect((await room.join(device, await room.invite())).json.error).toBe("not_allowed");
	});

	it("is settled by the next list, and survives one that did not know of it", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const device = await Device.create();
		await room.join(device, invite);
		await room.setMembers({});
		expect((await room.view(device)).json.joins).toHaveLength(1);
		await room.setMembers({ members: [...room.members.members, device.member("new")], closed_invites: [invite.id] }, admin.key);
		expect((await room.view(device)).json).toMatchObject({ joins: [], invites: [] });
		await room.setMembers(room.without(device), admin.key);
		expect((await room.view(device)).json.error).toBe("not_found");
		expect((await room.join(device, invite)).json.error).toBe("used");
	});

	it("ends with an admin's removal before the newcomer was listed", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const device = await Device.create();
		await room.join(device, invite);
		await room.setMembers({ removed: [device.id] }, admin.key);
		expect((await room.view(device)).json.error).toBe("not_found");
		expect((await room.join(device, invite)).json.error).toBe("not_found");
	});

	it("ends for guests of somebody who was removed or banned", async () => {
		const room = await newRoom({ invite: "members" });
		const [host, guest, guest2] = [await Device.create(), await Device.create(), await Device.create()];
		await room.setMembers({ members: [...room.members.members, host.member()] });
		await room.join(guest, await room.invite({}, host.key));
		await room.setMembers(room.without(host));
		expect((await room.view(guest)).json.error).toBe("not_found");
		await room.join(guest2, await room.invite({}, member.key));
		await publishRegistry({ banned: [member.id] }, creator);
		expect((await room.view(guest2)).json.error).toBe("not_found");
		await publishRegistry({ banned: [] }, creator);
	});

	it("is refused when the room is full", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const crowd = Array.from({ length: 247 }, (_, i) => ({ id: i.toString(16).padStart(64, "f"), name: "x", ip: `10.213.99.${i + 1}`, ip_sig: "00".repeat(64) }));
		const full = await sign("members", { ...room.members, members: [...room.members.members, ...crowd] }, room.key);
		await sql("UPDATE rooms SET members = ? WHERE id = ?", JSON.stringify(full), room.id);
		expect((await room.join(await Device.create(), invite)).json.error).toBe("limit");
	});
});

it("keeps everything when the object was asleep", async () => {
	const room = await newRoom();
	await evictDurableObject(control());
	expect((await room.view(member)).json).toMatchObject(await room.envelopes());
});
