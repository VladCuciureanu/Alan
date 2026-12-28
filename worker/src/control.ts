import { DurableObject } from "cloudflare:workers";
import {
	type Doc,
	type Envelope,
	fieldsOf,
	type Join,
	MAX_MEMBERS,
	type Members,
	open,
	openBytes,
	type Registry,
	reopen,
	type Room,
	type Rules,
	strictJson,
} from "./docs";
import { ApiError, Refused, type Reply } from "./errors";
import type { Env, Signed } from "./index";
import { addressMessage, deviceMessage, isHex, type Signer, signerOf, verify } from "./crypto";
import { CLOCK, Counter, LIMITS } from "./limits";
import { checkInvite, checkMembers, isAdmin, isBanned, JOIN_AFTER_EXPIRY, listed, mayInvite } from "./rooms";

/**
 * All state of the control service, in one object. Every change is made in one go without waiting for anything in
 * between, so two requests can never both act on the same old state.
 */

interface RoomState {
	room: Room;
	rules: Rules;
	members: Members;
	envelopes: { room: Envelope; rules: Envelope; members: Envelope };
}
type InviteRow = { key: string; expires: number; doc: string; joined_by: string | null; joined: string | null };
/** What a new device shows to be let in. */
type Introduction = { room: string; invite: string; proof: string };
/** Something of which there is so much a day. */
type Share = [key: string, max: number];
type Attachment = { id: string; rooms: string[] };

const ok = (body: unknown, status = 200): Reply => ({ status, body: JSON.stringify(body) });
const DONE: Reply = { status: 204, body: null };
const seconds = () => Math.floor(Date.now() / 1000);
const DAY = 86400;

export class Control extends DurableObject<Env> {
	private readonly sql: SqlStorage;
	private readonly failedDevices = new Counter(LIMITS.failedDevicesPerAddressHour, 3600);
	private readonly messages = new WeakMap<WebSocket, { start: number; count: number }>();
	private readonly admins: string[];
	private signer: Promise<Signer | null> | undefined;
	private cachedRegistry: Registry | null | undefined;

	constructor(ctx: DurableObjectState, env: Env) {
		super(ctx, env);
		this.sql = ctx.storage.sql;
		this.admins = (env.ADMIN_IDS ?? "").split(",").map((s) => s.trim()).filter((s) => isHex(s, 32));
		this.sql.exec(`
			CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS devices (
				id TEXT PRIMARY KEY, ip TEXT NOT NULL UNIQUE, created INTEGER NOT NULL, seen INTEGER NOT NULL,
				version TEXT, nonces TEXT NOT NULL
			) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS rooms (
				id TEXT PRIMARY KEY, made_by TEXT NOT NULL, created_by TEXT NOT NULL, room TEXT NOT NULL, rules TEXT NOT NULL,
				members TEXT NOT NULL
			) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS shares (key TEXT PRIMARY KEY, count INTEGER NOT NULL) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS closed (id TEXT PRIMARY KEY) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS access (id TEXT, room TEXT, PRIMARY KEY (id, room)) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS invites (
				room TEXT, key TEXT, expires INTEGER NOT NULL, doc TEXT NOT NULL, joined_by TEXT, joined TEXT,
				posted_by TEXT NOT NULL, devices INTEGER NOT NULL DEFAULT 0,
				PRIMARY KEY (room, key)
			) WITHOUT ROWID;
		`);
		ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
	}

	// ---- Requests

	async handle(request: Signed): Promise<Reply> {
		try {
			return await this.route(request);
		} catch (error) {
			if (error instanceof ApiError) return error.reply();
			throw error;
		}
	}

	private async route(request: Signed): Promise<Reply> {
		const { method, path, id } = request;
		const [, , area, target, part, key] = path.split("/");
		if (area === "device") return this.register(request);
		this.admit(request);
		if (area === "registry") return method === "GET" ? this.getRegistry(id) : this.putRegistry(request.body);
		if (area === "join") return this.join(id, request.body);
		if (area === "admin") return target === "rooms" ? this.adminRooms(id) : this.adminDevices(id);
		if (!target) return this.createRoom(id, request.body);
		if (method === "DELETE" && !part) return this.deleteRoom(id, target);

		if (!this.isMember(id, target)) throw new ApiError("not_found");
		if (!part) return ok(this.view(target));
		if (part === "room" || part === "rules") return this.putRules(id, target, part, request.body);
		if (part === "members") return this.putMembers(id, target, request.body);
		return method === "POST" ? this.postInvite(id, target, request.body) : this.deleteInvite(id, target, key);
	}

