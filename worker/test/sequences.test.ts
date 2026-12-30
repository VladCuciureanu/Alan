import { env } from "cloudflare:workers";
import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import vectors from "./vectors.json";
import { type Envelope, reopen, type Type } from "../src/docs";
import { codeFor } from "../src/errors";
import { type Answer, Device, sign } from "./helpers";
import { ALAN, testKey } from "./keys";

/** The sequences of crates/core, sent through the whole Worker at the time that they were made for. */

const control = () => env.CONTROL.get(env.CONTROL.idFromName("control"));
const devices = new Map<string, Device>();

beforeAll(async () => {
	vi.useFakeTimers({ toFake: ["Date"], now: vectors.now * 1000 });
	for (const n of [1, 2, 3, 4, 5, 8, 9]) {
		const device = await Device.create(testKey(n), false);
		device.ip = `10.213.77.${n}`;
		devices.set(device.id, device);
	}
});
afterAll(() => {
	vi.useRealTimers();
});

beforeEach(async () => {
	await runInDurableObject(control(), (_, { storage: { sql } }) => {
		for (const table of ["meta", "devices", "rooms", "closed", "access", "invites", "shares"]) sql.exec(`DELETE FROM ${table}`);
		for (const { id, ip } of devices.values()) {
			sql.exec("INSERT INTO devices (id, ip, created, seen, nonces) VALUES (?, ?, 0, 0, '[]')", id, ip);
		}
	});
	await evictDurableObject(control());
});

const body = (doc: Envelope): any => reopen(doc.type, JSON.stringify(doc)).body;

async function deliver(doc: Envelope): Promise<Answer> {
	const creator = [...devices.values()][0];
	const content = body(doc);
	const path = `/v1/rooms/${content.room}`;
	switch (doc.type) {
		case "registry":
			return creator.send("PUT", "/v1/registry", doc);
		case "invite":
			return creator.send("POST", `${path}/invites`, doc);
		case "join":
			return devices.get(content.id)!.send("POST", "/v1/join", { join: doc });
		default:
			return creator.send("PUT", `${path}/${doc.type}`, doc);
	}
}

const skipped: string[] = [];
it.each(vectors.sequences)("$name", async ({ name, before, then, ok, reason }) => {
	const creator = [...devices.values()][0];
	const registry = { version: 1, creators: [creator.id], banned: [], names: {} };
	expect((await creator.send("PUT", "/v1/registry", await sign("registry", registry, ALAN))).status).toBe(204);

	const docs = before as { type: Type }[] as Envelope[];
	const current = new Map<Type, any>();
	const isRoom = docs[0]?.type === "room";
	if (isRoom) {
		const [room, rules, members] = docs;
		expect((await creator.send("POST", "/v1/rooms", { room, rules, members })).status).toBe(201);
	}
	for (const [i, doc] of docs.entries()) {
		if (!isRoom || i > 2) expect((await deliver(doc)).status).toBeLessThan(300);
		current.set(doc.type, body(doc));
	}

	const last = then as { type: Type } as Envelope;
	const answer = await deliver(last);
	const seen = current.get(last.type)?.version;
	// A device takes any higher version of an admin's list, the Worker only the next.
	const skips = last.type === "members" && last.by !== body(last).room && body(last).version > seen + 1;
	if (skips) skipped.push(name);
	if (skips) expect(answer.json.error).toBe("conflict");
	else if (reason === "already_in") {
		// The device gets the room, as when it asks twice, but the invite is not used up.
		expect(answer.status).toBe(200);
		expect(answer.json.joins).not.toContainEqual(last);
	}
	else if (ok) expect(answer.status).toBeLessThan(300);
	else {
		// An invite that the Worker never saw looks like one that does not exist.
		expect(answer.json.error).toBe(reason === "missing_invite" ? "not_found" : codeFor(reason!));
	}
});

it("ran nearly all of them as they are meant", () => {
	expect(skipped.length).toBeLessThan(4);
});
