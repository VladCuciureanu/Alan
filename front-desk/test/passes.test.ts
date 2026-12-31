import { evictDurableObject, runDurableObjectAlarm } from "cloudflare:test";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { passMessage } from "../src/crypto";
import { LIMITS } from "../src/limits";
import { type Answer, control, DAY, Device, get, introduce, now, open, publishRegistry, sign, sql, TestRoom } from "./helpers";
import { ADMIN, type Key, OWNER, randomKey } from "./keys";

const newDevice = () => Device.create(undefined, false);
let desk: string;
let owner: Device;
beforeEach(async () => {
	desk = (await get("/v1/desk")).json.desk;
	owner = await Device.create(ADMIN);
	await sql("DELETE FROM shares");
	await sql("DELETE FROM passes");
	await publishRegistry({ creators: [], no_creators: [], banned: [], invites_let_in: undefined });
});

type Pass = { key: Key; id: string; answer: Answer };
async function pass(change: object = {}, signer = OWNER, by = owner): Promise<Pass> {
	const key = randomKey();
	const id = await key.id();
	const doc = await sign("pass", { format: 3, pass: id, uses: 1, expires: now() + DAY, create: false, ...change }, signer);
	return { key, id, answer: await by.ask("set_pass", { doc }) };
}
const proof = (device: Device, key: Key, at = desk) => key.sign(passMessage(at, device.id));
const show = async (device: Device, { key, id }: Pass, at = desk) => `${id}.${await proof(device, key, at)}`;
const enter = async (device: Device, pass: Pass) => device.connect(await show(device, pass), "Alan-Pass");
const use = async (device: Device, { key, id }: Pass) => device.ask("use_pass", { pass: id, proof: await proof(device, key) });
const used = async (pass: Pass) => (await owner.ask("passes")).passes.find((p: any) => p.pass === pass.id)?.used;