	/** Known device, not banned, request not seen before, and not too many of them. */
	private admit({ id, time, nonce }: Pick<Signed, "id" | "time" | "nonce">) {
		const row = this.sql.exec<{ nonces: string }>("SELECT nonces FROM devices WHERE id = ?", id).toArray()[0];
		if (!row || isBanned(this.registry(), id)) throw new ApiError("not_allowed");
		const now = seconds();
		this.sql.exec("UPDATE devices SET seen = ?, nonces = ? WHERE id = ?", now, remember(row.nonces, time, nonce, now), id);
	}

	private async register(request: Signed): Promise<Reply> {
		const { id, address, body } = request;
		const { version, invite } = registration(strictJson(body));
		const key = await this.addressKey();
		const answer = async (ip: string) => ok({ ip, ip_sig: await key.sign(addressMessage(id, ip)) });
		if (this.addressOf(id)) return answer(this.registerAgain(request, version));

		if (this.admins.includes(id)) return answer(this.registerNew(request, version, []));
		// Counted before anything is waited for, so that many attempts at once do not slip through.
		if (!this.failedDevices.take(address, seconds())) throw new ApiError("limit");
		const proven = !!invite && (await verify(invite.invite, invite.proof, deviceMessage(id)));
		if (this.addressOf(id)) {
			this.failedDevices.giveBack(address);
			return answer(this.registerAgain(request, version));
		}
		// One answer for every reason, and nothing is written.
		const shares = proven ? this.sharesOf(invite) : null;
		if (!shares) throw new ApiError("not_allowed");
		this.failedDevices.giveBack(address);
		return answer(this.registerNew(request, version, shares, invite));
	}

	private registerAgain(request: Signed, version: string | null): string {
		this.admit(request);
		const { id } = request;
		if (version) this.sql.exec("UPDATE devices SET version = ? WHERE id = ? AND version IS NOT ?", version, id, version);
		return this.addressOf(id)!;
	}

	private registerNew({ id, time, nonce }: Signed, version: string | null, shares: Share[], invite?: Introduction | null): string {
		if (isBanned(this.registry(), id)) throw new ApiError("not_allowed");
		const now = seconds();
		return this.ctx.storage.transactionSync(() => {
			this.takeShares([["devices", LIMITS.devicesPerDay], ...shares], now);
			const total = Number(this.meta("devices") ?? 0) + 1;
			if (total > LIMITS.devices) throw new ApiError("limit");
			this.setMeta("devices", String(total));
			const free = this.freeAddress();
			this.sql.exec(
				"INSERT INTO devices (id, ip, created, seen, version, nonces) VALUES (?, ?, ?, ?, ?, ?)",
				id, free, now, now, version, remember("[]", time, nonce, now),
			);
			if (invite) {
				this.sql.exec("UPDATE invites SET devices = devices + 1 WHERE room = ? AND key = ?", invite.room, invite.invite);
			}
			return free;
		});
	}

	/** Without the key nobody can register or enter a room: a claim to an address that is not signed is worth nothing. */
	private async addressKey(): Promise<Signer> {
		this.signer ??= signerOf(this.env.ADDRESS_KEY);
		const signer = await this.signer;
		if (!signer) throw new ApiError("limit", { status: 503 });
		return signer;
	}

	/**
	 * If this invite is stored here, open and valid now, and has not registered too many devices: whose daily shares a new
	 * device takes from. Only reads.
	 */
	private sharesOf({ room, invite }: Introduction): Share[] | null {
		const row = this.sql
			.exec<{ doc: string; posted_by: string; made_by: string }>(
				`SELECT doc, posted_by, made_by FROM invites JOIN rooms ON rooms.id = invites.room
				WHERE invites.room = ? AND key = ? AND joined IS NULL AND devices < ?`,
				room, invite, LIMITS.devicesPerInvite,
			)
			.toArray()[0];
		const state = row && this.load(room);
		if (!state) return null;
		const doc = reopen("invite", row.doc);
		try {
			checkInvite(doc, state.rules, state.members, this.registry(), seconds());
		} catch (error) {
			if (error instanceof Refused) return null;
			throw error;
		}
		const inviters = [...new Set([doc.by, row.posted_by])];
		return [
			...inviters.map((by): Share => [`by ${by}`, LIMITS.devicesPerInviterDay]),
			[`into ${room}`, LIMITS.devicesPerRoomDay],
			[`made by ${row.made_by}`, LIMITS.devicesPerCreatorDay],
		];
	}

	/** Counts one for each of these today, or refuses. Call it in a transaction, so that a refusal leaves no trace. */
	private takeShares(shares: Share[], now: number) {
		const day = String(Math.floor(now / DAY));
		if (this.meta("day") !== day) {
			this.sql.exec("DELETE FROM shares");
			this.setMeta("day", day);
		}
		for (const [key, max] of shares) {
			const { count } = this.sql
				.exec<{ count: number }>(
					"INSERT INTO shares (key, count) VALUES (?, 1) ON CONFLICT (key) DO UPDATE SET count = count + 1 RETURNING count",
					key,
				)
				.one();
			if (count > max) throw new ApiError("limit");
		}
	}

