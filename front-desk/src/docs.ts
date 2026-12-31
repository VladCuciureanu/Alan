import { address, isHex, joiningMessage, prefixed, verify } from "./crypto";
import { Refused } from "./errors";

/** The signed documents, checked by the same rules as crates/core. */

/** Every document says it. It rises only for what an older Alan must not ignore. */
export const FORMAT = 3;
/** Of an envelope as JSON without spaces. */
export const MAX_ENVELOPE = 256 * 1024;
export const MAX_MEMBERS = 250;

export type Type = "registry" | "pass" | "room" | "rules" | "members" | "invite" | "join";
export type Level = "owner" | "admins" | "members";

export interface Envelope {
	type: Type;
	payload: string;
	by: string;
	sig: string;
}

interface Any {
	format: number;
}
export interface Registry extends Any {
	version: number;
	/** The devices that count as owner. */
	owners: string[];
	/** Who may create rooms, besides those that a pass allows it. */
	creators: string[];
	/** Who may not, although a pass allows it. */
	no_creators: string[];
	banned: string[];
	/** Whether an invite to a room also lets a device in that is new here. Missing: yes. */
	invites_let_in?: boolean;
}
export interface Pass extends Any {
	pass: string;
	uses: number;
	expires: number;
	/** Whether who comes with it may create rooms. */
	create: boolean;
}
export interface Room extends Any {
	room: string;
	version: number;
	created_by: string;
}
export interface Rules extends Any {
	room: string;
	version: number;
	admins: string[];
	invite: Level;
	remove: Exclude<Level, "members">;
	names_by: Exclude<Level, "members">;
	/** Sealed, like all that says what something is called: only members can read it. */
	about: string;
}
export interface Member {
	id: string;
	/** Sealed. */
	name: string;
	/** Which of the addresses that follow from the key counts in this room. */
	ip_n: number;
	/** The room's secret, for this device. */
	lock: string;
	only?: string[];
	/** A server or the like, not somebody's PC. Only for display. */
	machine?: boolean;
}
export interface Members extends Any {
	room: string;
	version: number;
	/** The version of the rules that it was made under. */
	rules: number;
	expires: number;
	/** Names the room's secret without telling it. */
	secret: string;
	room_lock: string;
	/** Sealed. */
	older?: string;
	members: Member[];
	removed: string[];
	closed_invites: string[];
	/** Sealed. */
	sites?: string;
}
export interface Invite extends Any {
	room: string;
	invite: string;
	expires: number;
	secret: string;
	lock: string;
	/** Sealed. */
	label?: string;
}
export interface Join extends Any {
	room: string;
	invite: string;
	id: string;
	/** Sealed. */
	name: string;
	device_sig: string;
	machine?: boolean;
}

interface Payloads {
	registry: Registry;
	pass: Pass;
	room: Room;
	rules: Rules;
	members: Members;
	invite: Invite;
	join: Join;
}

export interface Doc<T extends Type> {
	envelope: Envelope;
	by: string;
	body: Payloads[T];
}

export type Check = (value: unknown) => void;

export const MAX_NUMBER = Number.MAX_SAFE_INTEGER;
const refuse = (reason: string): never => {
	throw new Refused(reason);
};
const must = (good: boolean, reason: string) => {
	if (!good) refuse(reason);
};

// ---- The form: what serde checks in crates/core

const form = (good: boolean) => must(good, "bad_payload");
const id: Check = (v) => form(isHex(v, 32));
const signature: Check = (v) => form(isHex(v, 64));
const text: Check = (v) => form(typeof v === "string");
const whole: Check = (v) => form(Number.isInteger(v) && (v as number) >= 0);
const yesNo: Check = (v) => form(typeof v === "boolean");
/** Rust leaves out a no and takes only what it would write itself, so a written no would be a document that no Alan reads. */
const onlyYes: Check = (v) => form(v === true);
const byte: Check = (v) => form(Number.isInteger(v) && (v as number) >= 0 && (v as number) <= 255);
const who: Check = (v) => form(v === "owner" || v === "admins" || v === "members");

const isObject = (v: unknown): v is Record<string, unknown> =>
	typeof v === "object" && v !== null && !Array.isArray(v);

const listOf =
	(check: Check): Check =>
	(v) =>
		Array.isArray(v) ? v.forEach((entry) => check(entry)) : form(false);

/** These fields; a name that ends in "?" may be left out. Others are what a later Alan has added. */
function shape(fields: Record<string, Check>): Check {
	const known = new Map(Object.entries(fields).map(([k, c]) => [k.replace("?", ""), { c, optional: k.endsWith("?") }]));
	return (v) => {
		if (!isObject(v)) return form(false);
		for (const [k, { c, optional }] of known) {
			if (Object.hasOwn(v, k)) c(v[k]);
			else form(optional);
		}
	};
}

