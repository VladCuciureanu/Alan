import { env } from "cloudflare:workers";
import { evictDurableObject, runDurableObjectAlarm } from "cloudflare:test";
import { describe, expect, it, vi } from "vitest";
import { LIMITS } from "../src/limits";
import { call, Device, pause, publishRegistry, TestRoom, until } from "./helpers";

const control = () => env.CONTROL.get(env.CONTROL.idFromName("control"));

async function setup(count = 2) {
	const creator = await Device.create();
	const others = await Promise.all(Array.from({ length: count }, () => Device.create()));
	const room = await TestRoom.create(creator, { admins: [creator.id], invite: "members" }, others);
	return { creator, others, room };
}

describe("live", () => {
	it("passes changes on and shows who is online", async () => {
		const { creator, others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		x.watch(room.id);
		await x.online(room.id, a.id);
		y.watch(room.id);
		await x.online(room.id, a.id, b.id);
		await y.online(room.id, a.id, b.id);

		await room.setRules({ name: "cabin" });
		expect((await x.next((m) => m.kind === "room")).doc).toEqual((await room.view()).json.rules);
		const invite = await room.invite();
		expect((await x.next((m) => m.kind === "invite")).doc).toEqual(invite.doc);
		const newcomer = await Device.create();
		await room.join(newcomer, invite);
		expect(await x.next((m) => m.kind === "join")).toMatchObject({ room: room.id, doc: { by: invite.id } });

		y.ws.close(1000);
		await x.online(room.id, a.id);
		await creator.send("DELETE", room.path());
		await x.next((m) => m.kind === "closed" && m.room === room.id);
	});

	it("stops at once for somebody who was removed", async () => {
		const { others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		x.watch(room.id);
		y.watch(room.id);
		await y.online(room.id, a.id, b.id);
		await x.online(room.id, a.id, b.id);
		x.messages.length = 0;

		await room.setMembers(room.without(a));
		await room.setRules({ name: "after" });
		await room.invite();
		await y.online(room.id, b.id);
		await y.next((m) => m.kind === "invite");
		await pause(50);
		// Not even the list that removed them.
		expect(x.messages).toEqual([{ kind: "closed", room: room.id }]);

		x.messages.length = 0;
		x.watch(room.id, "ab".repeat(32));
		await until(() => x.messages.length === 2);
		expect(x.messages.map((m) => m.kind)).toEqual(["closed", "closed"]);
		await room.setRules({ name: "later" });
		await y.next((m) => m.kind === "room");
		await pause(50);
		expect(x.messages).toHaveLength(2);
	});

	it("stops for the removed while they are being removed", async () => {
		const { others: [a, b], room } = await setup();
		const x = await a.live();
		x.watch(room.id);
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
		x.watch(room.id);
		y.watch(room.id);
		await x.online(room.id, a.id, b.id);
		await evictDurableObject(control());
		await room.setRules({ name: "awake" });
		await x.next((m) => m.kind === "room");
		await evictDurableObject(control());
		await room.setMembers(room.without(a));
		await x.next((m) => m.kind === "closed");
		await y.online(room.id, b.id);
		await room.invite();
		await y.next((m) => m.kind === "invite");
		expect(x.messages).toEqual([]);
	});

	it("tells everybody about a new registry and closes sockets of the banned", async () => {
		const { creator, others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		x.watch(room.id);
		y.watch(room.id);
		await y.online(room.id, a.id, b.id);
		await publishRegistry({ banned: [a.id] }, creator);
		expect((await y.next((m) => m.kind === "registry")).doc.type).toBe("registry");
		await until(() => x.closed);
		expect(x.closed!.code).toBe(4403);
		expect(x.messages.some((m) => m.kind === "registry")).toBe(false);
		await y.next((m) => m.kind === "online" && m.ids.join() === b.id);
		await expect(a.live()).rejects.toThrow("403");
		await publishRegistry({ banned: [] }, creator);
	});

	it("is only for devices that belong somewhere", async () => {
		await expect((await Device.create()).live()).rejects.toThrow("403");
		const { others: [a] } = await setup(1);
		expect((await a.send("GET", "/v1/live")).status).toBe(400);
		const headers = { ...(await a.headers("GET", "/v1/live")), Upgrade: "websocket" };
		expect((await call("GET", "/v1/live", { ...headers, "Alan-Sig": "0".repeat(128) })).status).toBe(401);
	});

	it("keeps two sockets per device and drops the oldest", async () => {
		const { others: [a], room } = await setup(1);
		const sockets = [await a.live(), await a.live(), await a.live()];
		await until(() => sockets[0].closed);
		expect(sockets.map((s) => s.closed?.code)).toEqual([4409, undefined, undefined]);
		sockets[2].watch(room.id);
		await sockets[2].online(room.id, a.id);
	});

	it.each([
		["not JSON", "hello"],
		["another form", '{"rooms":"all"}'],
		["a bad id", '{"rooms":["x"]}'],
		["too many rooms", JSON.stringify({ rooms: Array(LIMITS.roomsPerDevice + 1).fill("ab".repeat(32)) })],
		["a long message", " ".repeat(LIMITS.socketMessage) + '{"rooms":[]}'],
	])("closes a socket that sends %s", async (_, text) => {
		const { others: [a] } = await setup(1);
		const x = await a.live();
		x.ws.send(text);
		await until(() => x.closed);
		expect(x.closed!.code).toBe(4400);
	});

	it("closes a socket that sends too much", async () => {
		const { others: [a] } = await setup(1);
		const x = await a.live();
		for (let i = 0; i <= LIMITS.socketMessagesPerMinute; i++) x.watch();
		await until(() => x.closed);
	});

	it("answers pings without waking up, and keeps silent sockets that never sent one", async () => {
		const { others: [a, b] } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		x.ws.send("ping");
		await x.next((m) => m === "pong");
		expect(await runDurableObjectAlarm(control())).toBe(true);
		await pause(20);
		expect([x.closed, y.closed]).toEqual([null, null]);
	});

	it("closes a socket whose pings have stopped, and tells the others", async () => {
		const { others: [a, b], room } = await setup();
		const [x, y] = [await a.live(), await b.live()];
		x.watch(room.id);
		y.watch(room.id);
		await y.online(room.id, a.id, b.id);
		x.ws.send("ping");
		await x.next((m) => m === "pong");
		vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + (LIMITS.silentSeconds + 5) * 1000 });
		try {
			expect(await runDurableObjectAlarm(control())).toBe(true);
			await until(() => x.closed);
			await y.online(room.id, b.id);
			expect([x.closed!.code, y.closed]).toEqual([4408, null]);
		} finally {
			vi.useRealTimers();
		}
	});
});
