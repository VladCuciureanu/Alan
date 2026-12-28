import { runInDurableObject } from "cloudflare:test";
import { env, exports } from "cloudflare:workers";
import { addressMessage, deviceMessage, joiningMessage, requestMessage, sha256Hex } from "../src/crypto";
import type { Envelope, Invite, Join, Members, Registry, Rules, Type } from "../src/docs";
import { ADDRESS, ADMIN, ALAN, type Key, randomKey } from "./keys";

export const now = () => Math.floor(Date.now() / 1000);
export const DAY = 86400;
const bytes = (text: string) => new TextEncoder().encode(text);

export async function signText(type: string, payload: string, key: Key): Promise<Envelope> {
	const raw = bytes(payload);
	const sig = await key.sign(bytes(`alan/v1/${type}\0${payload}`));
	return { type: type as Type, payload: btoa(String.fromCharCode(...raw)), by: await key.id(), sig };
}
export const sign = (type: Type, payload: object, key: Key) => signText(type, JSON.stringify(payload), key);

export interface Answer {
	status: number;
	json: any;
	headers: Headers;
}

let addresses = 0;
export const control = () => env.CONTROL.get(env.CONTROL.idFromName("control"));

/** Reaches into the running object. */
export const change = <R>(act: (object: any) => R): Promise<R> =>
	runInDurableObject(control() as DurableObjectStub, (object) => act(object) as any) as Promise<R>;

/** What a new device sends to be let in. */
export const introduce = async (device: Device, room: string, invite: { key: Key; id: string }) => ({
	invite: { room, invite: invite.id, proof: await invite.key.sign(deviceMessage(device.id)) },
});

export class Device {
	ip = "";
	ip_sig = "";
	readonly address = `198.51.${100 + (++addresses >> 8)}.${addresses & 255}`;
	private constructor(
		readonly key: Key,
		readonly id: string,
	) {}

	/** Known devices are put into storage; how a device registers has tests of its own. */
	static async create(key = randomKey(), known = true): Promise<Device> {
		const device = new Device(key, await key.id());
		if (known && key === ADMIN) Object.assign(device, (await device.send("POST", "/v1/device", {})).json);
		else if (known) {
			// Another device may have got this address by chance.
			for (let n = addresses; !device.ip; n += 7) {
				const ip = `10.213.${200 + (Math.floor(n / 250) % 50)}.${1 + (n % 250)}`;
				const taken = await runInDurableObject(control(), (_, state) =>
					state.storage.sql.exec("SELECT 1 FROM devices WHERE ip = ?", ip).toArray(),
				);
				if (!taken.length) device.ip = ip;
			}
			device.ip_sig = await ADDRESS.sign(addressMessage(device.id, device.ip));
			await runInDurableObject(control(), (_, state) => {
				const row = [device.id, device.ip, now(), now()];
				state.storage.sql.exec("INSERT INTO devices (id, ip, created, seen, nonces) VALUES (?, ?, ?, ?, '[]')", ...row);
			});
		}
		return device;
	}

	async headers(method: string, path: string, body = "", over: { time?: number; nonce?: string } = {}) {
		const time = String(over.time ?? now());
		const nonce = over.nonce ?? crypto.randomUUID().replaceAll("-", "");
		const message = requestMessage(method, path, time, nonce, await sha256Hex(bytes(body)));
		return {
			"Alan-Id": this.id,
			"Alan-Time": time,
			"Alan-Nonce": nonce,
			"Alan-Sig": await this.key.sign(message as Uint8Array<ArrayBuffer>),
			"CF-Connecting-IP": this.address,
		} as Record<string, string>;
	}

	async send(method: string, path: string, body?: unknown, over?: { time?: number; nonce?: string }): Promise<Answer> {
		const text = body === undefined ? "" : JSON.stringify(body);
		return call(method, path, await this.headers(method, path, text, over), body === undefined ? undefined : text);
	}

	member(name = "m", only?: string[]) {
		return { id: this.id, name, ip: this.ip, ip_sig: this.ip_sig, ...(only && { only }) };
	}

	async live(): Promise<Live> {
		const headers = { ...(await this.headers("GET", "/v1/live")), Upgrade: "websocket" };
		const response = await exports.default.fetch(new Request("https://alan.test/v1/live", { headers }));
		if (!response.webSocket) throw new Error(`no socket: ${response.status}`);
		return new Live(response.webSocket);
	}
}