	private freeAddress(): string {
		for (let i = 0; i < 100; i++) {
			const [a, b] = crypto.getRandomValues(new Uint32Array(2));
			const ip = `10.213.${1 + (a % 254)}.${1 + (b % 254)}`;
			if (!this.count("SELECT COUNT(*) AS n FROM devices WHERE ip = ?", ip)) return ip;
		}
		throw new ApiError("limit");
	}

	// ---- Registry

	/** The registry names people and rooms, so a device that belongs nowhere is told that there is none. */
	private getRegistry(id: string): Reply {
		const stored = this.meta("registry");
		if (!stored || !this.belongs(id)) throw new ApiError("not_found");
		return { status: 200, body: stored };
	}

	private async putRegistry(body: Uint8Array): Promise<Reply> {
		const doc = await openBytes("registry", body);
		if (!isHex(this.env.ALAN_KEY, 32) || doc.by !== this.env.ALAN_KEY) throw new ApiError("not_allowed");

		const stored = this.meta("registry");
		if (stored && doc.body.version <= reopen("registry", stored).body.version) {
			if (stored === JSON.stringify(doc.envelope)) return DONE;
			throw new ApiError("conflict", { current: JSON.parse(stored) });
		}
		if (doc.body.version > seconds()) throw new Refused("future_version");
		this.setMeta("registry", JSON.stringify(doc.envelope));
		this.cachedRegistry = doc.body;
		// Whoever a banned device had invited loses the room as well, until an admin has listed them.
		for (const { id } of this.sql.exec<{ id: string }>("SELECT id FROM rooms").toArray()) {
			this.tidy(id);
			this.dismiss(id);
		}
		const message = JSON.stringify({ kind: "registry", doc: doc.envelope });
		for (const { ws, id, rooms } of this.sockets()) {
			if (isBanned(doc.body, id)) this.drop(ws, rooms, 4403, "not_allowed");
			else if (this.belongs(id)) send(ws, message);
		}
		return DONE;
	}

	private registry(): Registry | null {
		if (this.cachedRegistry === undefined) {
			const stored = this.meta("registry");
			this.cachedRegistry = stored ? reopen("registry", stored).body : null;
		}
		return this.cachedRegistry;
	}

	/** In a room, allowed to create one, or an admin. */
	private belongs(id: string): boolean {
		return (
			this.admins.includes(id) ||
			!!this.registry()?.creators.includes(id) ||
			this.count("SELECT COUNT(*) AS n FROM (SELECT 1 FROM access WHERE id = ? LIMIT 1)", id) > 0
		);
	}

	// ---- Rooms

	private async createRoom(id: string, bytes: Uint8Array): Promise<Reply> {
		const mayCreate = () => !!this.registry()?.creators.includes(id);
		if (!mayCreate()) throw new ApiError("not_allowed");
		const parts = fieldsOf(bytes, "room", "rules", "members");
		const room = await open("room", parts.room);
		const rules = await open("rules", parts.rules);
		const members = await open("members", parts.members);

		const key = room.body.room;
		const check = () => {
			if (!mayCreate() || room.body.created_by !== id) throw new ApiError("not_allowed");
			if (rules.body.room !== key) throw new ApiError("bad_request");
			if (Math.max(room.body.version, rules.body.version) > seconds()) throw new Refused("future_version");
			checkMembers(members, null, room.body, rules.body, this.registry(), seconds());
			if (!listed(members.body, id)) throw new ApiError("bad_request");
			const taken = "SELECT (SELECT COUNT(*) FROM rooms WHERE id = ?1) + (SELECT COUNT(*) FROM closed WHERE id = ?1) AS n";
			if (this.count(taken, key)) throw new ApiError("conflict");
			if (this.count("SELECT COUNT(*) AS n FROM rooms") >= LIMITS.rooms) throw new ApiError("limit");
			// By whoever made them, whomever they name as creator since.
			if (this.count("SELECT COUNT(*) AS n FROM rooms WHERE made_by = ?", id) >= LIMITS.roomsPerCreator) {
				throw new ApiError("limit");
			}
			this.checkDevices(members.body, null);
		};
		check();
		await this.checkSignatures(members.body.members);
		check();
		this.ctx.storage.transactionSync(() => {
			this.takeShares([[`rooms of ${id}`, LIMITS.roomsPerCreatorDay]], seconds());
			this.sql.exec(
				"INSERT INTO rooms (id, made_by, created_by, room, rules, members) VALUES (?, ?, ?, ?, ?, ?)",
				key, id, id, JSON.stringify(room.envelope), JSON.stringify(rules.envelope), JSON.stringify(members.envelope),
			);
			this.tidy(key, new Set());
		});
		return ok(this.view(key), 201);
	}

