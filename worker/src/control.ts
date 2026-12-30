import { DurableObject } from "cloudflare:workers";
import { deviceMessage, helloMessage, isHex, openHash, restoreMessage, toHex, verify } from "./crypto";
import {
	type Doc,
	type Envelope,
	FORMAT,
	isRelay,
	MAX_MEMBERS,
	type Members,
	open,
	type Registry,
	reopen,
	type Room,
	type Rules,
	sealed,
} from "./docs";
import { ApiError, Refused } from "./errors";
import type { Env } from "./index";
import { CLOCK, Counter, LIMITS } from "./limits";
import { checkInvite, checkMembers, isAdmin, isBanned, JOIN_AFTER_EXPIRY, listed, mayInvite } from "./rooms";

/**
 * All state of the front desk, in one object. Every change is made in one go without waiting for anything in between, so
 * two requests can never both act on the same old state.
 */

interface RoomState {
	room: Room;
	rules: Rules;
	members: Members;
	envelopes: { room: Envelope; rules: Envelope; members: Envelope };
}
type InviteRow = { key: string; expires: number; doc: string; joined_by: string | null; joined: string | null };
/** What a new device shows to be let in. Where `invite` is the room's own id, it has the key of the room. */
type Introduction = { room: string; invite: string; proof: string };
/** Something of which there is so much a day. */
type Share = [key: string, max: number];
/**
 * What stays with a connection while the object sleeps. `at`: sealed, where the device can be reached. `holds`: the room
 * of which it showed the key.
 */
type Attachment = { id: string; since: number; rooms: string[]; at: Record<string, string>; holds?: string };
type Live = Attachment & { ws: WebSocket };
/** A request over the connection, and the fields of its answer. */
type Ask = Record<string, unknown>;
type Answer = Record<string, unknown>;
type Act = (id: string, ask: Ask, ws: WebSocket) => Answer | Promise<Answer>;

const DONE: Answer = {};
const seconds = () => Math.floor(Date.now() / 1000);
const DAY = 86400;

export class Control extends DurableObject<Env> {
	private readonly sql: SqlStorage;
	private readonly failedDevices = new Counter(LIMITS.failedDevicesPerAddressHour, 3600);
	private readonly messages = new WeakMap<WebSocket, { start: number; count: number }>();
	private readonly admins: string[];
	private cachedRegistry: Registry | null | undefined;
	private key: Promise<{ id: string; key: CryptoKey }> | undefined;

	/** What a device can ask for. */
	private readonly acts: Record<string, Act> = {
		rooms: (id, ask, ws) => this.follow(id, ask, ws),
		put: (id, ask, ws) => this.put(id, ask.doc, attached(ws).holds),
		create: (id, ask, ws) => this.createRoom(id, ask, ws),
		invite: (id, ask) => this.showInvite(id, ask),
		join: (id, ask, ws) => this.join(id, ask.doc, ws),
		uninvite: (id, ask) => this.deleteInvite(id, idIn(ask, "room"), idIn(ask, "invite")),
		delete: (id, ask) => this.deleteRoom(id, idIn(ask, "room")),
		restore: (id, ask, ws) => this.restore(id, ask, ws),
		relay: (_, ask, ws) => this.setRelays(ask.at, ws),
		registry: (id) => this.getRegistry(id),
		set_registry: (id, ask) => this.putRegistry(id, ask.doc),
		overview: (id) => this.overview(id),
	};

