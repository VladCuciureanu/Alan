import { isHex, joiningMessage, prefixed, verify } from "./crypto";
import { Refused } from "./errors";

/** The signed documents, checked by the same rules as crates/core. */

/** Of an envelope as JSON without spaces. */
export const MAX_ENVELOPE = 256 * 1024;
export const MAX_MEMBERS = 250;

export type Type = "registry" | "room" | "rules" | "members" | "invite" | "join";
export type Level = "owner" | "admins" | "members";

export interface Envelope {
	type: Type;
	payload: string;
	by: string;
	sig: string;
}

export interface Registry {
	version: number;
	creators: string[];
	banned: string[];
	names: Record<string, { id: string; room: string }>;
}
export interface Room {
	room: string;
	version: number;
	created_by: string;
}
export interface Rules {
	room: string;
	version: number;
	name: string;
	admins: string[];
	invite: Level;
	remove: Exclude<Level, "members">;
	names_by: Exclude<Level, "members">;
	relays: string[];
}
export interface Member {
	id: string;
	name: string;
	ip: string;
	/** Of the address key; checked in control.ts, which has it. */
	ip_sig: string;
	only?: string[];
	/** A server or the like, not somebody's PC. Only for display. */
	machine?: boolean;
}
export interface Members {
	room: string;
	version: number;
	/** The version of the rules that it was made under. */
	rules: number;
	expires: number;
	members: Member[];
	removed: string[];
	closed_invites: string[];
	names: Record<string, { id: string }>;
}
export interface Invite {
	room: string;
	invite: string;
	expires: number;
	label: string;
}
export interface Join {
	room: string;
	invite: string;
	id: string;
	name: string;
	ip: string;
	ip_sig: string;
	device_sig: string;
	machine?: boolean;
}