	/** The rules, or the document that names the creator's device. Both are signed by the room key. */
	private async putRules(id: string, key: string, part: "room" | "rules", bytes: Uint8Array): Promise<Reply> {
		const next = await openBytes(part, bytes);
		const state = this.member(id, key);
		if (next.body.room !== key) throw new Refused("unknown_room");
		if (this.sameOrConflict(next, state[part].version, state.envelopes[part])) return DONE;
		if (next.body.version > seconds()) throw new Refused("future_version");
		if ("created_by" in next.body && next.body.created_by !== state.room.created_by) {
			this.checkNewCreator(next.body.created_by, state.members);
		}
		this.sql.exec(`UPDATE rooms SET ${part} = ? WHERE id = ?`, JSON.stringify(next.envelope), key);
		if ("created_by" in next.body) this.sql.exec("UPDATE rooms SET created_by = ? WHERE id = ?", next.body.created_by, key);
		this.tidy(key);
		this.dismiss(key);
		this.tell(key, { kind: "room", room: key, doc: next.envelope });
		return DONE;
	}

	/** The place of a creator goes only to somebody who could have made the room. */
	private checkNewCreator(id: string, members: Members) {
		if (!listed(members, id) || !this.registry()?.creators.includes(id) || isBanned(this.registry(), id)) {
			throw new ApiError("not_allowed");
		}
		const rooms = this.count("SELECT COUNT(*) AS n FROM rooms WHERE made_by = ?1 OR created_by = ?1", id);
		if (rooms >= LIMITS.roomsPerCreator) throw new ApiError("limit");
	}

	private async putMembers(id: string, key: string, bytes: Uint8Array): Promise<Reply> {
		const next = await openBytes("members", bytes);
		// Everything is checked before the signatures of the entries, and again after that wait.
		const check = (): RoomState | null => {
			const state = this.member(id, key);
			if (next.body.room !== key) throw new Refused("unknown_room");
			if (this.sameOrConflict(next, state.members.version, state.envelopes.members)) return null;
			// Made under rules that are not here yet: the caller has to send them first. The other way round, it has to
			// make the list again under the rules that the current one knows.
			if (next.body.rules > state.rules.version) throw new ApiError("conflict", { current: state.envelopes.rules });
			if (next.body.rules < state.members.rules) throw new ApiError("conflict", { current: state.envelopes.members });
			checkMembers(next, state.members, state.room, state.rules, this.registry(), seconds());
			this.checkDevices(next.body, state.members);
			return state;
		};
		const first = check();
		if (!first) return DONE;
		const old = new Map(first.members.members.map((m) => [m.id, m]));
		await this.checkSignatures(
			next.body.members.filter((m) => old.get(m.id)?.ip !== m.ip || old.get(m.id)?.ip_sig !== m.ip_sig),
		);
		const state = check();
		if (!state) return DONE;

		this.ctx.storage.transactionSync(() => {
			const before = this.withAccess(key, state.members);
			this.sql.exec("UPDATE rooms SET members = ? WHERE id = ?", JSON.stringify(next.envelope), key);
			this.tidy(key, before);
		});
		this.dismiss(key);
		this.tell(key, { kind: "room", room: key, doc: next.envelope });
		return DONE;
	}

	/**
	 * True if exactly this document is stored already, as when an answer got lost. The room key may skip versions,
	 * everybody else has to sign the next one.
	 */
	private sameOrConflict(next: Doc<"room" | "rules" | "members">, version: number, stored: Envelope): boolean {
		const { body, by, envelope } = next;
		if (body.version === version && envelope.payload === stored.payload) return true;
		if (body.version === version + 1 || (body.version > version && by === body.room)) return false;
		throw new ApiError("conflict", { current: stored });
	}

	/**
	 * Entries that are new or changed must be devices of ours with their own address. The answer names those that are not,
	 * so that an admin's app can make the list without them.
	 */
	private checkDevices(next: Members, old: Members | null) {
		const known = new Map(old?.members.map((m) => [m.id, m.ip]));
		const wrong = next.members.filter(({ id, ip }) => known.get(id) !== ip && this.addressOf(id) !== ip);
		if (wrong.length) throw new ApiError("bad_request", { ids: wrong.map((m) => m.id) });
	}

	/** Whether the address key signed the address of each of these. */
	private async checkSignatures(entries: { id: string; ip: string; ip_sig: string }[]) {
		const key = await this.addressKey();
		const good = await Promise.all(entries.map((m) => verify(key.id, m.ip_sig, addressMessage(m.id, m.ip))));
		const wrong = entries.filter((_, i) => !good[i]);
		if (wrong.length) throw new ApiError("bad_request", { ids: wrong.map((m) => m.id) });
	}

