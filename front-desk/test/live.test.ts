import { evictDurableObject, runDurableObjectAlarm } from "cloudflare:test";
import { describe, expect, it, vi } from "vitest";
import { openHash } from "../src/crypto";
import { LIMITS } from "../src/limits";
import { control, Device, NOTHING, pause, publishRegistry, sealedText, TestRoom, until } from "./helpers";
import { ADMIN } from "./keys";

/** The creator leaves again, so that only those are connected who listen here. */
async function setup(count = 2) {
	const creator = await Device.create();
	const others = await Promise.all(Array.from({ length: count }, () => Device.create()));
	const room = await TestRoom.create(creator, { admins: [creator.id], invite: "members" }, others);
	await creator.ask("rooms", { have: {} });
	return { creator, others, room };
}
const later = (n: number) => sealedText(`name ${n}`);
const document = (type: string) => (m: any) => m.kind === "doc" && m.doc.type === type;

describe("live", () => {
	it("passes changes on and shows who is online", async () => {
		const { creator, others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		await x.watch(room.id);
		await x.online(room.id, a.id);
		await y.watch(room.id);
		await x.online(room.id, a.id, b.id);
		await y.online(room.id, a.id, b.id);

		await room.setRules({ about: later(1) });
		const rules = (await x.next(document("rules"))).doc;
		const invite = await room.invite();
		expect((await x.next(document("invite"))).doc).toEqual(invite.doc);
		const newcomer = await Device.create();
		const joined = await room.join(newcomer, invite);
		expect(joined.rules).toEqual(rules);
		expect(await x.next(document("join"))).toMatchObject({ room: room.id, doc: { by: invite.id } });
		await x.online(room.id, a.id, b.id, newcomer.id);

		y.ws.close(1000);
		await x.online(room.id, a.id, newcomer.id);
		await creator.ask("delete", { room: room.id });
		await x.next((m) => m.kind === "closed" && m.room === room.id);
	});

	it("gives only what is newer, for all rooms at once", async () => {
		const { others: [a], room } = await setup();
		const second = await TestRoom.create(room.creator, {}, [a]);
		const invite = await room.invite();
		const x = await a.live();
		const have = (r: TestRoom, open: string) => ({ room: 1, rules: r.rules.version, members: r.members.version, open });
		const none = await openHash([]);
		const ask = (one: object, two: object) => x.ask("rooms", { version: "1.2.3", have: { [room.id]: one, [second.id]: two } });
		const all = (await ask(NOTHING, NOTHING)).rooms;
		expect(all[room.id].docs.map((d: any) => d.type)).toEqual(["room", "rules", "members", "invite"]);
		expect(all[second.id].docs.map((d: any) => d.type)).toEqual(["room", "rules", "members"]);
		const open = await openHash([[invite.id, null]]);
		const same = { docs: [], open: false };
		expect((await ask(have(room, open), have(second, none))).rooms).toEqual({ [room.id]: same, [second.id]: same });
		await second.setRules({ about: later(2) });
		const { rooms } = await ask(have(room, none), { ...have(second, none), rules: 1 });
		expect(rooms[room.id]).toEqual({ docs: [invite.doc], open: true });
		expect(rooms[second.id].docs.map((d: any) => d.type)).toEqual(["rules"]);
	});

	it("tells members at which relay somebody is, and nobody else", async () => {
		const { others: [a, b], room } = await setup();
		const other = await TestRoom.create(await Device.create(), {}, [a]);
		const [x, y] = [await a.live(), await b.live()];
		await x.watch(room.id, other.id);
		await y.watch(room.id);
		const at = sealedText("relay", Math.floor(Date.now() / 1000));
		expect(await x.ask("relay", { at: { [room.id]: at, [other.id]: at, ["ab".repeat(32)]: at } })).toEqual({ ok: true });
		await y.next((m) => m.kind === "online" && m.at[a.id] === at && m.at[b.id] === null);
		expect(y.messages.filter((m) => m.room === other.id)).toEqual([]);
		// It stays while the object sleeps, and goes with the connection.
		await evictDurableObject(control());
		await y.watch(room.id);
		await y.next((m) => m.kind === "online" && m.at[a.id] === at);
		x.ws.close(1000);
		await y.online(room.id, b.id);

		for (const bad of ["https://relay.example", at.slice(4), sealedText("relay", 2 ** 40), 5]) {
			expect((await y.ask("relay", { at: { [room.id]: bad } })).error).toBe("bad_request");
		}
	});

	it("stops at once for somebody who was removed", async () => {
		const { others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		await x.watch(room.id);
		await y.watch(room.id);
		await y.online(room.id, a.id, b.id);
		await x.online(room.id, a.id, b.id);
		x.messages.length = 0;

		await room.setMembers(room.without(a));
		await room.setRules({ about: later(1) });
		await room.invite();
		await y.online(room.id, b.id);
		await y.next(document("invite"));
		await pause(50);
		// Not even the list that removed them.
		expect(x.messages).toEqual([{ kind: "closed", room: room.id }]);

		x.messages.length = 0;
		const ghost = "ab".repeat(32);
		expect(await x.watch(room.id, ghost)).toEqual({ ok: true, rooms: { [room.id]: null, [ghost]: null } });
		await room.setRules({ about: later(2) });
		await y.next(document("rules"));
		await pause(50);
		expect(x.messages).toEqual([]);
	});

	it("stops for the removed while they are being removed", async () => {
		const { others: [a, b], room } = await setup();
		const x = await a.live();
		await x.watch(room.id);
		await x.online(room.id, a.id);
		// The removal and an invite by another member at the same moment.
		await Promise.all([room.setMembers(room.without(a)), room.invite({}, b.key, b), room.invite({}, b.key, b)]);
		await x.next((m) => m.kind === "closed");
		await room.invite({}, b.key, b);
		await pause(50);
		expect(x.messages).toEqual([]);
	});

	it("goes on after the object was asleep", async () => {
		const { others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		await x.watch(room.id);
		await y.watch(room.id);
		await x.online(room.id, a.id, b.id);
		await evictDurableObject(control());
		await room.setRules({ about: later(1) });
		await x.next(document("rules"));
		await evictDurableObject(control());
		await room.setMembers(room.without(a));
		await x.next((m) => m.kind === "closed");
		await y.online(room.id, b.id);
		await room.invite();
		await y.next(document("invite"));
		expect(x.messages).toEqual([]);
	});

	it("closes the connections of the blocked, and tells whoever may create rooms now", async () => {
		const { creator, others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		await x.watch(room.id);
		await y.watch(room.id);
		await y.online(room.id, a.id, b.id);
		await publishRegistry({ banned: [a.id], creators: [creator.id, b.id] });
		await until(() => x.closed);
		expect(x.closed!.code).toBe(4403);
		await y.next((m) => m.kind === "rights" && m.create === true);
		await expect(a.live()).rejects.toThrow("not_allowed");
		await publishRegistry({ banned: [], creators: [creator.id] });
		await y.next((m) => m.kind === "rights" && m.create === false);
		// Nobody hears who is blocked.
		expect(JSON.stringify([...x.messages, ...y.messages])).not.toContain("banned");
	});

	it("keeps two sockets per device and drops the oldest", async () => {
		const { others: [a], room } = await setup(1);
		const sockets = [await a.live(), await a.live(), await a.live()];
		await until(() => sockets[0].closed);
		expect(sockets.map((s) => s.closed?.code)).toEqual([4409, undefined, undefined]);
		await sockets[2].watch(room.id);
		await sockets[2].online(room.id, a.id);
	});

	it.each([
		["not JSON", "hello"],
		["another form", '{"rooms":"all"}'],
		["no number", '{"n":"1","do":"rooms"}'],
		["bytes", new Uint8Array(3)],
		["a long message", `{"n":1,"do":"rooms","x":"${" ".repeat(LIMITS.socketMessage)}"}`],
	])("closes a socket that sends %s", async (_, text) => {
		const { others: [a] } = await setup(1);
		const x = await a.live();
		x.ws.send(text);
		await until(() => x.closed);
		expect(x.closed!.code).toBe(4400);
	});

	it.each<[string, string, object]>([
		["something unknown", "dance", {}],
		["something that every object has", "constructor", {}],
		["no rooms", "rooms", { have: 5, version: 5 }],
		["a bad id", "rooms", { have: { x: NOTHING } }],
		["bad versions", "rooms", { have: { ["ab".repeat(32)]: { room: "1", rules: 1, members: 1 } } }],
		["nothing in place of versions", "rooms", { have: { ["ab".repeat(32)]: null } }],
		["too many rooms", "rooms", { have: Object.fromEntries(Array.from({ length: LIMITS.roomsPerDevice + 1 }, (_, i) => [String(i).padStart(64, "0"), NOTHING])) }],
		["no document", "put", {}],
		["a document of an unknown type", "put", { doc: { type: "later", payload: "", by: "", sig: "" } }],
		["a registry as a document of a room", "put", { doc: { type: "registry", payload: "", by: "", sig: "" } }],
		["no room", "delete", {}],
	])("answers %s with an error and goes on", async (_, what, fields) => {
		const { others: [a], room } = await setup(1);
		const x = await a.live();
		const answer = await x.ask(what, fields);
		if (what === "rooms" && (fields as any).have === 5) expect(answer).toEqual({ ok: true, rooms: {} });
		else expect(answer).toEqual({ ok: false, error: "bad_request", message: expect.any(String) });
		expect((await x.watch(room.id)).ok).toBe(true);
	});

	it("closes a socket that sends too much", async () => {
		const { others: [a] } = await setup(1);
		const x = await a.live();
		for (let i = 0; i <= LIMITS.socketMessagesPerMinute; i++) x.watch();
		await until(() => x.closed);
	});

	it("answers pings without waking up", async () => {
		const { others: [a, b] } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		x.ws.send("ping");
		await x.next((m) => m.kind === "pong");
		expect(await runDurableObjectAlarm(control())).toBe(true);
		await pause(20);
		expect([x.closed, y.closed]).toEqual([null, null]);
	});

	it("closes a socket whose pings have stopped or never came, and tells the others", async () => {
		const { creator, others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		await x.watch(room.id);
		await y.watch(room.id);
		await y.online(room.id, a.id, b.id);
		x.ws.send("ping");
		await x.next((m) => m.kind === "pong");
		const at = (seconds: number) => vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + seconds * 1000 });
		at(LIMITS.silentSeconds - 60);
		try {
			expect(await runDurableObjectAlarm(control())).toBe(true);
			await pause(20);
			expect([x.closed, y.closed]).toEqual([null, null]);
			const z = await creator.live();
			await z.watch(room.id);
			await z.online(room.id, a.id, b.id, creator.id);
			at(90);
			expect(await runDurableObjectAlarm(control())).toBe(true);
			await until(() => x.closed && y.closed);
			await z.online(room.id, creator.id);
			expect([x.closed!.code, y.closed!.code, z.closed]).toEqual([4408, 4408, null]);
		} finally {
			vi.useRealTimers();
		}
	});
});

describe("the owner", () => {
	it("sees ids, and nobody else sees even those", async () => {
		const owner = await Device.create(ADMIN);
		const { creator, others: [a], room } = await setup(1);
		for (const what of ["overview", "registry", "set_registry"]) expect((await creator.ask(what)).error).toBe("not_allowed");
		await a.ask("rooms", { version: "0.3.1", have: { [room.id]: NOTHING } });
		const { rooms, devices } = await owner.ask("overview");
		expect(rooms.find((r: any) => r.id === room.id)).toEqual({
			id: room.id, created_by: creator.id, expires: room.members.expires, members: [creator.id, a.id], joins: [], online: [a.id],
		});
		expect(devices.find((d: any) => d.id === a.id)).toMatchObject({ version: "0.3.1", online: true });
	});

	it("may close any room but not read it", async () => {
		const owner = await Device.create(ADMIN);
		const { room } = await setup(1);
		expect((await room.view(owner)).error).toBe("not_found");
		expect((await owner.ask("delete", { room: room.id })).ok).toBe(true);
		expect((await room.view()).error).toBe("not_found");
	});
});

describe("whoever has the key of a room", () => {
	it("gets its documents, but only whoever has it", async () => {
		const { room } = await setup(1);
		const [finder, thief] = [await Device.create(), await Device.create()];
		const proof = async (key: typeof room.key, device: Device) =>
			key.sign(new Uint8Array([...new TextEncoder().encode("alan/v3/restore\0"), ...device.id.match(/../g)!.map((b) => parseInt(b, 16))]));
		const good = { room: room.id, proof: await proof(room.key, finder) };
		expect((await finder.ask("restore", good)).docs).toEqual(Object.values(await room.envelopes()));
		expect((await thief.ask("restore", good)).error).toBe("not_allowed");
		expect((await thief.ask("restore", { room: room.id, proof: await proof(thief.key, thief) })).error).toBe("not_allowed");

		// It can then write itself into the list, on this connection.
		const members = [...room.members.members, finder.member("finder")];
		expect((await room.setMembers({ members }, room.key, thief)).error).toBe("not_found");
		expect((await room.setMembers({ members }, room.key, finder)).ok).toBe(true);
		expect((await room.view(finder)).ok).toBe(true);
	});
});