	constructor(ctx: DurableObjectState, env: Env) {
		super(ctx, env);
		this.sql = ctx.storage.sql;
		this.admins = (env.ADMIN_IDS ?? "").split(",").map((s) => s.trim()).filter((s) => isHex(s, 32));
		this.sql.exec(`
			CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS devices (
				id TEXT PRIMARY KEY, created INTEGER NOT NULL, seen INTEGER NOT NULL,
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

	// ---- The key of this front desk

	/** Made at the first start, and kept in this object only. */
	private self() {
		return (this.key ??= this.ctx.blockConcurrencyWhile(async () => {
			const algorithm = { name: "Ed25519" };
			const stored = await this.ctx.storage.get<{ id: string; pkcs8: ArrayBuffer }>("key");
			if (stored) return { id: stored.id, key: await crypto.subtle.importKey("pkcs8", stored.pkcs8, algorithm, false, ["sign"]) };
			const pair = (await crypto.subtle.generateKey(algorithm, true, ["sign", "verify"])) as CryptoKeyPair;
			const id = toHex((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
			await this.ctx.storage.put("key", { id, pkcs8: await crypto.subtle.exportKey("pkcs8", pair.privateKey) });
			return { id, key: pair.privateKey };
		}));
	}

	async deskKey(): Promise<string> {
		return (await this.self()).id;
	}

	private async hello(id: string, nonce: string) {
		const { id: desk, key } = await this.self();
		const sig = toHex(await crypto.subtle.sign({ name: "Ed25519" }, key, helloMessage(id, nonce)));
		const relay = this.env.RELAY_URL && isRelay(this.env.RELAY_URL) ? this.env.RELAY_URL : null;
		const owner = this.admins.includes(id);
		return JSON.stringify({ kind: "hello", format: FORMAT, desk, sig, relay, create: this.mayCreate(id), owner });
	}

	// ---- Devices

	/** Known device, not blocked, request not seen before, and not too many of them. */
	private admit({ id, time, nonce }: Visit) {
		const row = this.sql.exec<{ nonces: string }>("SELECT nonces FROM devices WHERE id = ?", id).toArray()[0];
		if (!row || isBanned(this.registry(), id)) throw new ApiError("not_allowed");
		const now = seconds();
		this.sql.exec("UPDATE devices SET seen = ?, nonces = ? WHERE id = ?", now, remember(row.nonces, time, nonce, now), id);
	}

	/** Lets a device in that this front desk knows, or that has an invite. */
	private async enter(visit: Visit) {
		const { id, address, invite } = visit;
		if (this.isKnown(id)) return this.admit(visit);
		if (this.admins.includes(id)) return this.register(visit, []);
		// Counted before anything is waited for, so that many attempts at once do not slip through.
		if (!this.failedDevices.take(address, seconds())) throw new ApiError("limit");
		const proven = !!invite && (await verify(invite.invite, invite.proof, deviceMessage(id)));
		if (this.isKnown(id)) {
			this.failedDevices.giveBack(address);
			return this.admit(visit);
		}
		// One answer for every reason, and nothing is written.
		const shares = proven ? this.sharesOf(invite) : null;
		if (!shares) throw new ApiError("not_allowed");
		this.failedDevices.giveBack(address);
		this.register(visit, shares);
	}

	private register({ id, time, nonce, invite }: Visit, shares: Share[]) {
		if (isBanned(this.registry(), id)) throw new ApiError("not_allowed");
		const now = seconds();
		this.ctx.storage.transactionSync(() => {
			this.takeShares([["devices", LIMITS.devicesPerDay], ...shares], now);
			const total = Number(this.meta("devices") ?? 0) + 1;
			if (total > LIMITS.devices) throw new ApiError("limit");
			this.setMeta("devices", String(total));
			this.sql.exec(
				"INSERT INTO devices (id, created, seen, nonces) VALUES (?, ?, ?, ?)",
				id, now, now, remember("[]", time, nonce, now),
			);
			if (invite) {
				this.sql.exec("UPDATE invites SET devices = devices + 1 WHERE room = ? AND key = ?", invite.room, invite.invite);
			}
		});
	}

	/**
	 * If this invite is stored here, open and valid now, and has not registered too many devices: whose daily shares a new
	 * device takes from. Only reads.
	 */
	private sharesOf({ room, invite }: Introduction): Share[] | null {
		if (room === invite) {
			const made = this.sql.exec<{ made_by: string }>("SELECT made_by FROM rooms WHERE id = ?", room).toArray()[0];
			return made ? [[`into ${room}`, LIMITS.devicesPerRoomDay], [`made by ${made.made_by}`, LIMITS.devicesPerCreatorDay]] : null;
		}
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

	// ---- Registry

	private getRegistry(id: string): Answer {
		this.mustOwn(id);
		const stored = this.meta("registry");
		return { doc: stored && JSON.parse(stored) };
	}

	private mustOwn(id: string) {
		if (!this.admins.includes(id)) throw new ApiError("not_allowed");
	}

	private mayCreate = (id: string) => !!this.registry()?.creators.includes(id) && !isBanned(this.registry(), id);

	private async putRegistry(id: string, value: unknown): Promise<Answer> {
		this.mustOwn(id);
		const doc = await open("registry", value);
		if (!isHex(this.env.ALAN_KEY, 32) || doc.by !== this.env.ALAN_KEY) throw new ApiError("not_allowed");

		const stored = this.meta("registry");
		if (stored && doc.body.version <= reopen("registry", stored).body.version) {
			if (stored === JSON.stringify(doc.envelope)) return DONE;
			throw new ApiError("conflict", { current: JSON.parse(stored) });
		}
		if (doc.body.version > seconds()) throw new Refused("future_version");
		const could = this.sockets().map(({ ws, id }) => ({ ws, id, create: this.mayCreate(id) }));
		this.setMeta("registry", JSON.stringify(doc.envelope));
		this.cachedRegistry = doc.body;
		// Whoever a banned device had invited loses the room as well, until an admin has listed them.
		for (const { id } of this.sql.exec<{ id: string }>("SELECT id FROM rooms").toArray()) {
			this.tidy(id);
			this.dismiss(id);
		}
		for (const { ws, id, create } of could) {
			if (isBanned(doc.body, id)) this.drop(ws, 4403, "not_allowed");
			else if (this.mayCreate(id) !== create) send(ws, JSON.stringify({ kind: "rights", create: !create }));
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

	// ---- Rooms

	private async createRoom(id: string, ask: Ask, ws: WebSocket): Promise<Answer> {
		if (!this.mayCreate(id)) throw new ApiError("not_allowed");
		const room = await open("room", ask.room);
		const rules = await open("rules", ask.rules);
		const members = await open("members", ask.members);

		const key = room.body.room;
		if (!this.mayCreate(id) || room.body.created_by !== id) throw new ApiError("not_allowed");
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
		this.ctx.storage.transactionSync(() => {
			this.takeShares([[`rooms of ${id}`, LIMITS.roomsPerCreatorDay]], seconds());
			this.sql.exec(
				"INSERT INTO rooms (id, made_by, created_by, room, rules, members) VALUES (?, ?, ?, ?, ?, ?)",
				key, id, id, JSON.stringify(room.envelope), JSON.stringify(rules.envelope), JSON.stringify(members.envelope),
			);
			this.tidy(key, new Set());
		});
		this.alsoFollow(ws, key);
		return DONE;
	}

	private async put(id: string, value: unknown, holds?: string): Promise<Answer> {
		const type = (value as Envelope | undefined)?.type;
		if (type === "room" || type === "rules") return this.putRules(id, await open(type, value), holds);
		if (type === "members") return this.putMembers(id, await open(type, value), holds);
		if (type === "invite") return this.postInvite(id, await open(type, value));
		throw new ApiError("bad_request");
	}

	/** The rules, or the document that names the creator's device. Both are signed by the room key. */
	private putRules(id: string, next: Doc<"room" | "rules">, holds?: string): Answer {
		const key = next.body.room;
		const part = next.envelope.type as "room" | "rules";
		const state = this.member(id, key, holds);
		if (this.sameOrConflict(next, state[part].version, state.envelopes[part])) return DONE;
		if (next.body.version > seconds()) throw new Refused("future_version");
		if ("created_by" in next.body && next.body.created_by !== state.room.created_by) {
			this.checkNewCreator(next.body.created_by, state.members);
		}
		this.sql.exec(`UPDATE rooms SET ${part} = ? WHERE id = ?`, JSON.stringify(next.envelope), key);
		if ("created_by" in next.body) this.sql.exec("UPDATE rooms SET created_by = ? WHERE id = ?", next.body.created_by, key);
		this.tidy(key);
		this.dismiss(key);
		this.tell(key, { kind: "doc", room: key, doc: next.envelope });
		return DONE;
	}

	/** The place of a creator goes only to somebody who could have made the room. */
	private checkNewCreator(id: string, members: Members) {
		if (!listed(members, id) || !this.mayCreate(id)) {
			throw new ApiError("not_allowed");
		}
		const rooms = this.count("SELECT COUNT(*) AS n FROM rooms WHERE made_by = ?1 OR created_by = ?1", id);
		if (rooms >= LIMITS.roomsPerCreator) throw new ApiError("limit");
	}

	private putMembers(id: string, next: Doc<"members">, holds?: string): Answer {
		const key = next.body.room;
		const state = this.member(id, key, holds);
		if (this.sameOrConflict(next, state.members.version, state.envelopes.members)) return DONE;
		// Made under rules that are not here yet: the caller has to send them first. The other way round, it has to
		// make the list again under the rules that the current one knows.
		if (next.body.rules > state.rules.version) throw new ApiError("conflict", { current: state.envelopes.rules });
		if (next.body.rules < state.members.rules) throw new ApiError("conflict", { current: state.envelopes.members });
		checkMembers(next, state.members, state.room, state.rules, this.registry(), seconds());
		this.checkDevices(next.body, state.members);

		this.ctx.storage.transactionSync(() => {
			const before = this.withAccess(key, state.members);
			this.sql.exec("UPDATE rooms SET members = ? WHERE id = ?", JSON.stringify(next.envelope), key);
			this.tidy(key, before);
		});
		this.dismiss(key);
		this.tell(key, { kind: "doc", room: key, doc: next.envelope });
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
	 * New entries must be devices that registered here. The answer names those that did not, so that an admin's app can
	 * make the list without them.
	 */
	private checkDevices(next: Members, old: Members | null) {
		const known = new Set(old?.members.map((m) => m.id));
		const wrong = next.members.filter(({ id }) => !known.has(id) && !this.isKnown(id));
		if (wrong.length) throw new ApiError("bad_request", { ids: wrong.map((m) => m.id) });
	}

	private deleteRoom(id: string, key: string): Answer {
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
		const { envelopes, members, room, rules } = this.load(key)!;
		const now = seconds();
		const rows = this.inviteRows(key).filter((row) => row.joined || row.expires > now);
		const pending = this.pendingJoins(rows, members);
		const joined = new Map(pending.map((row) => [row.key, row.joined_by]));
		return {
			versions: { room: room.version, rules: rules.version, members: members.version },
			envelopes,
			open: [...rows.map((row) => row.doc), ...pending.map((row) => row.joined!)].map((doc) => JSON.parse(doc) as Envelope),
			invites: rows.map((row): [string, string | null] => [row.key, joined.get(row.key) ?? null]),
		};
	}

	private allOf(key: string): Envelope[] {
		const { envelopes, open } = this.view(key);
		return [envelopes.room, envelopes.rules, envelopes.members, ...open];
	}

	/** For whoever has the key of a room, as after a loss of the device that made it: all documents, and the way back in. */
	private async restore(id: string, ask: Ask, ws: WebSocket): Promise<Answer> {
		const key = idIn(ask, "room");
		if (!isHex(ask.proof, 64) || !(await verify(key, ask.proof, restoreMessage(id)))) throw new ApiError("not_allowed");
		if (!this.load(key)) throw new ApiError("not_found");
		ws.serializeAttachment({ ...attached(ws), holds: key } satisfies Attachment);
		return { docs: this.allOf(key) };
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

	/** The room as it is now, if the caller still belongs to it or has its key. */
	private member(id: string, key: string, holds?: string): RoomState {
		const state = holds === key || this.isMember(id, key) ? this.load(key) : null;
		if (!state) throw new ApiError("not_found");
		return state;
	}

	// ---- Invites and joins

	private postInvite(id: string, invite: Doc<"invite">): Answer {
		const key = invite.body.room;
		const { rules, members } = this.member(id, key);
		checkInvite(invite, rules, members, this.registry(), seconds());

		const stored = JSON.stringify(invite.envelope);
		const rows = this.inviteRows(key);
		const same = rows.find((row) => row.key === invite.body.invite);
		if (same) {
			if (JSON.parse(same.doc).payload === invite.envelope.payload) return DONE;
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
		this.tell(key, { kind: "doc", room: key, doc: invite.envelope });
		return DONE;
	}

	private deleteInvite(id: string, key: string, invite: string): Answer {
		const { room, rules, members } = this.member(id, key);
		if (room.created_by !== id && !mayInvite(id, rules, members, this.registry())) throw new ApiError("not_allowed");
		// A used one stays until the newcomer is in the list, or the newcomer would lose the room.
		const gone = this.sql.exec("DELETE FROM invites WHERE room = ? AND key = ? AND joined IS NULL", key, invite);
		if (!gone.rowsWritten) {
			throw new ApiError(this.inviteRows(key).some((row) => row.key === invite) ? "used" : "not_found");
		}
		return DONE;
	}

	/** For whoever has the key of an invite: what is locked for it. */
	private async showInvite(id: string, ask: Ask): Promise<Answer> {
		const [key, invite] = [idIn(ask, "room"), idIn(ask, "invite")];
		if (!isHex(ask.proof, 64) || !(await verify(invite, ask.proof, deviceMessage(id)))) throw new ApiError("not_allowed");
		const row = this.inviteRow(key, invite);
		if (row && (!row.joined || row.joined_by === id)) return { doc: JSON.parse(row.doc) };
		// Somebody who is in already needs none.
		if (this.isMember(id, key)) return { docs: this.allOf(key) };
		const state = this.load(key);
		if (!state) throw new ApiError("not_found");
		throw new ApiError(row || state.members.closed_invites.includes(invite) ? "used" : "not_found");
	}

	private async join(id: string, value: unknown, ws: WebSocket): Promise<Answer> {
		const join = await open("join", value);
		if (join.body.id !== id) throw new ApiError("not_allowed");

		const key = join.body.room;
		if (this.isMember(id, key)) {
			this.alsoFollow(ws, key);
			return { docs: this.allOf(key) };
		}
		// The caller may be a stranger here: a few rows, and no more unless the invite is one of this room.
		const row = this.inviteRow(key, join.body.invite);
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
		this.tell(key, { kind: "doc", room: key, doc: join.envelope });
		this.alsoFollow(ws, key);
		return { docs: this.allOf(key) };
	}

	private inviteRow(key: string, invite: string): InviteRow | undefined {
		return this.sql
			.exec<InviteRow>("SELECT key, expires, doc, joined_by, joined FROM invites WHERE room = ? AND key = ?", key, invite)
			.toArray()[0];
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

	private isKnown(id: string): boolean {
		return this.count("SELECT COUNT(*) AS n FROM devices WHERE id = ?", id) > 0;
	}

	// ---- Live

	/** Only the Worker can reach this, after it checked the signature. */
	override async fetch(request: Request): Promise<Response> {
		const { headers } = request;
		const id = headers.get("X-Id")!;
		const nonce = headers.get("X-Nonce")!;
		let hello: string;
		try {
			const invite = introduction(headers.get("X-Invite")!);
			await this.enter({ id, time: Number(headers.get("X-Time")), nonce, address: headers.get("X-Address")!, invite });
			hello = await this.hello(id, nonce);
			if ((await this.ctx.storage.getAlarm()) === null) await this.scheduleSweep();
			if (this.sockets().length >= LIMITS.sockets) throw new ApiError("limit");
		} catch (error) {
			if (error instanceof ApiError) return error.response();
			throw error;
		}
		const own = this.ctx.getWebSockets(id).filter((ws) => ws.readyState === WebSocket.OPEN);
		for (const ws of own.slice(0, Math.max(0, own.length - LIMITS.socketsPerDevice + 1))) this.drop(ws, 4409, "replaced");
		const { 0: client, 1: server } = new WebSocketPair();
		this.ctx.acceptWebSocket(server, [id]);
		server.serializeAttachment({ id, since: seconds(), rooms: [], at: {} } satisfies Attachment);
		send(server, hello);
		return new Response(null, { status: 101, webSocket: client });
	}

	override async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
		const ask = this.tooMany(ws) ? null : question(message);
		if (!ask) return this.drop(ws, 4400, "bad_request");
		const { id } = attached(ws);
		if (isBanned(this.registry(), id)) return this.drop(ws, 4403, "not_allowed");
		const { n } = ask;
		const act = Object.hasOwn(this.acts, String(ask.do)) ? this.acts[String(ask.do)] : null;
		let answer: object;
		try {
			if (!act) throw new ApiError("bad_request");
			answer = { n, ok: true, ...(await act(id, ask, ws)) };
		} catch (error) {
			const known = error instanceof ApiError ? error : new ApiError("limit");
			answer = { n, ok: false, ...known.body() };
		}
		send(ws, JSON.stringify(answer));
	}

	/** Sets the rooms that a connection hears of, and answers with what is newer than what the device has. */
	private async follow(id: string, ask: Ask, ws: WebSocket): Promise<Answer> {
		const have = haves(ask.have);
		if (typeof ask.version === "string" && /^[0-9A-Za-z.+-]{1,32}$/.test(ask.version)) {
			this.sql.exec("UPDATE devices SET version = ? WHERE id = ? AND version IS NOT ?", ask.version, id, ask.version);
		}
		const views = new Map([...have.keys()].filter((key) => this.isMember(id, key)).map((key) => [key, this.view(key)]));
		// From here on, nothing that changes is missed.
		this.listen(ws, [...views.keys()]);
		const rooms: Record<string, unknown> = {};
		for (const [key, known] of have) {
			const view = views.get(key);
			if (!view) {
				rooms[key] = null;
				continue;
			}
			const open = (await openHash(view.invites)) !== known.open;
			const newer = (["room", "rules", "members"] as const).filter((part) => view.versions[part] > known[part]);
			rooms[key] = { docs: [...newer.map((part) => view.envelopes[part]), ...(open ? view.open : [])], open };
		}
		return { rooms };
	}

	private alsoFollow(ws: WebSocket, key: string) {
		const { rooms } = attached(ws);
		if (!rooms.includes(key)) this.listen(ws, [...rooms, key]);
	}

	private listen(ws: WebSocket, rooms: string[]) {
		// It may have been closed while its request waited.
		if (ws.readyState !== WebSocket.OPEN) return;
		const { rooms: before, at, ...rest } = attached(ws);
		const kept = Object.fromEntries(Object.entries(at).filter(([key]) => rooms.includes(key)));
		ws.serializeAttachment({ ...rest, rooms, at: kept } satisfies Attachment);
		for (const key of rooms) this.tellOnline(key, before.includes(key) ? ws : undefined);
		for (const key of before) if (!rooms.includes(key)) this.tellOnline(key);
	}

	/** Where this device can be reached, for each room on its own: only its members can read it. */
	private setRelays(value: unknown, ws: WebSocket): Answer {
		const given = Object.entries(typeof value === "object" && value !== null ? value : {});
		const all = attached(ws);
		const at: Record<string, string> = {};
		let size = 0;
		for (const [key, text] of given) {
			if (typeof text !== "string") throw new ApiError("bad_request");
			if (!all.rooms.includes(key)) continue;
			sealed("relay", text, seconds() + CLOCK);
			if ((size += key.length + text.length) > LIMITS.relays) throw new ApiError("limit");
			at[key] = text;
		}
		ws.serializeAttachment({ ...all, at } satisfies Attachment);
		for (const key of all.rooms) if (at[key] !== all.at[key]) this.tellOnline(key);
		return DONE;
	}

	override webSocketClose(ws: WebSocket) {
		this.gone(ws);
	}

	override webSocketError(ws: WebSocket) {
		this.gone(ws);
	}

	/** Closes sockets of PCs that went away without a word. Runs only while somebody is connected. */
	override async alarm() {
		for (const { ws, since } of this.sockets()) {
			const last = this.ctx.getWebSocketAutoResponseTimestamp(ws)?.getTime() ?? since * 1000;
			if (Date.now() - last > LIMITS.silentSeconds * 1000) this.drop(ws, 4408, "silent");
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

	private sockets(): Live[] {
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

	/** Who is connected, to everybody who listens, or to one of them. */
	private tellOnline(key: string, only?: WebSocket) {
		const listening = this.sockets().filter(({ id, rooms }) => rooms.includes(key) && this.isMember(id, key));
		const at: Record<string, string | null> = {};
		for (const { id, at: relays } of listening) at[id] = relays[key] ?? at[id] ?? null;
		const text = JSON.stringify({ kind: "online", room: key, at });
		for (const { ws } of listening) if (!only || ws === only) send(ws, text);
	}

	/** Takes the room away from every socket whose device is no longer in it. */
	private dismiss(key: string) {
		const gone = this.sockets().filter(({ id, rooms }) => rooms.includes(key) && !this.isMember(id, key));
		for (const { ws, rooms, at: { [key]: _, ...at }, ...rest } of gone) {
			ws.serializeAttachment({ ...rest, rooms: rooms.filter((r) => r !== key), at } satisfies Attachment);
			send(ws, JSON.stringify({ kind: "closed", room: key }));
		}
		if (gone.length) this.tellOnline(key);
	}

	private drop(ws: WebSocket, code: number, reason: string) {
		const { rooms, ...rest } = attached(ws);
		ws.serializeAttachment({ ...rest, rooms: [], at: {} } satisfies Attachment);
		ws.close(code, reason);
		for (const key of rooms) this.tellOnline(key);
	}

	private gone(ws: WebSocket) {
		const { id, rooms } = attached(ws);
		this.sql.exec("UPDATE devices SET seen = ? WHERE id = ?", seconds(), id);
		for (const key of rooms) this.tellOnline(key);
	}

	// ---- For the owner

	private overview(id: string): Answer {
		this.mustOwn(id);
		const live = this.sockets();
		const online = new Set(live.map((s) => s.id));
		const devices = this.sql
			.exec<{ id: string; created: number; seen: number; version: string | null }>(
				"SELECT id, created, seen, version FROM devices ORDER BY seen DESC LIMIT 1000",
			)
			.toArray();
		const keys = this.sql.exec<{ id: string }>("SELECT id FROM rooms").toArray();
		return {
			devices: devices.map((row) => ({ ...row, online: online.has(row.id) })),
			rooms: keys.map(({ id: key }) => {
				const { room, members } = this.load(key)!;
				return {
					id: key,
					created_by: room.created_by,
					expires: members.expires,
					members: members.members.map((m) => m.id),
					joins: this.pendingJoins(this.inviteRows(key), members).map((row) => row.joined_by),
					online: [...new Set(live.filter((s) => s.rooms.includes(key)).map((s) => s.id))],
				};
			}),
		};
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

interface Visit {
	id: string;
	time: number;
	nonce: string;
	/** Of the internet, only to be counted. */
	address: string;
	invite: Introduction | null;
}

/** From the header `Alan-Invite`. */
function introduction(text: string): Introduction | null {
	if (!text) return null;
	const [room, invite, proof, ...more] = text.split(".");
	if (more.length || !isHex(room, 32) || !isHex(invite, 32) || !isHex(proof, 64)) throw new ApiError("bad_request");
	return { room, invite, proof };
}

function question(message: string | ArrayBuffer): Ask | null {
	if (typeof message !== "string" || message.length > LIMITS.socketMessage) return null;
	try {
		const ask = JSON.parse(message) as Ask | null;
		return typeof ask === "object" && Number.isSafeInteger(ask?.n) ? ask : null;
	} catch {
		return null;
	}
}

function idIn(ask: Ask, field: string): string {
	const value = ask[field];
	if (!isHex(value, 32)) throw new ApiError("bad_request");
	return value;
}

type Have = { room: number; rules: number; members: number; open: unknown };
function haves(value: unknown): Map<string, Have> {
	const all = Object.entries(typeof value === "object" && value !== null ? (value as Record<string, Have>) : {});
	const good = ([key, have]: [string, Have]) =>
		isHex(key, 32) && [have?.room, have?.rules, have?.members].every((v) => Number.isSafeInteger(v));
	if (all.length > LIMITS.roomsPerDevice || !all.every(good)) throw new ApiError("bad_request");
	return new Map(all);
}

const attached = (ws: WebSocket) => ws.deserializeAttachment() as Attachment;

function send(ws: WebSocket, text: string) {
	try {
		ws.send(text);
	} catch {
		// Closing; webSocketClose follows.
	}
}