const ids = listOf(id);
const SHAPES: Record<Type, Check> = {
	registry: shape({ version: whole, owners: ids, creators: ids, no_creators: ids, banned: ids, "invites_let_in?": yesNo }),
	pass: shape({ pass: id, uses: whole, expires: whole, create: yesNo }),
	room: shape({ room: id, version: whole, created_by: id }),
	rules: shape({ room: id, version: whole, admins: ids, invite: who, remove: who, names_by: who, about: text }),
	members: shape({
		room: id,
		version: whole,
		rules: whole,
		expires: whole,
		secret: id,
		room_lock: text,
		"older?": text,
		members: listOf(shape({ id, name: text, ip_n: byte, lock: text, "only?": ids, "machine?": onlyYes })),
		removed: ids,
		closed_invites: ids,
		"sites?": text,
	}),
	invite: shape({ room: id, invite: id, expires: whole, secret: id, lock: text, "label?": text }),
	join: shape({ room: id, invite: id, id, name: text, device_sig: signature, "machine?": onlyYes }),
};

// ---- The content: the same checks, limits and order as in crates/core/src/documents.rs

const atMost = (list: { length: number }, max: number) => must(list.length <= max, "limit");
const version = (v: number) => must(v >= 1 && v <= MAX_NUMBER, "bad_version");
const time = (v: number) => must(v <= MAX_NUMBER, "bad_time");
const signedBy = (expected: string, by: string) => must(expected === by, "wrong_signer");
function unique(list: string[]): Set<string> {
	const set = new Set(list);
	must(set.size === list.length, "duplicate");
	return set;
}

// In front of the content: the start of the secret's id, a version and a nonce; behind it the seal.
const HEAD = 8 + 8 + 12;
const SEAL = 16;
const LOCK = 32 + 32 + 16;
const LONGEST = { about: 2048, name: 160, label: 288, relay: 288, sites: 32 * 1024, older: 32 * 1024 };

/** All that can be said of a sealed text without the secret. `newest`: the highest version that it may be made for. */
export function sealed(kind: keyof typeof LONGEST, v: string, newest: number) {
	const good = () => {
		if (v.length > Math.ceil((HEAD + LONGEST[kind] + SEAL) / 3) * 4) return false;
		const bytes = decodeBase64(v);
		const length = (bytes?.length ?? 0) - HEAD - SEAL;
		if (!bytes || length <= 0 || length % 32 || length > LONGEST[kind]) return false;
		const made = new DataView(bytes.buffer).getBigUint64(8);
		return newest === 0 ? made === 0n : made >= 1n && made <= BigInt(newest);
	};
	must(good(), "bad_sealed");
}
const lock = (v: string) => must(v.length < 200 && decodeBase64(v)?.length === LOCK, "bad_sealed");

/** For the front desk's own setting; the rule of crates/core for relays. */
export function isRelay(v: string): boolean {
	const match = /^https?:\/\/[a-z0-9]([a-z0-9.-]{0,251}[a-z0-9])?(:[1-9][0-9]{0,4})?\/?$/.exec(v);
	return !!match && Number(match[2]?.slice(1) ?? 443) <= 65535;
}

const CONTENT: { [T in Type]: (body: Payloads[T], by: string) => void } = {
	registry(body) {
		version(body.version);
		for (const list of [body.owners, body.creators, body.no_creators, body.banned]) unique(list);
	},
	pass(body) {
		must(body.uses >= 1 && body.uses <= 50, "limit");
		time(body.expires);
	},
	room(body, by) {
		signedBy(body.room, by);
		version(body.version);
	},
	rules(body, by) {
		signedBy(body.room, by);
		version(body.version);
		atMost(body.admins, 50);
		unique(body.admins);
		must(![body.remove, body.names_by].includes("members" as never), "bad_right");
		sealed("about", body.about, body.version);
	},
	members(body) {
		version(body.version);
		version(body.rules);
		time(body.expires);
		atMost(body.members, MAX_MEMBERS);
		atMost(body.removed, 500);
		atMost(body.closed_invites, 1000);
		lock(body.room_lock);
		for (const m of body.members) {
			sealed("name", m.name, body.version);
			lock(m.lock);
		}
		if (body.older !== undefined) sealed("older", body.older, body.version);
		if (body.sites !== undefined) sealed("sites", body.sites, body.version);
		const members = unique(body.members.map((m) => m.id));
		unique(body.removed);
		unique(body.closed_invites);
		must(!body.removed.some((r) => members.has(r)), "contradiction");
		for (const m of body.members) {
			unique(m.only ?? []);
			must(!m.only?.some((o) => o === m.id || !members.has(o)), "not_a_member");
		}
	},
	invite(body) {
		time(body.expires);
		lock(body.lock);
		if (body.label !== undefined) sealed("label", body.label, 0);
	},
	join(body, by) {
		signedBy(body.invite, by);
		sealed("name", body.name, 0);
	},
};

