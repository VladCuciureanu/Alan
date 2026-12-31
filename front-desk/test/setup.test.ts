import { evictDurableObject } from "cloudflare:test";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { newOwnerMessage, ownerMessage, setupMessage } from "../src/crypto";
import { LIMITS } from "../src/limits";
import { type Answer, change, control, DAY, Device, get, now, open, registry, sign, sql } from "./helpers";
import { type Key, randomKey, SETUP } from "./keys";

/** How a front desk gets its owner. No other file starts without one. */

const newDevice = () => Device.create(undefined, false);
let desk: string;
let env: Record<string, unknown>;
beforeEach(async () => {
	desk = (await get("/v1/desk")).json.desk;
	for (const table of ["meta", "devices", "shares"]) await sql(`DELETE FROM ${table}`);
	await evictDurableObject(control());
	const end = now() + 3600;
	await change(async (object) => (object.env = env = { ...object.env, SETUP: `${await SETUP.id()}.${end}` }));
});
afterEach(() => void vi.useRealTimers());

const shows = async (device: Device, key: Key, kind = "setup", at = desk) => {
	const message = kind === "setup" ? setupMessage(at, device.id) : ownerMessage(at, device.id);
	return device.connect(`${kind}.${await key.sign(message)}`, "Alan-Owner");
};
const first = (owners: string[]) => ({ ...registry, version: 1, owners, creators: owners });
async function setUp(device: Device, owner: Key, over: { key?: Key; by?: Key; owners?: string[]; at?: string } = {}): Promise<Answer> {
	return device.ask("setup", {
		owner: await owner.id(),
		proof: await (over.key ?? SETUP).sign(newOwnerMessage(over.at ?? desk, await owner.id())),
		registry: await sign("registry", first(over.owners ?? [device.id]), over.by ?? owner),
	});
}

it("gives a front desk to who has the setup link, once", async () => {
	const [device, friend, late] = [await newDevice(), await newDevice(), await newDevice()];
	const owner = randomKey();
	expect((await get("/v1/desk")).json).toEqual({ format: 3, desk, owned: false, setup: await SETUP.id() });
	expect((await friend.connect()).error).toBe("not_allowed");
	expect((await shows(device, SETUP)).hello).toMatchObject({ owner: false, create: false });
	// Until then it can do nothing else.
	for (const what of ["rooms", "registry", "set_registry", "overview", "passes", "create"]) {
		expect((await device.ask(what, { have: {} })).error).toBe("not_allowed");
	}
	expect(await setUp(device, owner)).toMatchObject({ ok: true, owner: true, create: true, invites_let_in: true });
	expect((await device.ask("registry")).doc.by).toBe(await owner.id());
	device.leave();
	expect((await device.connect()).hello).toMatchObject({ owner: true, create: true });

	// From now on the setting means nothing.
	expect((await get("/v1/desk")).json).toEqual({ format: 3, desk, owned: true });
	expect((await shows(late, SETUP)).error).toBe("not_allowed");
	expect((await setUp(device, randomKey())).error).toBe("not_allowed");
	await shows(device, SETUP);
	expect((await setUp(device, randomKey())).error).toBe("not_allowed");
	expect((await device.ask("registry")).doc.by).toBe(await owner.id());
});

it("takes the first of two that come at once, and closes the other's connection", async () => {
	const devices = await Promise.all([1, 2, 3].map(newDevice));
	for (const device of devices) expect((await shows(device, SETUP)).ok).toBe(true);
	const answers = await Promise.all(devices.map((device) => setUp(device, randomKey())));
	expect(answers.filter((a) => a.ok)).toHaveLength(1);
	const won = answers.findIndex((a) => a.ok);
	for (const [i, device] of devices.entries()) {
		device.leave();
		expect((await device.connect()).ok).toBe(i === won);
	}
	expect(await sql("SELECT id FROM devices")).toEqual([{ id: devices[won].id }]);
});

it("refuses what is not made for this front desk, this device and this key", async () => {
	const [device, other] = [await newDevice(), await newDevice()];
	expect((await shows(device, randomKey())).error).toBe("not_allowed");
	expect((await shows(device, SETUP, "setup", "ab".repeat(32))).error).toBe("not_allowed");
	expect((await shows(device, SETUP, "owner")).error).toBe("not_allowed");
	const stolen = `setup.${await SETUP.sign(setupMessage(desk, other.id))}`;
	expect((await device.connect(stolen, "Alan-Owner")).error).toBe("not_allowed");

	expect((await shows(device, SETUP)).ok).toBe(true);
	const owner = randomKey();
	for (const over of [{ key: randomKey() }, { by: randomKey() }, { owners: [other.id] }, { owners: [] }, { at: "ab".repeat(32) }]) {
		expect((await setUp(device, owner, over)).error).toBe("not_allowed");
	}
	expect(await sql("SELECT * FROM meta WHERE key IN ('owner', 'registry')")).toEqual([]);
	expect((await setUp(device, owner)).ok).toBe(true);
});

it("is too late after an hour, also for who is connected already", async () => {
	const [device, late] = [await newDevice(), await newDevice()];
	expect((await shows(device, SETUP)).ok).toBe(true);
	vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 3601_000 });
	expect((await setUp(device, randomKey())).error).toBe("not_allowed");
	expect((await shows(late, SETUP)).error).toBe("not_allowed");
});

