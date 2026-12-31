import { env } from "cloudflare:workers";
import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import type { Member, Members, Rules } from "../src/docs";
import { LIMITS } from "../src/limits";
import { checkMembers } from "../src/rooms";
import { deviceMessage, joiningMessage } from "../src/crypto";
import { change, DAY, Device, freshSecret, inviteOf, lockFor, NOTHING, now, publishRegistry, registry, sealedText, sign, TestRoom, twins } from "./helpers";
import { randomKey } from "./keys";

const control = () => env.CONTROL.get(env.CONTROL.idFromName("desk"));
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
		expect((await room.post()).error).toBe("not_allowed");
		await publishRegistry({ creators: [...registry.creators, stranger.id] });
		expect((await room.post()).ok).toBe(true);
		expect(await room.view(stranger)).toMatchObject(await room.envelopes());
		expect((await room.post()).error).toBe("conflict");
	});

	it("needs documents that fit together", async () => {
		await newRoom();
		const room = await TestRoom.draft(creator, {}, [member]);
		const good = await room.envelopes();
		const other = await (await TestRoom.draft(creator)).envelopes();
		const post = async (change: object) => (await creator.ask("create", { ...good, ...change })).error;
		expect(await post({ rules: other.rules })).toBe("bad_request");
		expect(await post({ members: other.members })).toBe("bad_request");
		expect(await post({ room: (await room.envelopes(member.id)).room })).toBe("not_allowed");
		expect(await post({ members: await sign("members", room.members, member.key) })).toBe("not_allowed");
		const list = (change: Partial<Members>) => sign("members", { ...room.members, ...change }, room.key);
		expect(await post({ members: await list({ members: [member.member()] }) })).toBe("bad_request");
		expect(await post({ members: await list({ expires: now() + 32 * DAY }) })).toBe("bad_request");
		expect(await post({ members: await list({ version: now() + 1000 }) })).toBe("bad_request");
		expect(await post({})).toBeUndefined();
	});

	it("refuses a device that never registered", async () => {
		await newRoom();
		const unknown = await Device.create(undefined, false);
		const room = await TestRoom.draft(creator, {}, [unknown]);
		expect(await room.post()).toMatchObject({ error: "bad_request", ids: [unknown.id] });
	});

	it("refuses two members with one address", async () => {
		const [one, two] = await twins();
		await newRoom();
		const room = await TestRoom.draft(creator, {}, [one, two]);
		expect((await room.post()).error).toBe("bad_request");
		room.members.members[2].ip_n = 1;
		expect((await room.post()).ok).toBe(true);
	});

	it("limits rooms per creator", async () => {
		const many = await Device.create();
		const room = await TestRoom.create(many);
		for (let i = 1; i < LIMITS.roomsPerCreator; i++) {
			await sql("INSERT INTO rooms SELECT ?, made_by, created_by, room, rules, members FROM rooms WHERE id = ?", `x${i}`, room.id);
		}
		expect((await (await TestRoom.draft(many)).post()).error).toBe("limit");
		await sql("DELETE FROM rooms WHERE id LIKE 'x%'");
	});
});

describe("who sees a room", () => {
	it("looks the same to outsiders as one that does not exist", async () => {
		const room = await newRoom();
		const stranger = await Device.create();
		const ghost = "ab".repeat(32);
		const elsewhere = await TestRoom.draft(stranger);
		const at = async (r: { id: string }, key: typeof room.key): Promise<[string, object][]> => [
			["rooms", { have: { [r.id]: NOTHING } }],
			["delete", { room: r.id }],
			["put", { doc: await sign("room", { format: 3, room: r.id, version: 2, created_by: creator.id }, key) }],
			["put", { doc: await sign("rules", { ...room.rules, room: r.id, version: 2 }, key) }],
			["put", { doc: await sign("members", { ...room.members, room: r.id, version: 2 }, key) }],
			["put", { doc: await sign("invite", inviteOf(r.id, ghost), key) }],
			["uninvite", { room: r.id, invite: ghost }],
			["restore", { room: r.id, proof: "0".repeat(128) }],
		];
		const [real, none] = [await at(room, room.key), await at(elsewhere, elsewhere.key)];
		for (const [i, [what, fields]] of real.entries()) {
			const text = (answer: object, id: string) => JSON.stringify(answer).replaceAll(id, "room");
			const answer = text(await stranger.ask(what, fields), room.id);
			expect(answer).toBe(text(await stranger.ask(what, none[i][1]), elsewhere.id));
			expect(answer).toMatch(/not_found|not_allowed|"room":null/);
		}
	});

	it("gives members everything", async () => {
		const room = await newRoom();
		const { doc } = await room.invite();
		expect(await room.view(member)).toEqual({ ok: true, ...(await room.envelopes()), invites: [doc], joins: [] });
	});
});