	private deleteRoom(id: string, key: string): Reply {
		const row = this.sql.exec<{ created_by: string }>("SELECT created_by FROM rooms WHERE id = ?", key).toArray()[0];
		const admin = this.admins.includes(id);
		if (!row || (!admin && !this.isMember(id, key))) throw new ApiError("not_found");
		if (!admin && row.created_by !== id) throw new ApiError("not_allowed");
		this.ctx.storage.transactionSync(() => {
			this.sql.exec("INSERT INTO closed (id) VALUES (?)", key);
			this.sql.exec("DELETE FROM rooms WHERE id = ?", key);
			this.sql.exec("DELETE FROM invites WHERE room = ?", key);
			this.sql.exec("DELETE FROM access WHERE room = ?", key);
		});
		this.dismiss(key);
		return DONE;
	}

	/** What a member may see. Joins that an admin has not yet written into the list are included. */
	private view(key: string) {
		const { envelopes, members } = this.load(key)!;
		const now = seconds();
		const rows = this.inviteRows(key).filter((row) => row.joined || row.expires > now);
		return {
			...envelopes,
			invites: rows.map((row) => JSON.parse(row.doc) as Envelope),
			joins: this.pendingJoins(rows, members).map((row) => JSON.parse(row.joined!) as Envelope),
		};
	}

	private load(key: string): RoomState | null {
		const row = this.sql
			.exec<{ room: string; rules: string; members: string }>("SELECT room, rules, members FROM rooms WHERE id = ?", key)
			.toArray()[0];
		if (!row) return null;
		const room = reopen("room", row.room);
		const rules = reopen("rules", row.rules);
		const members = reopen("members", row.members);
		return {
			room: room.body,
			rules: rules.body,
			members: members.body,
			envelopes: { room: room.envelope, rules: rules.envelope, members: members.envelope },
		};
	}

	/** The room as it is now, if the caller still belongs to it. */
	private member(id: string, key: string): RoomState {
		const state = this.isMember(id, key) ? this.load(key) : null;
		if (!state) throw new ApiError("not_found");
		return state;
	}

	// ---- Invites and joins

	private async postInvite(id: string, key: string, bytes: Uint8Array): Promise<Reply> {
		const invite = await openBytes("invite", bytes);
		const { rules, members } = this.member(id, key);
		checkInvite(invite, rules, members, this.registry(), seconds());

		const stored = JSON.stringify(invite.envelope);
		const rows = this.inviteRows(key);
		const same = rows.find((row) => row.key === invite.body.invite);
		if (same) {
			if (JSON.parse(same.doc).payload === invite.envelope.payload) return { status: 201, body: null };
			throw new ApiError("conflict");
		}
		const open = rows.filter((row) => row.joined || row.expires > seconds());
		const own = open.filter((row) => reopen("invite", row.doc).by === invite.by).length;
		const max = isAdmin(invite.by, rules, members) ? LIMITS.invites : LIMITS.invitesOfMember;
		if (open.length >= LIMITS.invites || own >= max) throw new ApiError("limit");
		if (rows.length >= LIMITS.invites) {
			this.sql.exec("DELETE FROM invites WHERE room = ? AND joined IS NULL AND expires <= ?", key, seconds());
		}
		this.sql.exec(
			"INSERT INTO invites (room, key, expires, doc, posted_by) VALUES (?, ?, ?, ?, ?)",
			key, invite.body.invite, invite.body.expires, stored, id,
		);
		this.tell(key, { kind: "invite", room: key, doc: invite.envelope });
		return { status: 201, body: null };
	}

	private deleteInvite(id: string, key: string, invite: string): Reply {
		const { room, rules, members } = this.member(id, key);
		if (room.created_by !== id && !mayInvite(id, rules, members, this.registry())) throw new ApiError("not_allowed");
		// A used one stays until the newcomer is in the list, or the newcomer would lose the room.
		const gone = this.sql.exec("DELETE FROM invites WHERE room = ? AND key = ? AND joined IS NULL", key, invite);
		if (!gone.rowsWritten) {
			throw new ApiError(this.inviteRows(key).some((row) => row.key === invite) ? "used" : "not_found");
		}
		return DONE;
	}