it("takes no setting that is missing, malformed or good for too long", async () => {
	const key = await SETUP.id();
	for (const bad of [undefined, "", key, `${key}.`, `${key}.x`, `${key}.${now() + DAY}`, `${key}.${now() - 1}`, `${key}.${now() + 60}.1`, `.${now() + 60}`]) {
		env.SETUP = bad;
		expect([bad, (await shows(await newDevice(), SETUP)).error]).toEqual([bad, "not_allowed"]);
	}
});

it("stops who tries again and again, before and after there is an owner", async () => {
	const device = await newDevice();
	const wrong = `setup.${"0".repeat(128)}`;
	const codes = [];
	for (let i = 0; i <= LIMITS.failedDevicesPerAddressHour; i++) {
		const headers = { ...(await (await newDevice()).headers()), "CF-Connecting-IP": device.address, "Alan-Owner": wrong };
		codes.push((await open(headers)).answer.error);
	}
	expect(codes.pop()).toBe("limit");
	expect(new Set(codes)).toEqual(new Set(["not_allowed"]));
});

it("lets the owner's backup in on a new device, which can then name itself", async () => {
	const [device, second, thief] = [await newDevice(), await newDevice(), await newDevice()];
	const owner = randomKey();
	await shows(device, SETUP);
	await setUp(device, owner);
	expect((await shows(thief, randomKey(), "owner")).error).toBe("not_allowed");
	expect((await shows(thief, owner, "owner", "ab".repeat(32))).error).toBe("not_allowed");

	expect((await shows(second, owner, "owner")).hello).toMatchObject({ owner: false });
	const { doc } = await second.ask("registry");
	expect(doc.by).toBe(await owner.id());
	const next = { ...first([device.id, second.id]), version: 2 };
	expect((await second.ask("set_registry", { doc: await sign("registry", next, owner) })).ok).toBe(true);
	second.leave();
	expect((await second.connect()).hello).toMatchObject({ owner: true, create: true });

	// Of two owners who change it at once, one makes its change again.
	const make = (banned: string[]) => sign("registry", { ...next, version: 3, banned }, owner);
	const both = await Promise.all([
		device.ask("set_registry", { doc: await make([thief.id]) }),
		second.ask("set_registry", { doc: await make([]) }),
	]);
	expect(both.map((a) => a.error ?? "ok").sort()).toEqual(["conflict", "ok"]);
	// A known device that shows a wrong key is not let in as if it had shown none.
	expect((await shows(second, randomKey(), "owner")).error).toBe("not_allowed");
	expect(await sql("SELECT id FROM devices WHERE id = ?", thief.id)).toEqual([]);
});

it("lets nobody in by a registry from before there were owners", async () => {
	const device = await newDevice();
	const old = await sign("registry", { format: 3, version: 9, creators: [device.id], banned: [] }, randomKey());
	await sql("INSERT INTO meta (key, value) VALUES ('registry', ?)", JSON.stringify(old));
	await sql("INSERT INTO devices (id, created, seen, nonces) VALUES (?, 0, 0, '[]')", device.id);
	expect((await device.connect()).error).toBe("not_allowed");
	const owner = await newDevice();
	await shows(owner, SETUP);
	expect((await setUp(owner, randomKey())).ok).toBe(true);
	expect((await device.connect()).hello).toMatchObject({ create: false, owner: false });
});

it("shows an error that nobody expected to the owner of the account only", async () => {
	const seen = vi.spyOn(console, "error").mockImplementation(() => {});
	const [device, owner] = [await newDevice(), randomKey()];
	await shows(device, SETUP);
	await sql("ALTER TABLE shares RENAME TO away");
	const answer = await setUp(device, owner);
	await sql("ALTER TABLE away RENAME TO shares");
	expect(answer).toMatchObject({ ok: false, error: "limit" });
	expect(JSON.stringify(answer)).not.toContain("shares");
	expect(seen.mock.calls).toEqual([[expect.stringMatching(/^unexpected in setup: .*shares/)]]);
	seen.mockRestore();
	// Nothing of the attempt is left, so the same link still works.
	expect((await setUp(device, owner)).ok).toBe(true);
});

it("replaces the empty tables that the first Alan's program can leave here during its last update", async () => {
	const first = "CREATE TABLE devices (id TEXT PRIMARY KEY, ip TEXT NOT NULL UNIQUE, created INTEGER NOT NULL, seen INTEGER NOT NULL, nonces TEXT NOT NULL)";
	await sql("DROP TABLE devices");
	await sql(first);
	await evictDurableObject(control());
	const { desk: same, owned } = (await get("/v1/desk")).json;
	expect([same, owned]).toEqual([desk, false]);
	await change((object) => (object.env = env));
	const [device, owner] = [await newDevice(), randomKey()];
	await shows(device, SETUP);
	expect((await setUp(device, owner)).ok).toBe(true);
	// What holds a device is never dropped.
	await evictDurableObject(control());
	await get("/v1/desk");
	expect(await sql("SELECT id FROM devices")).toEqual([{ id: device.id }]);
});