describe("changing a room", () => {
	it("takes exactly the next version, and the same one again", async () => {
		const room = await newRoom();
		const first = room.members;
		expect((await room.setMembers({}, admin.key, member)).ok).toBe(true);
		const json = await room.view();
		expect(await room.setMembers({ version: 4 }, admin.key)).toMatchObject({ error: "conflict", current: json.members });
		expect((await room.setMembers({ version: 1 })).error).toBe("conflict");
		expect((await room.setMembers({ version: 2, expires: first.expires - 5 })).error).toBe("conflict");
		expect((await creator.put(json.members)).ok).toBe(true);
		expect((await room.setRules({ version: 1, about: sealedText("cabin") })).current).toEqual(json.rules);
		expect((await room.setRules({ about: sealedText("cabin") })).ok).toBe(true);
	});

	it("lets the room key skip versions, but not beyond the time", async () => {
		const room = await newRoom();
		expect((await room.setMembers({ version: 9 }, admin.key)).error).toBe("conflict");
		expect((await room.setMembers({ version: 9 })).ok).toBe(true);
		expect((await room.setMembers({ version: 5 })).error).toBe("conflict");
		expect((await room.setMembers({}, admin.key)).ok).toBe(true);
		expect((await room.setRules({ version: 7 })).ok).toBe(true);
		expect((await room.setRules({ version: 6 })).error).toBe("conflict");
		expect((await room.setRules({ version: now() + 500 })).error).toBe("bad_request");
		expect((await room.setMembers({ version: now() + 500 })).error).toBe("bad_request");
		const doc = await sign("room", { format: 3, room: room.id, version: 5, created_by: creator.id }, room.key);
		expect((await creator.put(doc)).ok).toBe(true);
	});

	it("ties a list to the rules it was made under", async () => {
		const room = await newRoom();
		const json = await room.view();
		// The rules have to come first.
		expect(await room.setMembers({ rules: 2 })).toMatchObject({ current: json.rules });
		await room.setRules({ about: sealedText("cabin") });
		expect((await room.setMembers({ rules: 1 })).ok).toBe(true);
		expect((await room.setMembers({ rules: 2 }, admin.key)).ok).toBe(true);
		const { members } = (await room.view());
		for (const signer of [admin.key, room.key]) {
			expect(await room.setMembers({ rules: 1 }, signer)).toMatchObject({ current: members });
		}
		const draft = await TestRoom.draft(creator);
		draft.members.rules = 2;
		expect((await draft.post()).error).toBe("conflict");
	});

	it("lets one of two admins win who write at once", async () => {
		const room = await newRoom();
		const [a, b] = await Promise.all([
			creator.put(await sign("members", { ...room.members, version: 2, expires: now() + DAY }, room.key)),
			admin.put(await sign("members", { ...room.members, version: 2, expires: now() + 2 * DAY }, admin.key)),
		]);
		expect([a.ok, b.ok].sort()).toEqual([false, true]);
		const loser = a.ok ? b : a;
		const stored = (await room.view()).members;
		expect(loser.current).toEqual(stored);
		expect(stored.by).toBe(a.ok ? room.id : admin.id);
	});

	it("lets only one of twenty win", async () => {
		const room = await newRoom();
		const docs = await Promise.all(
			Array.from({ length: 20 }, (_, i) => sign("members", { ...room.members, version: 2, expires: now() + DAY + i }, room.key)),
		);
		const answers = await Promise.all(docs.map((doc) => creator.put(doc)));
		expect(answers.filter((a) => a.ok)).toHaveLength(1);
		expect(answers.filter((a) => a.error === "conflict")).toHaveLength(19);
	});

	it("takes documents only from those who may sign", async () => {
		const room = await newRoom();
		const other = await newRoom();
		expect((await room.setMembers({}, member.key)).error).toBe("not_allowed");
		expect((await room.setRules({}, admin.key)).error).toBe("not_allowed");
		expect((await room.setMembers({}, other.key)).error).toBe("not_allowed");
		const foreign = await sign("members", { ...other.members, version: 2 }, other.key);
		const mixed = await sign("members", { ...room.members, version: 2 }, room.key);
		expect((await creator.put({ ...mixed, payload: foreign.payload })).error).toBe("bad_signature");
		expect((await creator.put({ ...mixed, type: "rules" })).error).toBe("bad_signature");
		expect((await creator.put({ ...mixed, sig: "0".repeat(128) })).error).toBe("bad_signature");
		expect((await creator.put({ ...mixed, more: 1 })).error).toBe("bad_request");
	});

	it("refuses new lists of an admin whom the rules no longer name, but keeps the old one", async () => {
		const room = await newRoom();
		expect((await room.setMembers({}, admin.key)).ok).toBe(true);
		expect((await room.setRules({ admins: [] })).ok).toBe(true);
		expect((await room.view()).members.by).toBe(admin.id);
		expect((await room.setMembers({}, admin.key)).error).toBe("not_allowed");
	});

	it("moves the creator's place to another device with the room key only", async () => {
		const room = await newRoom();
		const doc = (key: typeof room.key) => sign("room", { format: 3, room: room.id, version: 2, created_by: member.id }, key);
		await publishRegistry({ creators: [...registry.creators, member.id] });
		expect((await admin.put(await doc(admin.key))).error).toBe("not_allowed");
		expect((await creator.put(await doc(room.key))).ok).toBe(true);
		expect((await creator.ask("delete", { room: room.id })).error).toBe("not_allowed");
		expect((await member.ask("delete", { room: room.id })).ok).toBe(true);
	});

	it("lets nobody pass the limit of rooms by naming another creator", async () => {
		const [maker, other] = [await Device.create(), await Device.create()];
		await publishRegistry({ creators: [...registry.creators, maker.id, other.id] });
		const first = await TestRoom.create(maker, {}, [other, member]);
		const hand = async (room: TestRoom, version: number, to: Device) =>
			maker.put(await sign("room", { format: 3, room: room.id, version, created_by: to.id }, room.key));
		// Somebody who could not have made the room, or is not in it.
		expect((await hand(first, 2, member)).error).toBe("not_allowed");
		expect((await hand(first, 2, creator)).error).toBe("not_allowed");
		expect((await hand(first, 2, other)).ok).toBe(true);
		for (let i = 1; i < LIMITS.roomsPerCreator; i++) {
			await sql("INSERT INTO rooms SELECT ?, made_by, created_by, room, rules, members FROM rooms WHERE id = ?", `x${i}`, first.id);
		}
		// All of them count for their maker, and none stops the one who was named.
		expect((await (await TestRoom.draft(maker)).post()).error).toBe("limit");
		const own = await TestRoom.create(other, {}, [maker]);
		const back = await sign("room", { format: 3, room: own.id, version: 2, created_by: maker.id }, own.key);
		expect((await other.put(back)).error).toBe("limit");
		await sql("DELETE FROM rooms WHERE id LIKE 'x%'");
	});

	it("deletes for the creator only, and never lets the room come back", async () => {
		const room = await newRoom();
		expect((await admin.ask("delete", { room: room.id })).error).toBe("not_allowed");
		expect((await creator.ask("delete", { room: room.id })).ok).toBe(true);
		expect((await room.view()).error).toBe("not_found");
		expect((await room.post()).error).toBe("conflict");
		expect(await sql("SELECT * FROM access WHERE room = ?", room.id)).toEqual([]);
	});

	it("still serves a room whose list has expired, so that it can be renewed", async () => {
		const room = await newRoom();
		const old = await sign("members", { ...room.members, expires: now() - 5 }, room.key);
		await sql("UPDATE rooms SET members = ? WHERE id = ?", JSON.stringify(old), room.id);
		const invite = await room.invite();
		const newcomer = await Device.create();
		expect((await room.join(newcomer, invite)).error).toBe("expired");
		expect((await room.setMembers({}, admin.key, admin)).ok).toBe(true);
		expect((await room.join(newcomer, invite)).ok).toBe(true);
	});
});

