import { runInDurableObject } from "cloudflare:test";
import { env, exports } from "cloudflare:workers";
import { address, deviceMessage, joiningMessage, requestMessage, sha256Hex, toHex } from "../src/crypto";
import { type Envelope, FORMAT, type Invite, type Join, type Members, type Registry, type Rules, type Type } from "../src/docs";
import { ADMIN, type Key, OWNER, randomKey } from "./keys";

export const now = () => Math.floor(Date.now() / 1000);
export const DAY = 86400;
const bytes = (text: string) => new TextEncoder().encode(text);

export async function signText(type: string, payload: string, key: Key): Promise<Envelope> {
	const raw = bytes(payload);
	const sig = await key.sign(bytes(`alan/v1/${type}\0${payload}`));
	return { type: type as Type, payload: btoa(String.fromCharCode(...raw)), by: await key.id(), sig };
}
export const sign = (type: Type, payload: object, key: Key) => signText(type, JSON.stringify(payload), key);

/** What stands where a sealed text or a lock belongs: right in form, and always the same for the same content. */
function filler(text: string, length: number): Uint8Array {
	let state = 7;
	for (const byte of bytes(text)) state = (state * 31 + byte) >>> 0;
	return Uint8Array.from({ length }, () => ((state = (state * 1103515245 + 12345) >>> 0) >> 16) & 255);
}
const base64 = (raw: Uint8Array) => btoa(String.fromCharCode(...raw));
export function sealedText(text: string, version = 1): string {
	const raw = filler(text, 8 + 8 + 12 + 32 + 16);
	new DataView(raw.buffer).setBigUint64(8, BigInt(version));
	return base64(raw);
}
export const lockFor = (id: string) => base64(filler(id, 80));
export const freshSecret = () => toHex(crypto.getRandomValues(new Uint8Array(32)));

/** An answer over a connection, or the refusal to open one. */
export type Answer = { ok: boolean; error?: string } & Record<string, any>;

let addresses = 0;
const inside = new Set<string>();
/** A key whose address no other device of this file has, so that chance makes no test fail. */
async function freshKey(): Promise<Key> {
	const key = randomKey();
	const ip = await address(await key.id(), 0);
	return inside.has(ip) ? freshKey() : (inside.add(ip), key);
}
/** Two known devices with the same address. */
export async function twins(): Promise<[Device, Device]> {
	const seen = new Map<string, Key>();
	for (;;) {
		const key = randomKey();
		const ip = await address(await key.id(), 0);
		const other = seen.get(ip);
		if (other) return [await Device.create(other), await Device.create(key)];
		seen.set(ip, key);
	}
}
export const control = () => env.CONTROL.get(env.CONTROL.idFromName("desk"));

/** Reaches into the running object. */
export const change = <R>(act: (object: any) => R): Promise<R> =>
	runInDurableObject(control() as DurableObjectStub, (object) => act(object) as any) as Promise<R>;

export const sql = (query: string, ...values: unknown[]) =>
	runInDurableObject(control(), (_, state) => state.storage.sql.exec(query, ...values).toArray()) as Promise<any[]>;

let owned: Promise<void> | undefined;
/** Puts an owner into storage; how a front desk gets one has tests of its own. */
export async function haveOwner() {
	registry.owners = [await ADMIN.id()];
	const doc = JSON.stringify(await sign("registry", registry, OWNER));
	await sql("INSERT OR REPLACE INTO meta (key, value) VALUES ('owner', ?), ('registry', ?)", await OWNER.id(), doc);
	await change((object) => (object.cachedRegistry = undefined));
}

/** What a new device shows to be let in, as the header `Alan-Invite`. */
export const introduce = async (device: Device, room: string, invite: { key: Key; id: string }) =>
	[room, invite.id, await invite.key.sign(deviceMessage(device.id))].join(".");

export class Device {
	readonly address = `198.51.${100 + (++addresses >> 8)}.${addresses & 255}`;
	private constructor(
		readonly key: Key,
		readonly id: string,
	) {}

	/** Known devices are put into storage; how a device registers has tests of its own. */
	static async create(given?: Key, known = true): Promise<Device> {
		const key = given ?? (await freshKey());
		const device = new Device(key, await key.id());
		if (known) {
			await (owned ??= haveOwner());
			await sql("INSERT OR IGNORE INTO devices (id, created, seen, nonces) VALUES (?, ?, ?, '[]')", device.id, now(), now());
		}
		return device;
	}