	private async join(id: string, bytes: Uint8Array): Promise<Reply> {
		const join = await open("join", fieldsOf(bytes, "join").join);
		if (join.body.id !== id) throw new ApiError("not_allowed");
		if (join.body.ip !== this.addressOf(id)) throw new ApiError("bad_request");
		await this.checkSignatures([join.body]);

		const key = join.body.room;
		if (this.isMember(id, key)) return ok(this.view(key));
		// The caller may be a stranger here: a few rows, and no more unless the invite is one of this room.
		const row = this.sql
			.exec<InviteRow>("SELECT key, expires, doc, joined_by, joined FROM invites WHERE room = ? AND key = ?", key, join.body.invite)
			.toArray()[0];
		const state = this.load(key);
		if (!state) throw new ApiError("not_found");
		if (state.members.closed_invites.includes(join.body.invite)) throw new ApiError("used");
		if (!row) throw new ApiError("not_found");
		if (row.joined) throw new ApiError("used");

		const now = seconds();
		const invite = reopen("invite", row.doc);
		checkInvite(invite, state.rules, state.members, this.registry(), now);
		if (state.members.removed.includes(id)) throw new Refused("removed");
		if (state.members.expires <= now) throw new ApiError("expired");
		if (state.members.members.length + this.pendingJoins(this.inviteRows(key), state.members).length >= MAX_MEMBERS) {
			throw new ApiError("limit");
		}
		if (this.count("SELECT COUNT(*) AS n FROM access WHERE id = ?", id) >= LIMITS.roomsPerDevice) {
			throw new ApiError("limit");
		}
		this.ctx.storage.transactionSync(() => {
			this.sql.exec(
				"UPDATE invites SET joined_by = ?, joined = ? WHERE room = ? AND key = ?",
				id, JSON.stringify(join.envelope), key, row.key,
			);
			this.grant(id, key);
		});
		this.tell(key, { kind: "join", room: key, doc: join.envelope });
		return ok(this.view(key));
	}

	private inviteRows(key: string): InviteRow[] {
		return this.sql
			.exec<InviteRow>("SELECT key, expires, doc, joined_by, joined FROM invites WHERE room = ?", key)
			.toArray();
	}

	/** Joins that count although the list does not have them yet. */
	private pendingJoins(rows: InviteRow[], members: Members): InviteRow[] {
		const settled = new Set([...members.members.map((m) => m.id), ...members.removed]);
		return rows.filter((r) => r.joined_by && !settled.has(r.joined_by) && !members.closed_invites.includes(r.key));
	}

	/**
	 * Forgets invites, and the joins made with them, that no longer count, and brings the table `access` in line with
	 * the documents. Writes only what changed. `before` is who had access until now.
	 */
	private tidy(key: string, before?: Set<string>) {
		const state = this.load(key);
		if (!state) return;
		const { rules, members } = state;
		const now = seconds();
		before ??= this.withAccess(key, members);
		for (const row of this.inviteRows(key)) {
			// An unused one that expired is kept for a while, so that its owner hears why it does not work.
			const counts =
				now < row.expires + JOIN_AFTER_EXPIRY &&
				!members.closed_invites.includes(row.key) &&
				!(row.joined_by && members.removed.includes(row.joined_by)) &&
				mayInvite(reopen("invite", row.doc).by, rules, members, this.registry());
			if (!counts) this.sql.exec("DELETE FROM invites WHERE room = ? AND key = ?", key, row.key);
		}
		const after = this.withAccess(key, members);
		for (const id of before) {
			if (!after.has(id)) this.sql.exec("DELETE FROM access WHERE id = ? AND room = ?", id, key);
		}
		for (const id of after) if (!before.has(id)) this.grant(id, key);
	}

	// ---- Who belongs to a room

	private isMember(id: string, key: string): boolean {
		return this.count("SELECT COUNT(*) AS n FROM access WHERE id = ? AND room = ?", id, key) > 0;
	}

	private withAccess(key: string, members: Members): Set<string> {
		const joined = this.pendingJoins(this.inviteRows(key), members).map((r) => r.joined_by!);
		return new Set([...members.members.map((m) => m.id), ...joined]);
	}

	private grant(id: string, key: string) {
		this.sql.exec("INSERT OR IGNORE INTO access (id, room) VALUES (?, ?)", id, key);
	}

	private addressOf(id: string): string | null {
		return this.sql.exec<{ ip: string }>("SELECT ip FROM devices WHERE id = ?", id).toArray()[0]?.ip ?? null;
	}

	// ---- Live