describe("a list that is refused because of its entries", () => {
	it("names them, so that an admin's app can go on without them", async () => {
		const room = await newRoom();
		const ghost = await Device.create(undefined, false);
		const guest = await Device.create();
		const add = (...more: object[]) => ({ members: [...room.members.members, ...(more as Members["members"])] });
		expect(await room.setMembers(add(ghost.member(), guest.member()), admin.key)).toMatchObject({ error: "bad_request", ids: [ghost.id] });
		expect((await room.setMembers(add(guest.member()), admin.key)).ok).toBe(true);
	});

	it("does not name anybody to those who may not sign", async () => {
		const room = await newRoom();
		const members = [...room.members.members, { ...member.member(), id: "ab".repeat(32) }];
		expect(await room.setMembers({ members }, member.key)).toEqual({ ok: false, error: "not_allowed", message: expect.any(String) });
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
			() => stranger.ask("delete", { room: room.id }),
			() => stranger.ask("invite", { room: room.id, invite: fake.id, proof: "0".repeat(128) }),
			() => room.setMembers({}, room.key, stranger),
			() => room.invite({}, room.key, stranger),
			() => room.join(stranger, fake),
		]) {
			expect(await reads(act)).toBeLessThan(10);
		}
	});
});

describe("what an admin's list may change", () => {
	const ids = { room: "00".repeat(32), creator: "01".repeat(32), a: "0a".repeat(32), b: "0b".repeat(32), m: "0c".repeat(32), n: "0d".repeat(32) };
	const who = (id: string, n: number): Member => ({ id, name: sealedText(`m${n}`), ip_n: 0, lock: "one" });
	const old: Members = {
		room: ids.room, version: 1, rules: 1, expires: now() + DAY,
		members: [who(ids.creator, 1), who(ids.a, 2), who(ids.b, 3), who(ids.m, 4)],
		removed: ["ee".repeat(32)], closed_invites: [], secret: "old", room_lock: "", sites: "sites", format: 3,
	};
	const check = (change: Partial<Members>, by = ids.a, rules = {}) => {
		const body = { ...old, version: 2, ...change };
		const all = { room: ids.room, version: 1, format: 3, about: "", admins: [ids.a, ids.b], invite: "admins", remove: "admins", names_by: "admins", ...rules } as Rules;
		try {
			checkMembers({ by, body, envelope: null! }, old, { format: 3, room: ids.room, version: 1, created_by: ids.creator }, all, null, now());
			return "ok";
		} catch (error) {
			return (error as { reason: string }).reason;
		}
	};
	const edit = (id: string, change: object) => old.members.map((m) => (m.id === id ? { ...m, ...change } : m));
	const drop = (...gone: string[]) => old.members.filter((m) => !gone.includes(m.id));

	const secret = { secret: "new" };
	it.each<[string, Partial<Members>, object, string]>([
		["renew", { expires: now() + 5 * DAY }, {}, "ok"],
		["add somebody", { members: [...old.members, who(ids.n, 9)] }, {}, "ok"],
		["remove a member", { members: drop(ids.m), removed: [...old.removed, ids.m], ...secret }, {}, "ok"],
		["remove a member and keep the sites", { members: drop(ids.m), ...secret }, { names_by: "owner" }, "ok"],
		["remove a member if only the owner may", { members: drop(ids.m), ...secret }, { remove: "owner" }, "not_allowed"],
		["block somebody if only the owner may", { removed: [...old.removed, ids.n], ...secret }, { remove: "owner" }, "not_allowed"],
		["readmit", { removed: [] }, {}, "ok"],
		["readmit if only the owner may", { removed: [] }, { remove: "owner" }, "not_allowed"],
		["remove the creator", { members: drop(ids.creator), ...secret }, {}, "protected"],
		["remove another admin", { members: drop(ids.b), ...secret }, {}, "protected"],
		["mark another admin as removed", { members: drop(ids.b), removed: [...old.removed, ids.b], ...secret }, {}, "protected"],
		["leave out itself", { members: drop(ids.a), ...secret }, {}, "not_allowed"],
		["lock the secret for others again", { members: old.members.map((m) => ({ ...m, lock: "two" })), secret: "new" }, {}, "ok"],
		["say that another admin is a machine", { members: edit(ids.b, { machine: true }) }, {}, "not_allowed"],
		["rename a member", { members: edit(ids.m, { name: "other" }) }, {}, "not_allowed"],
		["rename itself", { members: edit(ids.a, { name: "other" }) }, {}, "ok"],
		["isolate a member", { members: edit(ids.m, { only: [ids.a] }) }, {}, "ok"],
		["isolate a member if only the owner may remove", { members: edit(ids.m, { only: [ids.a] }) }, { remove: "owner" }, "not_allowed"],
		["isolate the creator", { members: edit(ids.creator, { only: [ids.a] }) }, {}, "not_allowed"],
		["change sites", { sites: "other" }, {}, "ok"],
		["change sites if only the owner may", { sites: undefined }, { names_by: "owner" }, "not_allowed"],
	])("%s", (_, change, rules, expected) => {
		expect(check(change, ids.a, rules)).toBe(expected);
		if (expected !== "ok") expect(check(change, ids.room, rules)).toBe("ok");
	});

	it.each([ids.a, ids.room])("nobody leaves without a new secret, signed by %s", (by) => {
		expect(check({ members: drop(ids.m) }, by)).toBe("same_secret");
		expect(check({ removed: [...old.removed, ids.n] }, by)).toBe("same_secret");
	});

	it("no address, not even by the room key", () => {
		const members = edit(ids.m, { ip_n: 1 });
		expect(check({ members })).toBe("not_allowed");
		expect(check({ members }, ids.room)).toBe("not_allowed");
		// The versions in between may have taken somebody out and in again.
		expect(check({ members, version: 3 }, ids.room)).toBe("ok");
		expect(check({ members: [...old.members, { ...who(ids.n, 9), ip_n: 3 }] })).toBe("ok");
	});

	it("nothing by a member or by an admin who was removed", () => {
		expect(check({}, ids.m)).toBe("not_allowed");
		expect(check({ removed: [] }, "ee".repeat(32), { admins: ["ee".repeat(32)] })).toBe("not_allowed");
	});
});

