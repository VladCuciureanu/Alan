// The whole life of a room against a local instance, which this script starts and stops: node scripts/try.mjs
import { spawn } from "node:child_process";
import { createHash, createPrivateKey, createPublicKey, randomBytes, sign as edSign } from "node:crypto";
import { rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { newSetup } from "./link.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const state = `${root}.wrangler/try`;
const PORT = 8791;
const base = `http://127.0.0.1:${PORT}`;
const now = () => Math.floor(Date.now() / 1000);

const PKCS8 = Buffer.from("302e020100300506032b657004220420", "hex");
function newKey(secret = randomBytes(32)) {
	const privateKey = createPrivateKey({ key: Buffer.concat([PKCS8, secret]), format: "der", type: "pkcs8" });
	const publicKey = createPublicKey(privateKey);
	const id = publicKey.export({ format: "der", type: "spki" }).subarray(-32).toString("hex");
	return { id, sign: (message) => edSign(null, message, privateKey).toString("hex") };
}

function document(type, payload, key) {
	const bytes = Buffer.from(JSON.stringify(payload));
	const message = Buffer.concat([Buffer.from(`alan/v1/${type}\0`), bytes]);
	return { type, payload: bytes.toString("base64"), by: key.id, sig: key.sign(message) };
}

/** Stands where a sealed text or a lock belongs: the front desk sees the form only. */
const sealed = (version) => {
	const bytes = randomBytes(76);
	bytes.writeBigUInt64BE(BigInt(version), 8);
	return bytes.toString("base64");
};
const lock = () => randomBytes(80).toString("base64");
const secret = () => randomBytes(32).toString("hex");

let connections = 0;
class Device {
	constructor(name, key = newKey()) {
		Object.assign(this, { name, key, id: key.id, messages: [], asked: 0 });
	}
	headers(shown) {
		connections++;
		const [time, nonce] = [String(now()), randomBytes(16).toString("hex")];
		const hash = createHash("sha256").digest("hex");
		const message = Buffer.from(`alan/v3/request\0GET\n127.0.0.1:${PORT}\n/v1/live\n${time}\n${nonce}\n${hash}`);
		const signed = { "Alan-Format": "3", "Alan-Id": this.id, "Alan-Time": time, "Alan-Nonce": nonce, "Alan-Sig": this.key.sign(message) };
		return { ...signed, ...shown };
	}
	/** `shown`: a header that lets a new device in. */
	async connect(shown) {
		const ws = new WebSocket(`${base.replace("http", "ws")}/v1/live`, { headers: this.headers(shown) });
		ws.onmessage = (e) => this.messages.push(JSON.parse(e.data));
		await new Promise((done, fail) => ((ws.onopen = done), (ws.onerror = () => fail(new Error("no connection")))));
		this.ws = ws;
		return this.hears("hello", (m) => m.kind === "hello");
	}
	/** `expected`: "ok" or the code of an error. */
	async ask(expected, what, fields = {}) {
		const n = ++this.asked;
		this.ws.send(JSON.stringify({ n, do: what, ...fields }));
		const answer = await this.hears(`the answer to ${what}`, (m) => m.n === n);
		const code = answer.ok ? "ok" : answer.error;
		if (code !== expected) throw new Error(`${this.name}, ${what}: ${code} instead of ${expected}`);
		return answer;
	}
	put = (expected, doc) => this.ask(expected, "put", { doc });
	async hears(what, fits) {
		for (let i = 0; i < 300; i++) {
			const at = this.messages.findIndex(fits);
			if (at >= 0) return this.messages.splice(at, 1)[0];
			await new Promise((done) => setTimeout(done, 10));
		}
		throw new Error(`${this.name} did not hear: ${what}`);
	}
}

const done = (text) => console.log(`ok  ${text}`);

async function life(setup, owner, vlad) {
	const format = 3;
	const ana = new Device("ana");
	const { desk } = await (await fetch(`${base}/v1/desk`)).json();
	const over = (domain, whom) => Buffer.concat([Buffer.from(`alan/v3/${domain}\0`), Buffer.from(desk + whom, "hex")]);
	const hello = await vlad.connect({ "Alan-Owner": `setup.${setup.sign(over("setup", vlad.id))}` });
	if (hello.desk !== desk) throw new Error("not the hello of this front desk");
	const registry = { format, version: 1, owners: [vlad.id], creators: [vlad.id], no_creators: [], banned: [] };
	const newOwner = setup.sign(over("new-owner", owner.id));
	const rights = await vlad.ask("ok", "setup", { owner: owner.id, proof: newOwner, registry: document("registry", registry, owner) });
	if (!rights.owner || !rights.create) throw new Error("vlad is not the owner");
	done("vlad connects with the setup link and becomes the owner");
	await ana.connect().then(() => Promise.reject(new Error("ana came in")), () => {});
	done("ana cannot connect with nothing to show");
	const pass = newKey();
	await vlad.ask("ok", "set_pass", { doc: document("pass", { format, pass: pass.id, uses: 1, expires: now() + 3600, create: true }, owner) });
	const bea = new Device("bea");
	const came = await bea.connect({ "Alan-Pass": `${pass.id}.${pass.sign(over("pass", bea.id))}` });
	if (!came.create || came.owner) throw new Error("bea has other rights than the pass gives");
	if ((await vlad.ask("ok", "passes")).passes[0].used !== 1) throw new Error("the pass was not counted");
	await vlad.ask("ok", "close_pass", { pass: pass.id });
	bea.ws.close();
	done("bea comes with a pass that allows rooms, and vlad withdraws it");

	const key = newKey();
	const room = key.id;
	const member = (d) => ({ id: d.id, name: sealed(1), ip_n: 0, lock: lock() });
	const rules = { format, room, version: 1, admins: [], invite: "admins", remove: "admins", names_by: "admins", about: sealed(1) };
	const list = {
		format, room, version: 1, rules: 1, expires: now() + 30 * 86400, secret: secret(), room_lock: lock(),
		members: [member(vlad)], removed: [], closed_invites: [],
	};
	await vlad.ask("ok", "create", {
		room: document("room", { format, room, version: 1, created_by: vlad.id }, key),
		rules: document("rules", rules, key),
		members: document("members", list, key),
	});
	const online = (...ids) => (m) => m.kind === "online" && Object.keys(m.at).sort().join() === ids.sort().join();
	await vlad.hears("vlad online", online(vlad.id));
	done("vlad creates a room");

	const invite = newKey();
	const invitation = { format, room, invite: invite.id, expires: now() + 86400, secret: list.secret, lock: lock(), label: sealed(0) };
	await vlad.put("ok", document("invite", invitation, key));
	const proof = invite.sign(Buffer.concat([Buffer.from("alan/v1/device\0"), Buffer.from(ana.id, "hex")]));
	await ana.connect({ "Alan-Invite": `${room}.${invite.id}.${proof}` });
	done("ana connects with an invite");
	const nothing = { room: 0, rules: 0, members: 0, open: "" };
	const have = { have: { [room]: nothing } };
	if ((await ana.ask("ok", "rooms", have)).rooms[room]) throw new Error("ana sees the room");
	if (!(await ana.ask("ok", "invite", { room, invite: invite.id, proof })).doc) throw new Error("ana does not see the invite");
	done("ana sees the invite, but not the room yet");
	const ids = Buffer.from(room + invite.id + ana.id, "hex");
	const joining = Buffer.concat([Buffer.from("alan/v1/joining\0"), ids]);
	const entry = { format, room, invite: invite.id, id: ana.id, name: sealed(0), device_sig: ana.key.sign(joining) };
	const join = document("join", entry, invite);
	const { docs } = await ana.ask("ok", "join", { doc: join });
	if (docs.at(-1).sig !== join.sig) throw new Error("the join is missing");
	await vlad.hears("the join", (m) => m.kind === "doc" && m.doc.sig === join.sig);
	await vlad.hears("ana online", online(vlad.id, ana.id));
	done("ana joins with the same invite, and vlad hears of it");

	Object.assign(list, { version: 2, members: [member(vlad), member(ana)], closed_invites: [invite.id] });
	await vlad.put("not_allowed", document("members", list, ana.key));
	await vlad.put("ok", document("members", list, key));
	await ana.hears("the new list", (m) => m.kind === "doc" && m.doc.type === "members");
	done("vlad writes ana into the list, and ana gets it at once");

	Object.assign(list, { version: 3, members: [list.members[0]], removed: [ana.id] });
	await vlad.put("bad_request", document("members", list, key));
	list.secret = secret();
	await vlad.put("ok", document("members", list, key));
	await ana.hears("the end", (m) => m.kind === "closed" && m.room === room);
	await vlad.hears("ana gone", online(vlad.id));
	ana.messages.length = 0;
	await vlad.put("ok", document("rules", { ...rules, version: 2, about: sealed(2) }, key));
	await vlad.hears("the new rules", (m) => m.kind === "doc" && m.doc.type === "rules");
	if (ana.messages.length) throw new Error("ana still hears of the room");
	if ((await ana.ask("ok", "rooms", have)).rooms[room]) throw new Error("ana still sees the room");
	await ana.ask("used", "join", { doc: join });
	done("vlad removes ana with a new secret, who hears nothing more and cannot come back");

	const overview = await vlad.ask("ok", "overview");
	if (overview.rooms[0]?.online.length !== 1) throw new Error("the overview is wrong");
	await vlad.ask("ok", "delete", { room });
	await vlad.hears("the end", (m) => m.kind === "closed");
	if ((await vlad.ask("ok", "rooms", have)).rooms[room]) throw new Error("the room is still there");
	done("vlad sees the overview and deletes the room");
	for (const device of [vlad, ana]) device.ws.close();
}

const { secret: setupSecret, setting } = newSetup();
const [setup, owner, vlad] = [newKey(setupSecret), newKey(), new Device("vlad")];
rmSync(state, { recursive: true, force: true });
const server = spawn(
	process.execPath,
	[
		`${root}node_modules/wrangler/bin/wrangler.js`, "dev", "--local", "--ip", "127.0.0.1", "--port", String(PORT),
		"--persist-to", state, "--show-interactive-dev-session=false", "--log-level", "error",
		"--var", `SETUP:${setting}`,
	],
	{ cwd: root, stdio: ["ignore", "inherit", "inherit", "ipc"], env: { ...process.env, WRANGLER_SEND_METRICS: "false" } },
);
const stopped = new Promise((resolve) => server.once("exit", resolve));
try {
	for (let i = 0; ; i++) {
		if (server.exitCode !== null) throw new Error("the local instance did not start");
		if (await fetch(`${base}/v1/health`).then((r) => r.ok, () => false)) break;
		if (i > 300) throw new Error("the local instance does not answer");
		await new Promise((resolve) => setTimeout(resolve, 100));
	}
	await life(setup, owner, vlad);
	console.log(`All good, with ${connections} signed connections.`);
} catch (error) {
	console.error(`FAILED: ${error.message}`);
	process.exitCode = 1;
} finally {
	server.kill();
	await stopped;
}