export async function call(method: string, path: string, headers: Record<string, string>, body?: string): Promise<Answer> {
	const response = await exports.default.fetch(new Request(`https://alan.test${path}`, { method, headers, body }));
	const text = await response.text();
	return { status: response.status, json: text ? JSON.parse(text) : null, headers: response.headers };
}

export class Live {
	readonly messages: any[] = [];
	closed: { code: number; reason: string } | null = null;
	constructor(readonly ws: WebSocket) {
		ws.addEventListener("message", (e) => {
			this.messages.push(e.data === "pong" ? "pong" : JSON.parse(e.data as string));
		});
		ws.addEventListener("close", (e) => {
			this.closed = { code: e.code, reason: e.reason };
		});
		ws.accept();
	}
	watch(...rooms: string[]) {
		this.ws.send(JSON.stringify({ rooms }));
	}
	/** Waits for a message that fits, and forgets everything up to it. */
	async next(fits: (m: any) => boolean): Promise<any> {
		return until(() => {
			const at = this.messages.findIndex(fits);
			return at < 0 ? undefined : this.messages.splice(0, at + 1).pop();
		});
	}
	online = (room: string, ...ids: string[]) =>
		this.next((m) => m.kind === "online" && m.room === room && m.ids.join() === [...ids].sort().join());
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

export const registry: Registry = { version: 0, creators: [], banned: [], names: {} };
export async function publishRegistry(change: Partial<Registry>, by: Device): Promise<Answer> {
	Object.assign(registry, change, { version: registry.version + 1 });
	return by.send("PUT", "/v1/registry", await sign("registry", registry, ALAN));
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
			room: id, version: 1, name: "treehouse", admins: [], invite: "admins", remove: "admins", names_by: "admins", relays: [],
		};
		this.members = {
			room: id, version: 1, rules: 1, expires: now() + 30 * DAY, members: [creator.member("creator")], removed: [], closed_invites: [], names: {},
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
			await publishRegistry({ creators: [...registry.creators, creator.id] }, creator);
		}
		const room = await TestRoom.draft(creator, rules, others);
		const answer = await room.post();
		if (answer.status !== 201) throw new Error(JSON.stringify(answer));
		return room;
	}

	path = (rest = "") => `/v1/rooms/${this.id}${rest}`;

	async envelopes(createdBy = this.creator.id) {
		return {
			room: await sign("room", { room: this.id, version: 1, created_by: createdBy }, this.key),
			rules: await sign("rules", this.rules, this.key),
			members: await sign("members", this.members, this.key),
		};
	}
	post = async (by = this.creator) => by.send("POST", "/v1/rooms", await this.envelopes());

	/** Puts the next members list, and keeps it if it was accepted. */
	async setMembers(change: Partial<Members>, signer: Key = this.key, by = this.creator): Promise<Answer> {
		const next = { ...this.members, rules: this.rules.version, ...change, version: change.version ?? this.members.version + 1 };
		const answer = await by.send("PUT", this.path("/members"), await sign("members", next, signer));
		if (answer.status === 204) this.members = next;
		return answer;
	}
	async setRules(change: Partial<Rules>, signer: Key = this.key, by = this.creator): Promise<Answer> {
		const next = { ...this.rules, ...change, version: change.version ?? this.rules.version + 1 };
		const answer = await by.send("PUT", this.path("/rules"), await sign("rules", next, signer));
		if (answer.status === 204) this.rules = next;
		return answer;
	}
	/** Takes somebody out of the list and marks the device as removed. */
	without = (device: Device): Partial<Members> => ({
		members: this.members.members.filter((m) => m.id !== device.id),
		removed: [...this.members.removed, device.id],
	});

	async invite(change: Partial<Invite> = {}, signer: Key = this.key, by = this.creator) {
		const key = randomKey();
		const id = await key.id();
		const doc = await sign("invite", { room: this.id, invite: id, expires: now() + DAY, label: "", ...change }, signer);
		return { key, id, doc, answer: await by.send("POST", this.path("/invites"), doc) };
	}
	async join(device: Device, invite: { key: Key; id: string }, change: Partial<Join> = {}): Promise<Answer> {
		const join = { room: this.id, invite: invite.id, id: device.id, name: "newcomer", ip: device.ip, ip_sig: device.ip_sig, device_sig: "", ...change };
		join.device_sig ||= await device.key.sign(joiningMessage(join.room, join.invite, join.id, join.ip));
		return device.send("POST", "/v1/join", { join: await sign("join", join, invite.key) });
	}
	view = (by = this.creator) => by.send("GET", this.path());
}