// ---- Reading

const countKeys = (v: unknown): number =>
	typeof v === "object" && v !== null
		? Object.values(v).reduce((sum: number, x) => sum + countKeys(x), Array.isArray(v) ? 0 : Object.keys(v).length)
		: 0;

const depth = (v: unknown): number =>
	typeof v === "object" && v !== null ? 1 + Object.values(v).reduce((most: number, x) => Math.max(most, depth(x)), 0) : 0;

/** JSON as crates/core reads it: no repeated keys, whole numbers up to 2^53-1, no half surrogates, not nested without end. */
export function strictJson(bytes: Uint8Array, reason = "bad_payload"): unknown {
	const form = (good: boolean) => must(good, reason);
	let json: string;
	let value: unknown;
	try {
		json = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
		value = JSON.parse(json);
	} catch {
		return refuse(reason);
	}
	let keys = 0;
	const rest = json.replace(/"(?:[^"\\]|\\.)*"(\s*:)?/g, (match, colon: string | undefined) => {
		const literal = colon ? match.slice(0, -colon.length) : match;
		if (literal.includes("\\u")) form((JSON.parse(literal) as string).isWellFormed());
		if (colon) keys++;
		return " ";
	});
	form(!/\d[.eE]|-/.test(rest) && keys === countKeys(value) && depth(value) < 128);
	form((rest.match(/\d+/g) ?? []).every((n) => Number(n) <= MAX_NUMBER));
	return value;
}

function decodeBase64(encoded: string): Uint8Array<ArrayBuffer> | null {
	try {
		const binary = atob(encoded);
		return btoa(binary) === encoded ? Uint8Array.from(binary, (c) => c.charCodeAt(0)) : null;
	} catch {
		return null;
	}
}

/** Reads a request body that is one signed document. */
export async function openBytes<T extends Type>(type: T, bytes: Uint8Array): Promise<Doc<T>> {
	return open(type, strictJson(bytes, "bad_envelope"));
}

const FRAME = '{"type":"","payload":"","by":"","sig":""}'.length;

/** Checks signature, form and content. Whether the document applies to a room is checked in rooms.ts. */
export async function open<T extends Type>(type: T, value: unknown): Promise<Doc<T>> {
	const envelope = value as Envelope;
	const strings = isObject(value) && ["type", "payload", "by", "sig"].every((k) => typeof value[k] === "string");
	must(strings && Object.keys(envelope).length === 4, "bad_envelope");
	must(envelope.type === type, "unknown_type");
	const { payload: encoded, by, sig } = envelope;
	must(FRAME + type.length + encoded.length + by.length + sig.length <= MAX_ENVELOPE, "too_large");
	must(isHex(by, 32) && isHex(sig, 64), "bad_envelope");
	const payload = decodeBase64(encoded) ?? refuse("bad_envelope");
	must(await verify(by, sig, prefixed(`alan/v1/${type}\0`, payload)), "bad_signature");
	const body = strictJson(payload);
	const format = isObject(body) ? body.format : undefined;
	form(typeof format === "number");
	must(format === FORMAT, (format as number) < FORMAT ? "older_format" : "newer_format");
	SHAPES[type](body);
	CONTENT[type](body as Payloads[T], by);
	if (type === "join") {
		const { room, invite, id, device_sig } = body as Join;
		must(await verify(id, device_sig, joiningMessage(room, invite, id)), "bad_signature");
	}
	if (type === "members") unique(await Promise.all((body as Members).members.map((m) => address(m.id, m.ip_n))));
	return { envelope: { type, payload: encoded, by, sig }, by, body: body as Payloads[T] };
}

/** For documents that were checked before they were stored. */
export function reopen<T extends Type>(_type: T, stored: string): Doc<T> {
	const envelope = JSON.parse(stored) as Envelope;
	const bytes = Uint8Array.from(atob(envelope.payload), (c) => c.charCodeAt(0));
	return { envelope, by: envelope.by, body: JSON.parse(new TextDecoder().decode(bytes)) as Payloads[T] };
}
