// The whole life of a room against a local instance, which this script starts and stops: node scripts/try.mjs
import { spawn } from "node:child_process";
import { createHash, generateKeyPairSync, randomBytes, sign as edSign } from "node:crypto";
import { rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const state = `${root}.wrangler/try`;
const PORT = 8791;
const base = `http://127.0.0.1:${PORT}`;
const now = () => Math.floor(Date.now() / 1000);

function newKey() {
	const { privateKey, publicKey } = generateKeyPairSync("ed25519");
	const id = publicKey.export({ format: "der", type: "spki" }).subarray(-32).toString("hex");
	return { id, sign: (message) => edSign(null, message, privateKey).toString("hex") };
}

function document(type, payload, key) {
	const bytes = Buffer.from(JSON.stringify(payload));
	const message = Buffer.concat([Buffer.from(`alan/v1/${type}\0`), bytes]);
	return { type, payload: bytes.toString("base64"), by: key.id, sig: key.sign(message) };
}

let requests = 0;
class Device {
	constructor(name, key = newKey()) {
		Object.assign(this, { name, key, id: key.id });
	}
	headers(method, path, body = "") {
		requests++;
		const [time, nonce] = [String(now()), randomBytes(16).toString("hex")];
		const hash = createHash("sha256").update(body).digest("hex");
		const message = Buffer.from(`alan/v1/request\0${method}\n${path}\n${time}\n${nonce}\n${hash}`);
		return { "Alan-Id": this.id, "Alan-Time": time, "Alan-Nonce": nonce, "Alan-Sig": this.key.sign(message) };
	}
	async send(expected, method, path, value) {
		const body = value === undefined ? undefined : JSON.stringify(value);
		const response = await fetch(base + path, { method, body, headers: this.headers(method, path, body) });
		const text = await response.text();
		if (response.status !== expected) throw new Error(`${method} ${path}: ${response.status} instead of ${expected}: ${text}`);
		return text ? JSON.parse(text) : null;
	}
	async live(room) {
		this.messages = [];
		const ws = new WebSocket(`${base.replace("http", "ws")}/v1/live`, { headers: this.headers("GET", "/v1/live") });
		ws.onmessage = (e) => this.messages.push(JSON.parse(e.data));
		await new Promise((done, fail) => ((ws.onopen = done), (ws.onerror = () => fail(new Error("no socket")))));
		ws.send(JSON.stringify({ rooms: [room] }));
		this.ws = ws;
	}
	async hears(what, fits) {
		for (let i = 0; i < 300; i++) {
			const at = this.messages.findIndex(fits);
			if (at >= 0) return this.messages.splice(0, at + 1).pop();
			await new Promise((done) => setTimeout(done, 10));
		}
		throw new Error(`${this.name} did not hear: ${what}`);
	}
}

const done = (text) => console.log(`ok  ${text}`);

async function life(alan, vlad) {
	const ana = new Device("ana");
	Object.assign(vlad, await vlad.send(200, "POST", "/v1/device", { version: "0.1.0" }));
	done(`vlad, an admin, has the address ${vlad.ip}`);
	await ana.send(403, "POST", "/v1/device", { version: "0.1.0" });
	done("ana cannot register without an invite");
	const registry = { version: 1, creators: [vlad.id], banned: [], names: {} };
	await vlad.send(204, "PUT", "/v1/registry", document("registry", registry, alan));
	done("the Alan key allows vlad to create rooms");

	const key = newKey();
	const path = `/v1/rooms/${key.id}`;
	const member = (d) => ({ id: d.id, name: d.name, ip: d.ip, ip_sig: d.ip_sig });
	const rules = { room: key.id, version: 1, name: "treehouse", admins: [], invite: "admins", remove: "admins", names_by: "admins", relays: [] };
	const list = { room: key.id, version: 1, rules: 1, expires: now() + 30 * 86400, members: [member(vlad)], removed: [], closed_invites: [], names: {} };
	await vlad.send(201, "POST", "/v1/rooms", {
		room: document("room", { room: key.id, version: 1, created_by: vlad.id }, key),
		rules: document("rules", rules, key),
		members: document("members", list, key),
	});
	done("vlad creates a room");

	const invite = newKey();
	const invitation = { room: key.id, invite: invite.id, expires: now() + 86400, label: "ana" };
	await vlad.send(201, "POST", `${path}/invites`, document("invite", invitation, key));
	const proof = invite.sign(Buffer.concat([Buffer.from("alan/v1/device\0"), Buffer.from(ana.id, "hex")]));
	const introduction = { room: key.id, invite: invite.id, proof };
	Object.assign(ana, await ana.send(200, "POST", "/v1/device", { version: "0.1.0", invite: introduction }));
	done(`ana registers with an invite and has the address ${ana.ip}`);
	await ana.send(404, "GET", path);
	done("ana cannot see the room yet");
	await vlad.live(key.id);
	await vlad.hears("vlad online", (m) => m.kind === "online" && m.ids.length === 1);
	const ids = Buffer.from(key.id + invite.id + ana.id, "hex");
	const joining = Buffer.concat([Buffer.from("alan/v1/joining\0"), ids, Buffer.from(ana.ip.split(".").map(Number))]);
	const entry = { room: key.id, invite: invite.id, id: ana.id, name: "ana", ip: ana.ip, ip_sig: ana.ip_sig, device_sig: ana.key.sign(joining) };
	const join = document("join", entry, invite);
	const room = await ana.send(200, "POST", "/v1/join", { join });
	if (room.joins.length !== 1) throw new Error("the join is missing");
	await vlad.hears("the join", (m) => m.kind === "join" && m.doc.sig === join.sig);
	done("ana joins with the same invite, and vlad hears of it");

	Object.assign(list, { version: 2, members: [member(vlad), member(ana)], closed_invites: [invite.id] });
	await ana.live(key.id);
	await vlad.hears("ana online", (m) => m.kind === "online" && m.ids.length === 2);
	await vlad.send(204, "PUT", `${path}/members`, document("members", list, key));
	await ana.hears("the new list", (m) => m.kind === "room" && m.doc.type === "members");
	done("vlad writes ana into the list, and ana gets it at once");

	Object.assign(list, { version: 3, members: [member(vlad)], removed: [ana.id] });
	await vlad.send(204, "PUT", `${path}/members`, document("members", list, key));
	await ana.hears("the end", (m) => m.kind === "closed" && m.room === key.id);
	await vlad.hears("ana gone", (m) => m.kind === "online" && m.ids.length === 1);
	await vlad.send(204, "PUT", `${path}/rules`, document("rules", { ...rules, version: 2, name: "cabin" }, key));
	await vlad.hears("the new rules", (m) => m.kind === "room" && m.doc.type === "rules");
	if (ana.messages.length) throw new Error("ana still hears of the room");
	await ana.send(404, "GET", path);
	await ana.send(410, "POST", "/v1/join", { join });
	done("vlad removes ana, who hears nothing more and cannot come back");

	const overview = await vlad.send(200, "GET", "/v1/admin/rooms");
	if (overview.rooms[0]?.online.length !== 1) throw new Error("the overview is wrong");
	await vlad.send(204, "DELETE", path);
	await vlad.hears("the end", (m) => m.kind === "closed");
	await vlad.send(404, "GET", path);
	done("vlad sees the overview and deletes the room");
	for (const device of [vlad, ana]) device.ws.close();
}

const [alan, vlad] = [newKey(), new Device("vlad")];
rmSync(state, { recursive: true, force: true });
const server = spawn(
	process.execPath,
	[
		`${root}node_modules/wrangler/bin/wrangler.js`, "dev", "--local", "--ip", "127.0.0.1", "--port", String(PORT),
		"--persist-to", state, "--show-interactive-dev-session=false", "--log-level", "error",
		"--var", `ALAN_KEY:${alan.id}`, "--var", `ADMIN_IDS:${vlad.id}`,
		"--var", `ADDRESS_KEY:${randomBytes(32).toString("hex")}`,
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
	await life(alan, vlad);
	console.log(`All good, with ${requests} signed requests.`);
} catch (error) {
	console.error(`FAILED: ${error.message}`);
	process.exitCode = 1;
} finally {
	server.kill();
	await stopped;
}