	/** Only the Worker can reach this, after it checked the signature. */
	override async fetch(request: Request): Promise<Response> {
		const id = request.headers.get("X-Id")!;
		try {
			this.admit({ id, time: Number(request.headers.get("X-Time")), nonce: request.headers.get("X-Nonce")! });
			if (!this.belongs(id)) throw new ApiError("not_allowed");
			if (this.sockets().length >= LIMITS.sockets) throw new ApiError("limit");
			const own = this.ctx.getWebSockets(id).filter((ws) => ws.readyState === WebSocket.OPEN);
			for (const ws of own.slice(0, Math.max(0, own.length - LIMITS.socketsPerDevice + 1))) {
				this.drop(ws, attached(ws).rooms, 4409, "replaced");
			}
		} catch (error) {
			if (!(error instanceof ApiError)) throw error;
			const reply = error.reply();
			return new Response(reply.body, { status: reply.status, headers: { "Content-Type": "application/json" } });
		}
		const { 0: client, 1: server } = new WebSocketPair();
		this.ctx.acceptWebSocket(server, [id]);
		server.serializeAttachment({ id, rooms: [] } satisfies Attachment);
		if ((await this.ctx.storage.getAlarm()) === null) await this.scheduleSweep();
		return new Response(null, { status: 101, webSocket: client });
	}

	override webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
		const { id, rooms: before } = attached(ws);
		const rooms = this.tooMany(ws) ? null : wantedRooms(message);
		if (!rooms) return this.drop(ws, before, 4400, "bad_request");
		const allowed = rooms.filter((key) => this.isMember(id, key));
		ws.serializeAttachment({ id, rooms: allowed } satisfies Attachment);
		// The same answer for a room that does not exist and one that is none of the caller's business.
		for (const key of rooms) if (!allowed.includes(key)) send(ws, JSON.stringify({ kind: "closed", room: key }));
		for (const key of allowed) if (before.includes(key)) this.tellOnline(key, ws);
		for (const key of before) if (!allowed.includes(key)) this.tellOnline(key);
		for (const key of allowed) if (!before.includes(key)) this.tellOnline(key);
	}

	override webSocketClose(ws: WebSocket) {
		this.gone(ws);
	}

	override webSocketError(ws: WebSocket) {
		this.gone(ws);
	}

	/** Closes sockets of PCs that went away without a word. Runs only while somebody is connected. */
	override async alarm() {
		for (const { ws, rooms } of this.sockets()) {
			const last = this.ctx.getWebSocketAutoResponseTimestamp(ws);
			if (last && Date.now() - last.getTime() > LIMITS.silentSeconds * 1000) this.drop(ws, rooms, 4408, "silent");
		}
		this.dropExpired();
		if (this.sockets().length) await this.scheduleSweep();
	}

	/** Once a day: joins that nobody wrote into a list in time. All other changes to a room tidy it at once. */
	private dropExpired() {
		const day = String(Math.floor(seconds() / DAY));
		if (this.meta("swept") === day) return;
		this.setMeta("swept", day);
		const rooms = this.sql
			.exec<{ room: string }>("SELECT DISTINCT room FROM invites WHERE expires <= ?", seconds() - JOIN_AFTER_EXPIRY)
			.toArray();
		for (const { room } of rooms) {
			this.tidy(room);
			this.dismiss(room);
		}
	}

	private scheduleSweep() {
		return this.ctx.storage.setAlarm(Date.now() + LIMITS.sweepSeconds * 1000);
	}

	private tooMany(ws: WebSocket): boolean {
		const now = seconds();
		let entry = this.messages.get(ws);
		if (!entry || now - entry.start >= 60) this.messages.set(ws, (entry = { start: now, count: 0 }));
		return ++entry.count > LIMITS.socketMessagesPerMinute;
	}

	private sockets(): { ws: WebSocket; id: string; rooms: string[] }[] {
		return this.ctx
			.getWebSockets()
			.filter((ws) => ws.readyState === WebSocket.OPEN)
			.map((ws) => ({ ws, ...attached(ws) }));
	}

	/** Sends to every member who listens. Who is a member is looked up at this moment. */
	private tell(key: string, message: object) {
		const text = JSON.stringify(message);
		for (const { ws, id, rooms } of this.sockets()) {
			if (rooms.includes(key) && this.isMember(id, key)) send(ws, text);
		}
	}

	/** To everybody who listens, or to one of them. */
	private tellOnline(key: string, only?: WebSocket) {
		const listening = this.sockets().filter(({ id, rooms }) => rooms.includes(key) && this.isMember(id, key));
		const text = JSON.stringify({ kind: "online", room: key, ids: [...new Set(listening.map((s) => s.id))].sort() });
		for (const { ws } of listening) if (!only || ws === only) send(ws, text);
	}

	/** Takes the room away from every socket whose device is no longer in it. */
	private dismiss(key: string) {
		const gone = this.sockets().filter(({ id, rooms }) => rooms.includes(key) && !this.isMember(id, key));
		for (const { ws, id, rooms } of gone) {
			ws.serializeAttachment({ id, rooms: rooms.filter((r) => r !== key) } satisfies Attachment);
			send(ws, JSON.stringify({ kind: "closed", room: key }));
		}
		if (gone.length) this.tellOnline(key);
	}

	private drop(ws: WebSocket, rooms: string[], code: number, reason: string) {
		ws.serializeAttachment({ id: attached(ws).id, rooms: [] } satisfies Attachment);
		ws.close(code, reason);
		for (const key of rooms) this.tellOnline(key);
	}

	private gone(ws: WebSocket) {
		const { id, rooms } = attached(ws);
		this.sql.exec("UPDATE devices SET seen = ? WHERE id = ?", seconds(), id);
		for (const key of rooms) this.tellOnline(key);
	}

	// ---- Admin

	private adminRooms(id: string): Reply {
		if (!this.admins.includes(id)) throw new ApiError("not_allowed");
		const online = this.sockets();
		const keys = this.sql.exec<{ id: string }>("SELECT id FROM rooms").toArray();
		return ok({
			rooms: keys.map(({ id: key }) => {
				const { room, rules, members } = this.load(key)!;
				return {
					id: key,
					name: rules.name,
					created_by: room.created_by,
					expires: members.expires,
					members: members.members.map((m) => ({ id: m.id, name: m.name, ip: m.ip })),
					joins: this.pendingJoins(this.inviteRows(key), members)
						.map((row) => reopen("join", row.joined!).body as Join)
						.map((j) => ({ id: j.id, name: j.name, ip: j.ip })),
					online: [...new Set(online.filter((s) => s.rooms.includes(key)).map((s) => s.id))],
				};
			}),
		});
	}

	private adminDevices(id: string): Reply {
		if (!this.admins.includes(id)) throw new ApiError("not_allowed");
		const online = new Set(this.sockets().map((s) => s.id));
		const rows = this.sql
			.exec<{ id: string; ip: string; created: number; seen: number; version: string | null }>(
				"SELECT id, ip, created, seen, version FROM devices ORDER BY seen DESC LIMIT 1000",
			)
			.toArray();
		return ok({ devices: rows.map((row) => ({ ...row, online: online.has(row.id) })) });
	}

	// ---- Storage helpers

	private meta(key: string): string | null {
		return this.sql.exec<{ value: string }>("SELECT value FROM meta WHERE key = ?", key).toArray()[0]?.value ?? null;
	}

	private setMeta(key: string, value: string) {
		this.sql.exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value", key, value);
	}

	private count(query: string, ...values: (string | number)[]): number {
		return this.sql.exec<{ n: number }>(query, ...values).one().n;
	}
}