describe("invites", () => {
	it("may be made by whom the rules name", async () => {
		const make = async (room: TestRoom, signer: { key: typeof room.key }) =>
			(await room.invite({}, signer.key, member)).answer.error ?? "ok";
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
		expect((await room.invite({ expires: now() - 1 })).answer.error).toBe("expired");
		expect((await room.invite({ expires: now() + 32 * DAY })).answer.error).toBe("bad_request");
		expect((await room.invite({ room: "ab".repeat(32) })).answer.error).toBe("not_found");
	});

	it("last 72 hours at most if a plain member made them", async () => {
		const room = await newRoom({ invite: "members" });
		const long = { expires: now() + 4 * DAY };
		expect((await room.invite(long, member.key)).answer.error).toBe("bad_request");
		expect((await room.invite({ expires: now() + 3 * DAY - 5 }, member.key)).answer.ok).toBe(true);
		expect((await room.invite(long, admin.key)).answer.ok).toBe(true);
		expect((await room.invite(long)).answer.ok).toBe(true);
	});

	it("can be sent twice, but not with another content", async () => {
		const room = await newRoom();
		const { id, doc } = await room.invite();
		expect((await creator.put(doc)).ok).toBe(true);
		const changed = await sign("invite", inviteOf(room.id, id, { expires: now() + 60 }), room.key);
		expect((await creator.put(changed)).error).toBe("conflict");
		expect((await room.view()).invites).toEqual([doc]);
	});

	it("are limited for a member who is no admin", async () => {
		const room = await newRoom({ invite: "members" });
		for (let i = 0; i < LIMITS.invitesOfMember; i++) expect((await room.invite({}, member.key)).answer.ok).toBe(true);
		expect((await room.invite({}, member.key)).answer.error).toBe("limit");
		expect((await room.invite({}, admin.key)).answer.ok).toBe(true);
	});

	it("can be taken back", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const which = { room: room.id, invite: invite.id };
		expect((await member.ask("uninvite", which)).error).toBe("not_allowed");
		expect((await admin.ask("uninvite", which)).ok).toBe(true);
		expect((await admin.ask("uninvite", which)).error).toBe("not_found");
		expect((await room.join(await Device.create(), invite)).error).toBe("not_found");
	});

	it("end when their signer may no longer invite, and do not come back", async () => {
		const room = await newRoom();
		const invite = await room.invite({}, admin.key);
		await room.setRules({ invite: "owner" });
		await room.setRules({ invite: "admins" });
		expect((await room.join(await Device.create(), invite)).error).toBe("not_found");
	});
});