	async headers(over: { time?: number; nonce?: string; path?: string; host?: string } = {}): Promise<Record<string, string>> {
		const time = String(over.time ?? now());
		const nonce = over.nonce ?? crypto.randomUUID().replaceAll("-", "");
		const message = requestMessage("GET", over.host ?? "alan.test", over.path ?? "/v1/live", time, nonce, await sha256Hex(new Uint8Array()));
		return {
			Upgrade: "websocket",
			"Alan-Format": String(FORMAT),
			"Alan-Id": this.id,
			"Alan-Time": time,
			"Alan-Nonce": nonce,
			"Alan-Sig": await this.key.sign(message as Uint8Array<ArrayBuffer>),
			"CF-Connecting-IP": this.address,
		};
	}

	/** Opens the connection that `ask` uses, or says why it cannot. */
	async connect(shown?: string, header = "Alan-Invite"): Promise<Answer> {
		const { answer, live } = await open({ ...(await this.headers()), ...(shown && { [header]: shown }) });
		this.own = live ?? undefined;
		return answer;
	}

	private own?: Live;
	private opening?: Promise<Answer>;
	/** On one connection for all, opened when it is needed. */
	async ask(what: string, fields: object = {}): Promise<Answer> {
		if (!this.own || this.own.closed) {
			const answer = await (this.opening ??= this.connect().finally(() => (this.opening = undefined)));
			if (!answer.ok) return answer;
		}
		return this.own!.ask(what, fields);
	}
	/** Forgets its connection, so that the next request opens another. */
	leave() {
		this.own?.ws.close(1000);
		this.own = undefined;
	}
	put = (doc: unknown) => this.ask("put", { doc });

	member(name = "m", only?: string[]) {
		return { id: this.id, name: sealedText(name), ip_n: 0, lock: lockFor(this.id), ...(only && { only }) };
	}

	/** Another connection, to listen on. */
	async live(): Promise<Live> {
		const { answer, live } = await open(await this.headers());
		if (!live) throw new Error(`no socket: ${answer.error}`);
		return live;
	}
}

export async function get(path: string, headers: Record<string, string> = {}, method = "GET") {
	const response = await exports.default.fetch(new Request(`https://alan.test${path}`, { method, headers }));
	return { status: response.status, json: response.webSocket ? null : ((await response.json()) as any), socket: response.webSocket };
}

/** One attempt to connect, with exactly these headers. */
export async function open(headers: Record<string, string>): Promise<{ answer: Answer; live: Live | null }> {
	const { status, json, socket } = await get("/v1/live", headers);
	if (!socket) return { answer: { ok: false, status, ...json }, live: null };
	const live = new Live(socket);
	const hello = await live.next((m) => m.kind === "hello");
	return { answer: { ok: true, hello }, live };
}

export const NOTHING = { room: 0, rules: 0, members: 0, open: "" };

export class Live {
	readonly messages: any[] = [];
	closed: { code: number; reason: string } | null = null;
	private asked = 0;
	private readonly waiting = new Map<number, (answer: Answer) => void>();
	constructor(readonly ws: WebSocket) {
		ws.addEventListener("message", (e) => {
			const { n, ...message } = e.data === "pong" ? { kind: "pong" } : JSON.parse(e.data as string);
			const done = this.waiting.get(n);
			if (done) done(message as Answer);
			else this.messages.push(message);
		});
		ws.addEventListener("close", (e) => {
			this.closed = { code: e.code, reason: e.reason };
			for (const done of this.waiting.values()) done({ ok: false, error: "closed" });
		});
		ws.accept();
	}
	ask(what: string, fields: object = {}): Promise<Answer> {
		const n = ++this.asked;
		return new Promise((done) => {
			this.waiting.set(n, done);
			this.ws.send(JSON.stringify({ n, do: what, ...fields }));
		});
	}
	/** Listens to these rooms, of which it has nothing yet. */
	watch = (...rooms: string[]) => this.ask("rooms", { have: Object.fromEntries(rooms.map((room) => [room, NOTHING])) });
	/** Waits for a message that fits, and forgets everything up to it. */
	async next(fits: (m: any) => boolean): Promise<any> {
		return until(() => {
			const at = this.messages.findIndex(fits);
			return at < 0 ? undefined : this.messages.splice(0, at + 1).pop();
		});
	}
	online = (room: string, ...ids: string[]) =>
		this.next((m) => m.kind === "online" && m.room === room && Object.keys(m.at).sort().join() === [...ids].sort().join());
}

export async function until<T>(get: () => T | undefined | null | false): Promise<T> {
	for (let i = 0; i < 200; i++) {
		const value = get();
		if (value) return value;
		await pause(10);
	}
	throw new Error("waited in vain");
}
export const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));

// ---- Registry

export const registry: Registry = { format: FORMAT, version: 0, owners: [], creators: [], no_creators: [], banned: [] };
let owner: Device | undefined;
export async function publishRegistry(change: Partial<Registry>): Promise<Answer> {
	owner ??= await Device.create(ADMIN);
	Object.assign(registry, change, { version: registry.version + 1 });
	return owner.ask("set_registry", { doc: await sign("registry", registry, OWNER) });
}

