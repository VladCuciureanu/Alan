import type { Doc, Member, Members, Registry, Room, Rules } from "./docs";
import { Refused } from "./errors";

/**
 * Who may change a room, and how: the rules of crates/core/src/rooms.rs. No I/O.
 * Only the room key may skip versions here, so an admin's list always follows the one that it is compared with.
 */

const DAY = 86400;
/** How far ahead a member list or an invite may expire. */
export const MAX_VALIDITY = 31 * DAY;
/** The same for an invite by a plain member, because only an admin can close it for everybody. */
export const MEMBER_INVITE = 3 * DAY;
/** A join that no admin has written into the list stops counting this long after its invite expired. */
export const JOIN_AFTER_EXPIRY = 31 * DAY;

const must = (good: boolean, reason: string) => {
	if (!good) throw new Refused(reason);
};

export const isBanned = (registry: Registry | null, id: string) => !!registry?.banned.includes(id);
export const listed = (members: Members | null, id: string) => members?.members.find((m) => m.id === id);

/** The room key, or whoever the rules allow, as long as they are in the list and not banned. */
export function mayInvite(by: string, rules: Rules, members: Members, registry: Registry | null): boolean {
	if (by === rules.room) return true;
	const enough = rules.invite === "members" || (rules.invite === "admins" && rules.admins.includes(by));
	return enough && !!listed(members, by) && !isBanned(registry, by);
}

export const isAdmin = (id: string, rules: Rules, members: Members) =>
	id === rules.room || (rules.admins.includes(id) && !!listed(members, id));

/** `old` is the list that is replaced, or null for the first one. */
export function checkMembers(
	next: Doc<"members">,
	old: Members | null,
	room: Room,
	rules: Rules,
	registry: Registry | null,
	now: number,
) {
	const { body, by } = next;
	must(body.room === room.room, "unknown_room");
	must(body.version <= now, "future_version");
	// One that has expired is accepted, as in crates/core: the room is dead until somebody signs the next.
	must(body.expires <= now + MAX_VALIDITY, "too_far_ahead");
	must(body.rules <= rules.version, "waits_for_rules");
	must(!old || body.rules >= old.rules, "older_rules");
	must(!old || body.version !== old.version + 1 || !movesSomebody(old, body), "not_allowed");
	if (by !== room.room) {
		must(!isBanned(registry, by), "banned");
		checkAdminsList(body, by, old, room, rules);
	}
	const follows = !!old && body.version === old.version + 1;
	must(!follows || body.secret !== old.secret || !shutsSomebodyOut(old, body), "same_secret");
}

/** Then a new secret keeps from them what comes later. */
function shutsSomebodyOut(old: Members, next: Members): boolean {
	const [stay, before] = [new Set(next.members.map((m) => m.id)), new Set(old.removed)];
	return old.members.some((m) => !stay.has(m.id)) || next.removed.some((id) => !before.has(id));
}

/** Nobody's address in a room changes while they are in it, whoever signs. A list that skips versions cannot be compared. */
function movesSomebody(old: Members, next: Members): boolean {
	const before = new Map(old.members.map((m) => [m.id, m.ip_n]));
	return next.members.some((m) => (before.get(m.id) ?? m.ip_n) !== m.ip_n);
}

function checkAdminsList(next: Members, signer: string, old: Members | null, room: Room, rules: Rules) {
	const wasRemoved = new Set(old?.removed);
	// An admin who was removed cannot put themselves back.
	must(rules.admins.includes(signer) && !!listed(next, signer) && !wasRemoved.has(signer), "not_allowed");

	const safe = new Set([room.created_by, ...rules.admins]);
	const newlyRemoved = next.removed.filter((id) => !wasRemoved.has(id));
	must(!newlyRemoved.some((id) => safe.has(id)), "protected");
	if (!old) return;

	const after = new Map(next.members.map((m) => [m.id, m]));
	const mayRemove = rules.remove !== "owner";
	for (const before of old.members) {
		const now = after.get(before.id);
		if (!now) {
			must(!safe.has(before.id), "protected");
			must(mayRemove, "not_allowed");
			continue;
		}
		// Whether a name is another one shows without reading it: a sealed text is only copied. Nobody can check a lock.
		// Names are their owners' business, and so is `only`, unless one may remove.
		if (before.id === signer) continue;
		must(now.name === before.name, "not_allowed");
		const same = sameOnly(before, now, after) && !!before.machine === !!now.machine;
		must(same || (mayRemove && !safe.has(before.id)), "not_allowed");
	}
	const stillRemoved = new Set(next.removed);
	const readmitted = old.removed.some((id) => !stillRemoved.has(id));
	must(mayRemove || (!newlyRemoved.length && !readmitted), "not_allowed");
	must(rules.names_by !== "owner" || old.sites === next.sites, "not_allowed");
}

/** The same `only`, but for those who are not in the list any more. */
function sameOnly(before: Member, now: Member, after: Map<string, Member>): boolean {
	if (!before.only || !now.only) return before.only === now.only;
	return before.only.filter((id) => after.has(id)).join() === now.only.join();
}

export function checkInvite(
	{ body, by }: Doc<"invite">,
	rules: Rules,
	members: Members,
	registry: Registry | null,
	now: number,
) {
	must(body.room === rules.room, "unknown_room");
	must(!members.closed_invites.includes(body.invite), "closed");
	must(mayInvite(by, rules, members, registry), "not_allowed");
	must(body.expires > now, "expired");
	const longest = isAdmin(by, rules, members) ? MAX_VALIDITY : MEMBER_INVITE;
	must(body.expires <= now + longest, "too_far_ahead");
}