/**
 * The nonces of one device live in its own row, for as long as their time would be accepted. So the memory is bounded by
 * the request limit, and one request costs one written row.
 */
function remember(stored: string, time: number, nonce: string, now: number): string {
	// The Worker checked the time with a clock of its own, hence the spare seconds.
	const recent = (JSON.parse(stored) as [number, string][]).filter(([t]) => t >= now - CLOCK - 60);
	if (recent.some(([, n]) => n === nonce)) throw new ApiError("replay");
	if (recent.length >= LIMITS.perDevice) throw new ApiError("limit");
	return JSON.stringify([...recent, [time, nonce]]);
}

/** The body of `POST /v1/device`: `{version?, invite?: {room, invite, proof}}`. */
function registration(body: unknown): { version: string | null; invite: Introduction | null } {
	const bad = new ApiError("bad_request");
	const fields = (value: unknown, known: string[]): Record<string, unknown> => {
		if (typeof value !== "object" || value === null || Array.isArray(value)) throw bad;
		if (!Object.keys(value).every((k) => known.includes(k))) throw bad;
		return value as Record<string, unknown>;
	};
	const { version, invite } = fields(body, ["version", "invite"]);
	if (version !== undefined && (typeof version !== "string" || !/^[0-9A-Za-z.+-]{1,32}$/.test(version))) throw bad;
	if (invite === undefined) return { version: version ?? null, invite: null };
	const { room, invite: key, proof } = fields(invite, ["room", "invite", "proof"]);
	if (!isHex(room, 32) || !isHex(key, 32) || !isHex(proof, 64)) throw bad;
	return { version: version ?? null, invite: { room, invite: key, proof } };
}

function wantedRooms(message: string | ArrayBuffer): string[] | null {
	if (typeof message !== "string" || message.length > LIMITS.socketMessage) return null;
	try {
		const { rooms } = JSON.parse(message) as { rooms?: unknown };
		if (!Array.isArray(rooms) || rooms.length > LIMITS.roomsPerDevice) return null;
		return rooms.every((r) => isHex(r, 32)) ? [...new Set(rooms as string[])] : null;
	} catch {
		return null;
	}
}

const attached = (ws: WebSocket) => ws.deserializeAttachment() as Attachment;

function send(ws: WebSocket, text: string) {
	try {
		ws.send(text);
	} catch {
		// Closing; webSocketClose follows.
	}
}