// ---- A room with its key

export class TestRoom {
	rules: Rules;
	members: Members;
	private constructor(
		readonly key: Key,
		readonly id: string,
		readonly creator: Device,
	) {
		this.rules = {
			format: FORMAT, room: id, version: 1, admins: [], invite: "admins", remove: "admins", names_by: "admins", about: sealedText("treehouse"),
		};
		this.members = {
			format: FORMAT, room: id, version: 1, rules: 1, expires: now() + 30 * DAY, secret: freshSecret(), room_lock: lockFor(id),
			members: [creator.member("creator")], removed: [], closed_invites: [],
		};
	}

	static async draft(creator: Device, rules: Partial<Rules> = {}, others: Device[] = []): Promise<TestRoom> {
		const key = randomKey();
		const room = new TestRoom(key, await key.id(), creator);
		Object.assign(room.rules, rules);
		room.members.members.push(...others.map((d) => d.member()));
		return room;
	}

	static async create(creator: Device, rules: Partial<Rules> = {}, others: Device[] = []): Promise<TestRoom> {
		if (!registry.creators.includes(creator.id)) {
			await publishRegistry({ creators: [...registry.creators, creator.id] });
		}
		const room = await TestRoom.draft(creator, rules, others);
		const answer = await room.post();
		if (!answer.ok) throw new Error(JSON.stringify(answer));
		return room;
	}

	async envelopes(createdBy = this.creator.id) {
		return {
			room: await sign("room", { format: FORMAT, room: this.id, version: 1, created_by: createdBy }, this.key),
			rules: await sign("rules", this.rules, this.key),
			members: await sign("members", this.members, this.key),
		};
	}
	post = async (by = this.creator) => by.ask("create", await this.envelopes());

	/** Puts the next members list, and keeps it if it was accepted. */
	async setMembers(change: Partial<Members>, signer: Key = this.key, by = this.creator): Promise<Answer> {
		const next = { ...this.members, rules: this.rules.version, ...change, version: change.version ?? this.members.version + 1 };
		const answer = await by.put(await sign("members", next, signer));
		if (answer.ok) this.members = next;
		return answer;
	}
	async setRules(change: Partial<Rules>, signer: Key = this.key, by = this.creator): Promise<Answer> {
		const next = { ...this.rules, ...change, version: change.version ?? this.rules.version + 1 };
		const answer = await by.put(await sign("rules", next, signer));
		if (answer.ok) this.rules = next;
		return answer;
	}
	/** Takes somebody out of the list and marks the device as removed. */
	without = (device: Device): Partial<Members> => ({
		members: this.members.members.filter((m) => m.id !== device.id),
		removed: [...this.members.removed, device.id],
		secret: freshSecret(),
	});

	async invite(change: Partial<Invite> = {}, signer: Key = this.key, by = this.creator) {
		const key = randomKey();
		const id = await key.id();
		const doc = await sign("invite", inviteOf(this.id, id, change), signer);
		return { key, id, doc, answer: await by.put(doc) };
	}
	async join(device: Device, invite: { key: Key; id: string }, change: Partial<Join> = {}): Promise<Answer> {
		const name = sealedText("newcomer", 0);
		const join = { format: FORMAT, room: this.id, invite: invite.id, id: device.id, name, device_sig: "", ...change };
		join.device_sig ||= await device.key.sign(joiningMessage(join.room, join.invite, join.id));
		return sorted(await device.ask("join", { doc: await sign("join", join, invite.key) }));
	}
	/** All documents, as this device gets them. It listens to this room only from then on. */
	async view(by = this.creator): Promise<Answer> {
		const { rooms, ...answer } = await by.ask("rooms", { have: { [this.id]: NOTHING } });
		if (!rooms) return answer as Answer;
		return rooms[this.id] ? sorted({ ok: true, ...rooms[this.id] }) : { ok: false, error: "not_found" };
	}
}

export const inviteOf = (room: string, invite: string, change: Partial<Invite> = {}): Invite => ({
	format: FORMAT, room, invite, expires: now() + DAY, secret: "5e".repeat(32), lock: lockFor(invite), label: sealedText("for a friend", 0), ...change,
});

/** The documents of an answer by their type. */
function sorted({ docs, ...answer }: Answer): Answer {
	if (!docs) return answer as Answer;
	const all = (type: Type) => (docs as Envelope[]).filter((d) => d.type === type);
	const [room, rules, members] = (["room", "rules", "members"] as const).map((type) => all(type)[0]);
	return { ok: true, room, rules, members, invites: all("invite"), joins: all("join") };
}