describe("a pass", () => {
	it("lets as many devices in as it says, and counts each once", async () => {
		const two = await pass({ uses: 2 });
		expect(two.answer.ok).toBe(true);
		const [a, b, c] = [await newDevice(), await newDevice(), await newDevice()];
		expect((await enter(a, two)).hello).toMatchObject({ create: false, owner: false, invites_let_in: true });
		expect((await enter(a, two)).ok).toBe(true);
		expect((await a.connect()).ok).toBe(true);
		expect(await used(two)).toBe(1);
		await evictDurableObject(control());
		owner.leave();
		expect((await enter(b, two)).ok).toBe(true);
		expect((await enter(c, two)).error).toBe("not_allowed");
		expect((await owner.ask("passes")).passes).toEqual([
			{ pass: two.id, uses: 2, used: 2, expires: expect.any(Number), create: false },
		]);
	});

	it("gives its last use to one of many who come at once", async () => {
		const last = await pass({ uses: 2 });
		const devices = await Promise.all(Array.from({ length: 6 }, newDevice));
		const answers = await Promise.all(devices.map((d) => enter(d, last)));
		expect(answers.filter((a) => a.ok)).toHaveLength(2);
		expect(await used(last)).toBe(2);
		// One device that comes twice at once takes one.
		const other = await pass({ uses: 2 });
		const device = await newDevice();
		expect((await Promise.all([1, 2, 3].map(() => enter(device, other)))).every((a) => a.ok)).toBe(true);
		expect(await used(other)).toBe(1);
	});

	it("gets the same answer for every reason to refuse it, and nothing is written", async () => {
		const [good, full, closed, expired] = [await pass(), await pass(), await pass(), await pass()];
		await enter(await newDevice(), full);
		await owner.ask("close_pass", { pass: closed.id });
		await sql("UPDATE passes SET expires = ? WHERE id = ?", now(), expired.id);
		const unknown = randomKey();
		const never = { ...good, key: unknown, id: await unknown.id() };
		const banned = await newDevice();
		await publishRegistry({ banned: [banned.id] });
		const other = await newDevice();
		const cases: [string, (d: Device) => Promise<string>, Device?][] = [
			["unknown", (d) => show(d, never)],
			["used up", (d) => show(d, full)],
			["withdrawn", (d) => show(d, closed)],
			["expired", (d) => show(d, expired)],
			["wrong key", (d) => show(d, { ...good, key: unknown })],
			["for another front desk", (d) => show(d, good, "ab".repeat(32))],
			["of another device", () => show(other, good)],
			["banned device", (d) => show(d, good), banned],
		];
		const everything = () => Promise.all(["meta", "devices", "passes", "users", "makers", "shares"].map((t) => sql(`SELECT * FROM ${t}`)));
		const before = await everything();
		for (const [name, make, given] of cases) {
			const device = given ?? (await newDevice());
			const answer = await device.connect(await make(device), "Alan-Pass");
			expect([name, answer]).toEqual([name, { ok: false, status: 403, error: "not_allowed", message: "This device may not do that." }]);
		}
		expect(await everything()).toEqual(before);
		expect((await enter(other, good)).ok).toBe(true);
		const known = await Device.create();
		for (const bad of [never, full, closed, expired, { ...good, key: unknown }]) expect((await use(known, bad)).error).toBe("not_allowed");
	});

	it("is refused when malformed, or shown with something else", async () => {
		const device = await newDevice();
		const shown = await show(device, await pass());
		for (const bad of ["x", ".", shown.slice(1), `${shown}.`, shown.toUpperCase(), `pass.${shown}`]) {
			expect((await device.connect(bad, "Alan-Pass")).error).toBe("bad_request");
		}
		for (const bad of ["owner", `pass.${shown}`, `invite.${"0".repeat(128)}`, "setup.0"]) {
			expect((await device.connect(bad, "Alan-Owner")).error).toBe("bad_request");
		}
		const headers = { ...(await device.headers()), "Alan-Pass": shown, "Alan-Owner": `owner.${"0".repeat(128)}` };
		expect((await open(headers)).answer.error).toBe("bad_request");
	});

	it("is set, withdrawn and listed by an owner only, and only as the owner key signed it", async () => {
		const stranger = await Device.create();
		const one = await pass();
		expect((await pass({}, OWNER, stranger)).answer.error).toBe("not_allowed");
		expect((await stranger.ask("close_pass", { pass: one.id })).error).toBe("not_allowed");
		expect((await stranger.ask("passes")).error).toBe("not_allowed");
		expect((await pass({}, randomKey())).answer.error).toBe("not_allowed");
		expect((await pass({ expires: now() - 1 })).answer.error).toBe("expired");
		expect((await pass({ expires: now() + 31 * DAY })).answer.error).toBe("bad_request");
		for (const uses of [0, 51]) expect((await pass({ uses })).answer.error).toBe("bad_request");
		expect((await owner.ask("close_pass", { pass: "ab".repeat(32) })).error).toBe("not_found");

		// Again, as when an answer got lost; but nothing else in its place, and not after it was withdrawn.
		const body = { format: 3, pass: one.id, uses: 1, expires: now() + 5000, create: false };
		await sql("UPDATE passes SET expires = ? WHERE id = ?", body.expires, one.id);
		const again = async (change = {}) => (await owner.ask("set_pass", { doc: await sign("pass", { ...body, ...change }, OWNER) })).error;
		expect(await again()).toBeUndefined();
		expect(await again({ uses: 2 })).toBe("conflict");
		await owner.ask("close_pass", { pass: one.id });
		expect(await again()).toBe("conflict");
		expect((await owner.ask("passes")).passes).toEqual([]);
	});

	it("leaves who came with it, and is forgotten 30 days after its end", async () => {
		const [one, two] = [await pass({ create: true }), await pass()];
		const device = await newDevice();
		await enter(device, one);
		await owner.ask("close_pass", { pass: one.id });
		expect((await device.connect()).hello).toMatchObject({ create: true });
		const rows = async () => [(await sql("SELECT id FROM passes")).length, (await sql("SELECT id FROM users WHERE pass = ?", one.id)).length];
		await enter(await newDevice(), two);
		await sql("UPDATE meta SET value = '1' WHERE key = 'swept'");
		await sql("UPDATE passes SET expires = ? WHERE id = ?", now() - 30 * DAY + 60, one.id);
		await runDurableObjectAlarm(control());
		expect(await rows()).toEqual([2, 1]);
		vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 2 * DAY * 1000 });
		await runDurableObjectAlarm(control());
		vi.useRealTimers();
		expect(await rows()).toEqual([1, 0]);
		owner.leave();
		expect((await device.connect()).hello).toMatchObject({ create: true });
	});

	it("stops at a hundred that are open", async () => {
		const row = "INSERT INTO passes (id, uses, expires, makes) VALUES (?, 1, ?, 0)";
		for (let i = 1; i < LIMITS.passes; i++) await sql(row, `p${i}`, now() + 100);
		const last = await pass();
		expect(last.answer.ok).toBe(true);
		expect((await pass()).answer.error).toBe("limit");
		await enter(await newDevice(), last);
		expect((await pass()).answer.ok).toBe(true);
	});
});