describe("looking at an invite", () => {
	it("needs its key, and works until somebody else has used it", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const [guest, late] = [await Device.create(), await Device.create()];
		const look = async (device: Device, { id, key } = invite, at = room.id) => {
			const proof = await key.sign(deviceMessage(device.id));
			return device.ask("invite", { room: at, invite: id, proof });
		};
		expect(await look(guest)).toEqual({ ok: true, doc: invite.doc });
		expect((await look(guest, { ...invite, key: randomKey() })).error).toBe("not_allowed");
		expect((await look(guest, invite, "ab".repeat(32))).error).toBe("not_found");
		const other = randomKey();
		expect((await look(guest, { ...invite, id: await other.id(), key: other })).error).toBe("not_found");
		await room.join(guest, invite);
		// The answer to the join may have got lost.
		expect(await look(guest)).toEqual({ ok: true, doc: invite.doc });
		expect((await look(late)).error).toBe("used");
		await room.setMembers({ members: [...room.members.members, guest.member()], closed_invites: [invite.id] });
		expect((await look(guest)).docs).toHaveLength(3);
		expect((await look(late)).error).toBe("used");
	});
});

describe("joining", () => {
	it("works with the owner offline, once per invite", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const [first, second] = [await Device.create(), await Device.create()];
		const answer = await room.join(first, invite);
		expect(answer).toMatchObject({ invites: [invite.doc], joins: [{ type: "join", by: invite.id }] });
		expect(await room.view(first)).toEqual(answer);
		expect((await room.join(second, invite)).error).toBe("used");
		expect(await room.join(first, invite)).toEqual(answer);
		expect((await room.view(second)).error).toBe("not_found");
	});

	it("lets one of many win who use an invite at once", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const devices = await Promise.all(Array.from({ length: 10 }, () => Device.create()));
		const answers = await Promise.all(devices.map((d) => room.join(d, invite)));
		expect(answers.filter((a) => a.ok)).toHaveLength(1);
		expect(answers.filter((a) => a.error === "used")).toHaveLength(9);
		const views = await Promise.all(devices.map((d) => room.view(d)));
		expect(views.map((v) => v.ok)).toEqual(answers.map((a) => a.ok));
		expect((await room.view()).joins).toHaveLength(1);
	});

	it("needs the invite's key, and the caller's own id", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const [device, other] = [await Device.create(), await Device.create()];
		expect((await room.join(device, { id: invite.id, key: randomKey() })).error).toBe("not_allowed");
		expect((await room.join(device, invite, { id: other.id })).error).toBe("bad_signature");
		const theirs = await other.key.sign(joiningMessage(room.id, invite.id, other.id));
		const asOther = { id: other.id, device_sig: theirs };
		expect((await room.join(device, invite, asOther)).error).toBe("not_allowed");
		expect((await room.join(device, invite, { device_sig: "0".repeat(128) })).error).toBe("bad_signature");
		const second = await room.invite();
		const elsewhereSigned = await device.key.sign(joiningMessage(room.id, second.id, device.id));
		expect((await room.join(device, invite, { device_sig: elsewhereSigned })).error).toBe("bad_signature");
		const elsewhere = await newRoom();
		expect((await room.join(device, invite, { room: elsewhere.id })).error).toBe("not_found");
		expect((await room.join(device, invite, { room: "ab".repeat(32) })).error).toBe("not_found");
		expect((await room.join(device, invite)).ok).toBe(true);
	});

	it("does not use up the invite of somebody who is a member already", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		expect((await room.join(member, invite)).ok).toBe(true);
		expect((await room.join(await Device.create(), invite)).ok).toBe(true);
	});

	it("is refused with an expired or closed invite, and after a removal", async () => {
		const room = await newRoom();
		const device = await Device.create();
		const [short, closed] = [await room.invite(), await room.invite()];
		await sql("UPDATE invites SET expires = ? WHERE key = ?", now() - 1, short.id);
		const doc = await sign("invite", inviteOf(room.id, short.id, { expires: now() - 1 }), room.key);
		await sql("UPDATE invites SET doc = ? WHERE key = ?", JSON.stringify(doc), short.id);
		expect((await room.join(device, short)).error).toBe("expired");
		await room.setMembers({ closed_invites: [closed.id] });
		expect((await room.join(device, closed)).error).toBe("used");
		expect((await creator.put(closed.doc)).error).toBe("used");
		await room.setMembers({ removed: [device.id], secret: freshSecret() });
		expect((await room.join(device, await room.invite())).error).toBe("not_allowed");
	});

	it("is settled by the next list, and survives one that did not know of it", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const device = await Device.create();
		await room.join(device, invite);
		await room.setMembers({});
		expect((await room.view(device)).joins).toHaveLength(1);
		await room.setMembers({ members: [...room.members.members, device.member("new")], closed_invites: [invite.id] }, admin.key);
		expect((await room.view(device))).toMatchObject({ joins: [], invites: [] });
		await room.setMembers(room.without(device), admin.key);
		expect((await room.view(device)).error).toBe("not_found");
		expect((await room.join(device, invite)).error).toBe("used");
	});

	it("ends with an admin's removal before the newcomer was listed", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const device = await Device.create();
		await room.join(device, invite);
		await room.setMembers({ removed: [device.id], secret: freshSecret() }, admin.key);
		expect((await room.view(device)).error).toBe("not_found");
		expect((await room.join(device, invite)).error).toBe("not_found");
	});

	it("ends for guests of somebody who was removed or banned", async () => {
		const room = await newRoom({ invite: "members" });
		const [host, guest, guest2] = [await Device.create(), await Device.create(), await Device.create()];
		await room.setMembers({ members: [...room.members.members, host.member()] });
		await room.join(guest, await room.invite({}, host.key));
		await room.setMembers(room.without(host));
		expect((await room.view(guest)).error).toBe("not_found");
		await room.join(guest2, await room.invite({}, member.key));
		await publishRegistry({ banned: [member.id] });
		expect((await room.view(guest2)).error).toBe("not_found");
		await publishRegistry({ banned: [] });
	});

	it("is refused when the room is full", async () => {
		const room = await newRoom();
		const invite = await room.invite();
		const crowd = Array.from({ length: 247 }, (_, i) => ({ id: i.toString(16).padStart(64, "f"), name: sealedText("x"), ip_n: 0, lock: lockFor("x") }));
		const full = await sign("members", { ...room.members, members: [...room.members.members, ...crowd] }, room.key);
		await sql("UPDATE rooms SET members = ? WHERE id = ?", JSON.stringify(full), room.id);
		expect((await room.join(await Device.create(), invite)).error).toBe("limit");
	});
});

it("keeps everything when the object was asleep", async () => {
	const room = await newRoom();
	await evictDurableObject(control());
	expect((await room.view(member))).toMatchObject(await room.envelopes());
});
