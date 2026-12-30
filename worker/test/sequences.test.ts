import { env } from "cloudflare:workers";
import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import vectors from "./vectors.json";
import { type Envelope, reopen, type Type } from "../src/docs";
import { codeFor } from "../src/errors";
import { type Answer, Device, haveOwner, sign } from "./helpers";
import { ADMIN, OWNER, testKey } from "./keys";

/** The sequences of crates/core, sent through the whole Worker at the time that they were made for. */

const control = () => env.CONTROL.get(env.CONTROL.idFromName("desk"));
const devices = new Map<string, Device>();

beforeAll(async () => {
	vi.useFakeTimers({ toFake: ["Date"], now: vectors.now * 1000 });
	for (const n of [1, 2, 3, 4, 5, 8, 9]) {
		const device = await Device.create(testKey(n), false);
		devices.set(device.id, device);
	}
});
afterAll(() => {
	vi.useRealTimers();
});

beforeEach(async () => {
	await runInDurableObject(control(), (_, { storage: { sql } }) => {
		for (const table of ["meta", "devices", "rooms", "closed", "access", "invites", "shares"]) sql.exec(`DELETE FROM ${table}`);
		for (const { id } of devices.values()) {
			sql.exec("INSERT INTO devices (id, created, seen, nonces) VALUES (?, 0, 0, '[]')", id);
		}
	});
	await evictDurableObject(control());
	await haveOwner();
	for (const device of devices.values()) device.leave();
});

const body = (doc: Envelope): any => reopen(doc.type, JSON.stringify(doc)).body;

function deliver(doc: Envelope): Promise<Answer> {
	const creator = [...devices.values()][0];
	return doc.type === "join" ? devices.get(body(doc).id)!.ask("join", { doc }) : creator.put(doc);
}

const skipped: string[] = [];
it.each(vectors.sequences)("$name", async ({ name, before, then, ok, reason }) => {
	const creator = [...devices.values()][0];
	const owner = await Device.create(ADMIN);
	const registry = { format: 3, version: 1, owners: [owner.id], creators: [creator.id], no_creators: [], banned: [] };
	expect((await owner.ask("set_registry", { doc: await sign("registry", registry, OWNER) })).ok).toBe(true);

	const docs = before as { type: Type }[] as Envelope[];
	const current = new Map<Type, any>();
	const isRoom = docs[0]?.type === "room";
	if (isRoom) {
		const [room, rules, members] = docs;
		expect((await creator.ask("create", { room, rules, members })).ok).toBe(true);
	}
	for (const [i, doc] of docs.entries()) {
		if (!isRoom || i > 2) expect((await deliver(doc)).ok).toBe(true);
		current.set(doc.type, body(doc));
	}

	const last = then as { type: Type } as Envelope;
	const answer = await deliver(last);
	const seen = current.get(last.type)?.version;
	// A device takes any higher version of an admin's list, the Worker only the next.
	const skips = last.type === "members" && last.by !== body(last).room && body(last).version > seen + 1;
	if (skips) skipped.push(name);
	if (skips) expect(answer.error).toBe("conflict");
	else if (reason === "already_in") {
		// The device gets the room, as when it asks twice, but the invite is not used up.
		expect(answer.ok).toBe(true);
		expect(answer.docs).not.toContainEqual(last);
	}
	else if (ok) expect(answer.ok).toBe(true);
	else {
		// An invite that the Worker never saw looks like one that does not exist.
		expect(answer.error).toBe(reason === "missing_invite" ? "not_found" : codeFor(reason!));
	}
});

/** The documents here come from crates/core with real names in them. */
it("neither stores nor tells a name", async () => {
	const [creator, , , guest] = [...devices.values()];
	const owner = await Device.create(ADMIN);
	const registry = { format: 3, version: 1, owners: [owner.id], creators: [creator.id], no_creators: [], banned: [] };
	await owner.ask("set_registry", { doc: await sign("registry", registry, OWNER) });
	const doc = (name: string) => vectors.valid.find((v) => v.name === name)!.envelope as { type: Type } as Envelope;
	const heard: unknown[] = [];
	const tell = async (device: Device, what: string, fields: object) => {
		const answer = await device.ask(what, fields);
		expect(answer.error).toBeUndefined();
		heard.push(what, fields, answer);
	};
	const listener = await creator.live();
	await tell(creator, "create", { room: doc("room"), rules: doc("rules"), members: doc("members signed by the room key") });
	await listener.watch(body(doc("room")).room);
	await tell(creator, "put", { doc: doc("invite") });
	await tell(guest, "join", { doc: doc("join") });
	const relay = vectors.sealing.texts.find((t) => t.kind === "relay")!;
	await tell(creator, "relay", { at: { [vectors.sealing.room]: relay.sealed } });
	await tell(owner, "overview", {});
	await listener.next((m) => m.kind === "online" && Object.values(m.at).includes(relay.sealed));
	heard.push(listener.messages);

	const stored = await runInDurableObject(control(), async (_, { storage }) => [
		...["meta", "devices", "rooms", "closed", "access", "invites", "shares"].map((t) => storage.sql.exec(`SELECT * FROM ${t}`).toArray()),
		Object.keys(Object.fromEntries(await storage.list())),
	]);
	const raw = JSON.stringify([heard, stored, listener.messages]);
	// Also what is inside of the documents, and inside of the texts in there.
	const open = (text: string): string =>
		text + [...text.matchAll(/[A-Za-z0-9+/]{16,}={0,2}/g)].map(([b]) => {
			try {
				return `\n${open(new TextDecoder().decode(Uint8Array.from(atob(b), (c) => c.charCodeAt(0))))}`;
			} catch {
				return "";
			}
		}).join("");
	const all = open(raw);
	expect(all).toContain('"closed_invites":[');
	expect(all).toContain(guest.id);
	for (const name of ["treehouse", "minecraft", "tefan", "for a friend", '"m1"', '"m3"', '"m4"', '"Ana"', "relay.example"]) {
		expect([name, all.includes(name)]).toEqual([name, false]);
	}
});

it("ran nearly all of them as they are meant", () => {
	expect(skipped.length).toBeLessThan(4);
});
