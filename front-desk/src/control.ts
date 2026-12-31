import { DurableObject } from "cloudflare:workers";
import {
	deviceMessage,
	helloMessage,
	isHex,
	newOwnerMessage,
	openHash,
	ownerMessage,
	passMessage,
	restoreMessage,
	setupMessage,
	toHex,
	verify,
} from "./crypto";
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
import { ApiError, Refused, unexpected } from "./errors";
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
type PassRow = { id: string; uses: number; used: number; expires: number; makes: number; closed: number };
/** What a device shows. Where `invite` is the room's own id, it has the key of the room. */
type Introduction =
	| { kind: "invite"; room: string; invite: string; proof: string }
	| { kind: "pass"; pass: string; proof: string }
	| { kind: "setup"; proof: string }
	| { kind: "owner"; proof: string };
/** What becomes of a new device: whose daily shares it takes from, and what is counted besides. */
type Entry = { shares: Share[]; note?: () => void };
/** Something of which there is so much a day. */
type Share = [key: string, max: number];
/**
 * What stays with a connection while the object sleeps. `at`: sealed, where the device can be reached. `holds`: the room
 * of which it showed the key. `as`: it showed the owner key, or the setup key, with which it can do nothing but `setup`.
 */
type Attachment = {
	id: string;
	since: number;
	rooms: string[];
	at: Record<string, string>;
	holds?: string;
	as?: "setup" | "owner";
};
type Live = Attachment & { ws: WebSocket };
/** A request over the connection, and the fields of its answer. */
type Ask = Record<string, unknown>;
type Answer = Record<string, unknown>;
type Act = (id: string, ask: Ask, ws: WebSocket) => Answer | Promise<Answer>;

const DONE: Answer = {};
const seconds = () => Math.floor(Date.now() / 1000);
const DAY = 86400;
/** How long a pass is remembered after its end. */
const PASS_KEPT = 30 * DAY;