describe("the right to create rooms", () => {
	it("comes with a pass, for a known device only if it did not have it", async () => {
		const [plain, making] = [await pass({ uses: 5 }), await pass({ uses: 5, create: true })];
		const device = await Device.create();
		const live = await device.live();
		expect((await use(device, plain)).ok).toBe(true);
		expect(await used(plain)).toBe(0);
		expect((await (await TestRoom.draft(device)).post()).error).toBe("not_allowed");
		expect((await use(device, making)).ok).toBe(true);
		await live.next((m) => m.kind === "rights" && m.create === true && m.owner === false);
		expect((await use(device, making)).ok).toBe(true);
		expect(await used(making)).toBe(1);
		expect((await (await TestRoom.draft(device)).post()).ok).toBe(true);
		expect((await use(owner, making)).ok).toBe(true);
		expect(await used(making)).toBe(1);
		const { devices, registry, passes } = await owner.ask("overview");
		expect({ passes }).toMatchObject({ passes: (await owner.ask("passes")).passes });
		expect(registry).toEqual((await owner.ask("registry")).doc);
		expect(devices.find((d: any) => d.id === device.id)).toMatchObject({ create: true });
	});

	it("can be taken away by the owner, and no pass gives it back", async () => {
		const making = await pass({ uses: 5, create: true });
		const device = await newDevice();
		expect((await enter(device, making)).hello.create).toBe(true);
		await publishRegistry({ no_creators: [device.id] });
		expect((await (await TestRoom.draft(device)).post()).error).toBe("not_allowed");
		await use(device, await pass({ create: true }));
		device.leave();
		expect((await device.connect()).hello.create).toBe(false);
		await publishRegistry({ no_creators: [], creators: [device.id] });
		expect((await (await TestRoom.draft(device)).post()).ok).toBe(true);
	});
});

describe("where invites do not let in", () => {
	it("a new device hears so if its invite is good, and gets in with a pass", async () => {
		const creator = await Device.create();
		const room = await TestRoom.create(creator, {}, []);
		const live = await creator.live();
		await publishRegistry({ invites_let_in: false });
		await live.next((m) => m.kind === "rights" && m.invites_let_in === false);
		const invite = await room.invite();
		const device = await newDevice();
		expect(await device.connect(await introduce(device, room.id, invite))).toMatchObject({ status: 403, error: "pass_needed" });
		const wrong = randomKey();
		const bad = { key: wrong, id: await wrong.id() };
		expect((await device.connect(await introduce(device, room.id, bad))).error).toBe("not_allowed");
		expect((await enter(device, await pass())).hello.invites_let_in).toBe(false);
		expect((await room.join(device, invite)).ok).toBe(true);
		// Who has the key of a room was let in once.
		const restored = await newDevice();
		expect((await restored.connect(await introduce(restored, room.id, { key: room.key, id: room.id }))).ok).toBe(true);
	});
});