interface Payloads {
	registry: Registry;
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
const ip: Check = (v) => form(typeof v === "string" && IPV4.test(v));
const who: Check = (v) => form(v === "owner" || v === "admins" || v === "members");
const PART = "(25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)";
const IPV4 = new RegExp(`^${PART}\\.${PART}\\.${PART}\\.${PART}$`);

const isObject = (v: unknown): v is Record<string, unknown> =>
	typeof v === "object" && v !== null && !Array.isArray(v);

const listOf =
	(check: Check): Check =>
	(v) =>
		Array.isArray(v) ? v.forEach((entry) => check(entry)) : form(false);
const mapOf =
	(check: Check): Check =>
	(v) =>
		isObject(v) ? Object.values(v).forEach((entry) => check(entry)) : form(false);

/** Exactly these fields; a name that ends in "?" may be left out. */
function shape(fields: Record<string, Check>): Check {
	const known = new Map(Object.entries(fields).map(([k, c]) => [k.replace("?", ""), { c, optional: k.endsWith("?") }]));
	return (v) => {
		if (!isObject(v)) return form(false);
		form(Object.keys(v).every((k) => known.has(k)));
		for (const [k, { c, optional }] of known) {
			if (Object.hasOwn(v, k)) c(v[k]);
			else form(optional);
		}
	};
}

const ids = listOf(id);
const SHAPES: Record<Type, Check> = {
	registry: shape({ version: whole, creators: ids, banned: ids, names: mapOf(shape({ id, room: id })) }),
	room: shape({ room: id, version: whole, created_by: id }),
	rules: shape({
		room: id,
		version: whole,
		name: text,
		admins: ids,
		invite: who,
		remove: who,
		names_by: who,
		relays: listOf(text),
	}),
	members: shape({
		room: id,
		version: whole,
		rules: whole,
		expires: whole,
		members: listOf(shape({ id, name: text, ip, ip_sig: signature, "only?": ids, "machine?": yesNo })),
		removed: ids,
		closed_invites: ids,
		names: mapOf(shape({ id })),
	}),
	invite: shape({ room: id, invite: id, expires: whole, label: text }),
	join: shape({ room: id, invite: id, id, name: text, ip, ip_sig: signature, device_sig: signature, "machine?": yesNo }),
};

// ---- The content: the same checks, limits and order as in crates/core/src/documents.rs

const atMost = (list: { length: number }, max: number) => must(list.length <= max, "limit");
const version = (v: number) => must(v >= 1 && v <= MAX_NUMBER, "bad_version");
const time = (v: number) => must(v <= MAX_NUMBER, "bad_time");
const signedBy = (expected: string, by: string) => must(expected === by, "wrong_signer");
export const label = (v: string) => must(/^[a-z0-9]([a-z0-9-]{0,30}[a-z0-9])?$/.test(v), "bad_name");

function unique(list: string[]): Set<string> {
	const set = new Set(list);
	must(set.size === list.length, "duplicate");
	return set;
}

// Control, invisible, text direction, private use, and every space but U+0020. The list of crates/core/src/text.rs.
const HIDDEN = new RegExp(
	"[\\0-\\x1f\\x7f-\\xa0\\xad\\u034f\\u0600-\\u0605\\u061c\\u06dd\\u070f\\u0890\\u0891\\u08e2\\u115f\\u1160\\u1680\\u17b4\\u17b5" +
		"\\u180b-\\u180f\\u2000-\\u200f\\u2028-\\u202f\\u205f-\\u206f\\u2800\\u3000\\u3164\\ue000-\\uf8ff\\ufe00-\\ufe0f\\ufeff" +
		"\\uffa0\\ufff0-\\uffff\\u{110bd}\\u{110cd}\\u{13430}-\\u{1343f}\\u{1bca0}-\\u{1bca3}\\u{1d173}-\\u{1d17a}\\u{e0000}-\\u{10ffff}]",
	"u",
);

export function visible(v: string, max: number) {
	const length = v.length <= 2 * max ? [...v].length : Infinity;
	const good = length >= 1 && length <= max && !HIDDEN.test(v) && !/^ | $| {2}/.test(v);
	must(good, "bad_display_name");
}

export function address(v: string) {
	const [a, b, c, d] = v.split(".").map(Number);
	const edge = (n: number) => n === 0 || n === 255;
	must(a === 10 && b === 213 && !edge(c) && !edge(d), "bad_address");
}

export function relay(v: string) {
	const match = /^https?:\/\/[a-z0-9]([a-z0-9.-]{0,251}[a-z0-9])?(:[1-9][0-9]{0,4})?\/?$/.exec(v);
	must(!!match && Number(match[2]?.slice(1) ?? 443) <= 65535, "bad_relay");
}

const CONTENT: { [T in Type]: (body: Payloads[T], by: string) => void } = {
	registry(body) {
		version(body.version);
		unique(body.creators);
		unique(body.banned);
		Object.keys(body.names).forEach(label);
	},
	room(body, by) {
		signedBy(body.room, by);
		version(body.version);
	},
	rules(body, by) {
		signedBy(body.room, by);
		version(body.version);
		label(body.name);
		atMost(body.admins, 50);
		unique(body.admins);
		must(![body.remove, body.names_by].includes("members" as never), "bad_right");
		atMost(body.relays, 4);
		unique(body.relays);
		body.relays.forEach(relay);
	},
	members(body) {
		version(body.version);
		version(body.rules);
		time(body.expires);
		atMost(body.members, MAX_MEMBERS);
		atMost(body.removed, 500);
		atMost(body.closed_invites, 1000);
		atMost(Object.keys(body.names), 100);
		for (const m of body.members) {
			visible(m.name, 32);
			address(m.ip);
		}
		const members = unique(body.members.map((m) => m.id));
		unique(body.members.map((m) => m.ip));
		unique(body.removed);
		unique(body.closed_invites);
		must(!body.removed.some((r) => members.has(r)), "contradiction");
		for (const m of body.members) {
			unique(m.only ?? []);
			must(!m.only?.some((o) => o === m.id || !members.has(o)), "not_a_member");
		}
		for (const [name, entry] of Object.entries(body.names)) {
			label(name);
			must(members.has(entry.id), "not_a_member");
		}
	},
	invite(body) {
		time(body.expires);
		if (body.label !== "") visible(body.label, 64);
	},
	join(body, by) {
		signedBy(body.invite, by);
		visible(body.name, 32);
		address(body.ip);
	},
};

// ---- Reading

const countKeys = (v: unknown): number =>
	typeof v === "object" && v !== null
		? Object.values(v).reduce((sum: number, x) => sum + countKeys(x), Array.isArray(v) ? 0 : Object.keys(v).length)
		: 0;

/** JSON as serde reads it: no repeated keys, whole numbers only, no half surrogates. */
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
	form(!/\d[.eE]|-/.test(rest) && keys === countKeys(value));
	return value;
}

/** A request body with exactly these fields. */
export function fieldsOf<K extends string>(bytes: Uint8Array, ...names: K[]): Record<K, unknown> {
	const value = strictJson(bytes);
	shape(Object.fromEntries(names.map((name) => [name, () => {}])))(value);
	return value as Record<K, unknown>;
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
	SHAPES[type](body);
	CONTENT[type](body as Payloads[T], by);
	if (type === "join") {
		const { room, invite, id, ip, device_sig } = body as Join;
		must(await verify(id, device_sig, joiningMessage(room, invite, id, ip)), "bad_signature");
	}
	return { envelope: { type, payload: encoded, by, sig }, by, body: body as Payloads[T] };
}

/** For documents that were checked before they were stored. */
export function reopen<T extends Type>(_type: T, stored: string): Doc<T> {
	const envelope = JSON.parse(stored) as Envelope;
	const bytes = Uint8Array.from(atob(envelope.payload), (c) => c.charCodeAt(0));
	return { envelope, by: envelope.by, body: JSON.parse(new TextDecoder().decode(bytes)) as Payloads[T] };
}