export class Control extends DurableObject<Env> {
	private readonly sql: SqlStorage;
	private readonly failedDevices = new Counter(LIMITS.failedDevicesPerAddressHour, 3600);
	private readonly messages = new WeakMap<WebSocket, { start: number; count: number }>();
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
		setup: (id, ask, ws) => this.setUp(id, ask, ws),
		use_pass: (id, ask) => this.usePass(id, ask),
		registry: (id, _, ws) => this.getRegistry(id, ws),
		set_registry: (id, ask, ws) => this.putRegistry(id, ask.doc, ws),
		set_pass: (id, ask, ws) => this.setPass(id, ask.doc, ws),
		close_pass: (id, ask, ws) => this.closePass(id, idIn(ask, "pass"), ws),
		passes: (id, _, ws) => this.listPasses(id, ws),
		overview: (id, _, ws) => this.overview(id, ws),
	};

	constructor(ctx: DurableObjectState, env: Env) {
		super(ctx, env);
		this.sql = ctx.storage.sql;
		this.dropFirstTables();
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
			CREATE TABLE IF NOT EXISTS passes (
				id TEXT PRIMARY KEY, uses INTEGER NOT NULL, expires INTEGER NOT NULL, makes INTEGER NOT NULL,
				closed INTEGER NOT NULL DEFAULT 0
			) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS users (pass TEXT, id TEXT, PRIMARY KEY (pass, id)) WITHOUT ROWID;
			CREATE TABLE IF NOT EXISTS makers (id TEXT PRIMARY KEY) WITHOUT ROWID;
		`);
		ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
	}

	/**
	 * While Cloudflare replaces the first Alan's program, that one can still open this new object and leave its own empty
	 * tables here. They have other columns.
	 */
	private dropFirstTables() {
		const columns = this.sql.exec<{ name: string }>("PRAGMA table_info(devices)").toArray();
		if (!columns.some(({ name }) => name === "ip") || this.count("SELECT COUNT(*) AS n FROM devices")) return;
		for (const table of ["devices", "rooms", "shares", "closed", "access", "invites"]) this.sql.exec(`DROP TABLE IF EXISTS ${table}`);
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

	private async deskKey(): Promise<string> {
		return (await this.self()).id;
	}

	/** For everybody. `setup` is the public key of the setup link that works here now, so that the script knows when it does. */
	async about(): Promise<{ desk: string; owned: boolean; setup?: string }> {
		const [desk, owned, setup] = [await this.deskKey(), !!this.meta("owner"), this.env.SETUP?.split(".")[0]];
		return { desk, owned, ...(!owned && isHex(setup, 32) && { setup }) };
	}

	private async hello(id: string, nonce: string) {
		const { id: desk, key } = await this.self();
		const sig = toHex(await crypto.subtle.sign({ name: "Ed25519" }, key, helloMessage(id, nonce)));
		const relay = this.env.RELAY_URL && isRelay(this.env.RELAY_URL) ? this.env.RELAY_URL : null;
		return JSON.stringify({ kind: "hello", format: FORMAT, desk, sig, relay, ...this.rights(id) });
	}

	// ---- Devices

	/** Known device, not blocked, request not seen before, and not too many of them. */
	private admit({ id, time, nonce }: Visit) {
		const row = this.sql.exec<{ nonces: string }>("SELECT nonces FROM devices WHERE id = ?", id).toArray()[0];
		if (!row || isBanned(this.registry(), id)) throw new ApiError("not_allowed");
		const now = seconds();
		this.sql.exec("UPDATE devices SET seen = ?, nonces = ? WHERE id = ?", now, remember(row.nonces, time, nonce, now), id);
	}

	/** Lets a device in that this front desk knows, or that shows what lets it in. Answers with what it may do besides. */
	private async enter(visit: Visit): Promise<Attachment["as"]> {
		const { id, address, shown } = visit;
		if (!this.meta("owner")) {
			if (!this.failedDevices.take(address, seconds())) throw new ApiError("limit");
			if (shown?.kind !== "setup" || !(await this.showsSetup(setupMessage(await this.deskKey(), id), shown.proof))) {
				throw new ApiError("not_allowed");
			}
			this.failedDevices.giveBack(address);
			return "setup";
		}
		if (this.isKnown(id) && shown?.kind !== "owner") return void this.admit(visit);
		// Counted before anything is waited for, so that many attempts at once do not slip through.
		if (!this.failedDevices.take(address, seconds())) throw new ApiError("limit");
		const entry = await this.entry(id, shown);
		const known = this.isKnown(id);
		// One answer for every reason, and nothing is written.
		if (!entry && !(known && shown?.kind !== "owner")) throw new ApiError("not_allowed");
		this.failedDevices.giveBack(address);
		if (known) this.admit(visit);
		else this.register(visit, entry!);
		return shown?.kind === "owner" ? "owner" : undefined;
	}

	/** What the device shows, if it lets a new one in now. The signature is checked first, whatever it is for. */
	private async entry(id: string, shown: Introduction | null): Promise<Entry | null> {
		if (!shown || shown.kind === "setup") return null;
		const desk = await this.deskKey();
		if (shown.kind === "owner") {
			return (await verify(this.meta("owner")!, shown.proof, ownerMessage(desk, id))) ? { shares: [] } : null;
		}
		if (shown.kind === "pass") {
			const proven = await verify(shown.pass, shown.proof, passMessage(desk, id));
			const pass = this.openPass(shown.pass, id);
			return proven && pass ? { shares: [], note: () => this.noteUse(this.openPass(pass.id, id), id) } : null;
		}
		const { room, invite, proof } = shown;
		const shares = (await verify(invite, proof, deviceMessage(id))) ? this.sharesOf(room, invite) : null;
		if (!shares) return null;
		// Who has the key of a room was let in once, and has only lost the device.
		if (room !== invite && this.registry()?.invites_let_in === false) throw new ApiError("pass_needed");
		const note = () => {
			if (room !== invite && !this.sharesOf(room, invite)) throw new ApiError("not_allowed");
			this.sql.exec("UPDATE invites SET devices = devices + 1 WHERE room = ? AND key = ?", room, invite);
		};
		return { shares, note };
	}

	private register({ id, time, nonce }: Pick<Visit, "id" | "time" | "nonce">, { shares, note }: Entry) {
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
			note?.();
		});
	}

	/**
	 * If this invite is stored here, open and valid now, and has not registered too many devices: whose daily shares a new
	 * device takes from. Only reads.
	 */
	private sharesOf(room: string, invite: string): Share[] | null {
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

	// ---- The owner

	/** Whether `message` was signed with the key of the setup link, while that is good. */
	private async showsSetup(message: Uint8Array<ArrayBuffer>, proof: unknown): Promise<boolean> {
		const [key, end, ...more] = (this.env.SETUP ?? "").split(".");
		const left = Number(end) - seconds();
		// One that is good for longer than an hour was not made by the script.
		const good = !more.length && /^\d{1,12}$/.test(end ?? "") && left > 0 && left <= 3600 + CLOCK;
		return good && isHex(key, 32) && isHex(proof, 64) && (await verify(key, proof, message));
	}

	/** Once: who has the setup link makes a key the owner's, and hands in the first registry. */
	private async setUp(id: string, ask: Ask, ws: WebSocket): Promise<Answer> {
		const owner = idIn(ask, "owner");
		if (attached(ws).as !== "setup") throw new ApiError("not_allowed");
		const doc = await open("registry", ask.registry);
		const good = await this.showsSetup(newOwnerMessage(await this.deskKey(), owner), ask.proof);
		if (!good || doc.by !== owner || !doc.body.owners.includes(id) || isBanned(doc.body, id)) throw new ApiError("not_allowed");
		if (doc.body.version > seconds()) throw new Refused("future_version");
		// Nothing is waited for from here on, so the second of two is too late.
		if (this.meta("owner")) throw new ApiError("not_allowed");
		this.ctx.storage.transactionSync(() => {
			this.setMeta("owner", owner);
			this.setMeta("registry", JSON.stringify(doc.envelope));
			this.cachedRegistry = doc.body;
			if (!this.isKnown(id)) this.register({ id, time: 0, nonce: "" }, { shares: [] });
		});
		const { as: _, ...rest } = attached(ws);
		ws.serializeAttachment(rest satisfies Attachment);
		for (const other of this.sockets()) if (other.as === "setup") this.drop(other.ws, 4403, "not_allowed");
		return this.rights(id);
	}

	private isOwner = (id: string) => !!this.registry()?.owners.includes(id) && !isBanned(this.registry(), id);

	private mustOwn(id: string, ws: WebSocket) {
		if (attached(ws).as !== "owner" && !this.isOwner(id)) throw new ApiError("not_allowed");
	}

	private mayCreate(id: string): boolean {
		const registry = this.registry();
		if (!registry || isBanned(registry, id)) return false;
		if (registry.owners.includes(id) || registry.creators.includes(id)) return true;
		return !registry.no_creators.includes(id) && this.count("SELECT COUNT(*) AS n FROM makers WHERE id = ?", id) > 0;
	}

	/** What a device is told of itself, and of whether its invites are enough for somebody new. */
	private rights = (id: string) => ({
		create: this.mayCreate(id),
		owner: this.isOwner(id),
		invites_let_in: this.registry()?.invites_let_in !== false,
	});

	// ---- Passes

	private pass(key: string): PassRow | undefined {
		return this.sql
			.exec<PassRow>("SELECT *, (SELECT COUNT(*) FROM users WHERE pass = passes.id) AS used FROM passes WHERE id = ?", key)
			.toArray()[0];
	}

	/** The pass if it is good for this device now: always once it was counted, else while uses are left. */
	private openPass(key: string, id: string): PassRow | null {
		const pass = this.pass(key);
		if (!pass || pass.closed || pass.expires <= seconds()) return null;
		return pass.used < pass.uses || this.count("SELECT COUNT(*) AS n FROM users WHERE pass = ? AND id = ?", key, id) ? pass : null;
	}

	/** Call it in a transaction, with the pass as `openPass` gives it at that moment: others may have used it up meanwhile. */
	private noteUse(pass: PassRow | null, id: string) {
		if (!pass) throw new ApiError("not_allowed");
		this.sql.exec("INSERT OR IGNORE INTO users (pass, id) VALUES (?, ?)", pass.id, id);
		if (pass.makes) this.sql.exec("INSERT OR IGNORE INTO makers (id) VALUES (?)", id);
	}

	/** For a device that is known already. The pass counts it only if it may create rooms from now on. */
	private async usePass(id: string, ask: Ask): Promise<Answer> {
		const key = idIn(ask, "pass");
		const proven = isHex(ask.proof, 64) && (await verify(key, ask.proof, passMessage(await this.deskKey(), id)));
		const pass = this.openPass(key, id);
		if (!proven || !pass) throw new ApiError("not_allowed");
		const gains = pass.makes && !this.mayCreate(id) && !this.registry()?.no_creators.includes(id);
		if (gains) {
			this.ctx.storage.transactionSync(() => this.noteUse(pass, id));
			for (const { ws, id: other } of this.sockets()) if (other === id) this.tellRights(ws, id);
		}
		return DONE;
	}

	private async setPass(id: string, value: unknown, ws: WebSocket): Promise<Answer> {
		this.mustOwn(id, ws);
		const { by, body } = await open("pass", value);
		if (by !== this.meta("owner")) throw new ApiError("not_allowed");
		const now = seconds();
		if (body.expires <= now) throw new Refused("expired");
		if (body.expires > now + 30 * DAY + CLOCK) throw new Refused("too_far_ahead");
		const same = this.pass(body.pass);
		if (same) {
			if (!same.closed && same.uses === body.uses && same.expires === body.expires && !!same.makes === body.create) return DONE;
			throw new ApiError("conflict");
		}
		const stillOpen = `SELECT COUNT(*) AS n FROM passes
			WHERE NOT closed AND expires > ? AND uses > (SELECT COUNT(*) FROM users WHERE pass = passes.id)`;
		if (this.count(stillOpen, now) >= LIMITS.passes) throw new ApiError("limit");
		this.ctx.storage.transactionSync(() => {
			this.takeShares([["passes", LIMITS.passesPerDay]], now);
			this.sql.exec(
				"INSERT INTO passes (id, uses, expires, makes) VALUES (?, ?, ?, ?)",
				body.pass, body.uses, body.expires, Number(body.create),
			);
		});
		return DONE;
	}

	/** It stays until it is forgotten, so that nobody can put the same one here again. */
	private closePass(id: string, key: string, ws: WebSocket): Answer {
		this.mustOwn(id, ws);
		if (!this.sql.exec("UPDATE passes SET closed = 1 WHERE id = ?", key).rowsWritten) throw new ApiError("not_found");
		return DONE;
	}

	private listPasses(id: string, ws: WebSocket): Answer {
		this.mustOwn(id, ws);
		const rows = this.sql
			.exec<PassRow>(
				`SELECT *, (SELECT COUNT(*) FROM users WHERE pass = passes.id) AS used FROM passes
				WHERE NOT closed ORDER BY expires DESC LIMIT ?`,
				LIMITS.passesListed,
			)
			.toArray();
		return { passes: rows.map(({ id, uses, used, expires, makes }) => ({ pass: id, uses, used, expires, create: !!makes })) };
	}

	// ---- Registry

	private getRegistry(id: string, ws: WebSocket): Answer {
		this.mustOwn(id, ws);
		const stored = this.meta("registry");
		return { doc: stored && JSON.parse(stored) };
	}

	private async putRegistry(id: string, value: unknown, ws: WebSocket): Promise<Answer> {
		this.mustOwn(id, ws);
		const doc = await open("registry", value);
		if (doc.by !== this.meta("owner")) throw new ApiError("not_allowed");

		const stored = this.meta("registry");
		if (stored && doc.body.version <= reopen("registry", stored).body.version) {
			if (stored === JSON.stringify(doc.envelope)) return DONE;
			throw new ApiError("conflict", { current: JSON.parse(stored) });
		}
		if (doc.body.version > seconds()) throw new Refused("future_version");
		const before = this.sockets().map(({ ws, id }) => ({ ws, id, had: JSON.stringify(this.rights(id)) }));
		this.setMeta("registry", JSON.stringify(doc.envelope));
		this.cachedRegistry = doc.body;
		// Whoever a banned device had invited loses the room as well, until an admin has listed them.
		for (const { id } of this.sql.exec<{ id: string }>("SELECT id FROM rooms").toArray()) {
			this.tidy(id);
			this.dismiss(id);
		}
		for (const { ws, id, had } of before) {
			if (isBanned(doc.body, id)) this.drop(ws, 4403, "not_allowed");
			else if (JSON.stringify(this.rights(id)) !== had) this.tellRights(ws, id);
		}
		return DONE;
	}

	private tellRights(ws: WebSocket, id: string) {
		send(ws, JSON.stringify({ kind: "rights", ...this.rights(id) }));
	}

	private registry(): Registry | null {
		if (this.cachedRegistry === undefined) {
			// Without an owner there is only one that somebody else signed, before there were owners.
			const stored = this.meta("owner") && this.meta("registry");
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
		const admin = this.isOwner(id);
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
		let as: Attachment["as"];
		try {
			const shown = introduction(headers.get("X-Shown")!);
			as = await this.enter({ id, time: Number(headers.get("X-Time")), nonce, address: headers.get("X-Address")!, shown });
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
		server.serializeAttachment({ id, since: seconds(), rooms: [], at: {}, ...(as && { as }) } satisfies Attachment);
		send(server, hello);
		return new Response(null, { status: 101, webSocket: client });
	}

	override async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
		const ask = this.tooMany(ws) ? null : question(message);
		if (!ask) return this.drop(ws, 4400, "bad_request");
		const { id, as } = attached(ws);
		if (isBanned(this.registry(), id)) return this.drop(ws, 4403, "not_allowed");
		const { n } = ask;
		const act = Object.hasOwn(this.acts, String(ask.do)) ? this.acts[String(ask.do)] : null;
		let answer: object;
		try {
			if (!act) throw new ApiError("bad_request");
			if (as === "setup" && ask.do !== "setup") throw new ApiError("not_allowed");
			answer = { n, ok: true, ...(await act(id, ask, ws)) };
		} catch (error) {
			const known = error instanceof ApiError ? error : unexpected(String(ask.do).slice(0, 20), error);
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

	/** Once a day: passes that ended long ago, and joins that nobody wrote into a list in time. All other changes to a room tidy it at once. */
	private dropExpired() {
		const day = String(Math.floor(seconds() / DAY));
		if (this.meta("swept") === day) return;
		this.setMeta("swept", day);
		const old = seconds() - PASS_KEPT;
		this.sql.exec("DELETE FROM users WHERE pass IN (SELECT id FROM passes WHERE expires <= ?)", old);
		this.sql.exec("DELETE FROM passes WHERE expires <= ?", old);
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

	private overview(id: string, ws: WebSocket): Answer {
		this.mustOwn(id, ws);
		const live = this.sockets();
		const online = new Set(live.map((s) => s.id));
		const devices = this.sql
			.exec<{ id: string; created: number; seen: number; version: string | null }>(
				"SELECT id, created, seen, version FROM devices ORDER BY seen DESC LIMIT 1000",
			)
			.toArray();
		const keys = this.sql.exec<{ id: string }>("SELECT id FROM rooms").toArray();
		return {
			devices: devices.map((row) => ({ ...row, online: online.has(row.id), create: this.mayCreate(row.id) })),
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
			// So that the whole page of the owner costs one request
			registry: this.getRegistry(id, ws).doc,
			...this.listPasses(id, ws),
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
	shown: Introduction | null;
}

/** From the Worker, which has checked the form: the kind, and the parts of the header. */
function introduction(text: string): Introduction | null {
	const [kind, ...rest] = text.split(".") as [string, ...string[]];
	const proof = rest.at(-1)!;
	if (kind === "invite") return { kind, room: rest[0]!, invite: rest[1]!, proof };
	if (kind === "pass") return { kind, pass: rest[0]!, proof };
	return kind === "setup" || kind === "owner" ? { kind, proof } : null;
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
