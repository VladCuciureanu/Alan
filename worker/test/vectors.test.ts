import { describe, expect, it } from "vitest";
import vectors from "./vectors.json";
import { addressMessage, deviceMessage, fromHex, prefixed, requestMessage, sha256Hex, signerOf, toHex, verify } from "../src/crypto";
import { address, label, MAX_ENVELOPE, open, openBytes, relay, type Type, visible } from "../src/docs";
import { Refused } from "../src/errors";
import { signText } from "./helpers";
import { ADDRESS, testKey } from "./keys";

const bytes = (text: string) => new TextEncoder().encode(text);
const passes = (check: () => unknown) => {
	try {
		check();
		return true;
	} catch (error) {
		expect(error).toBeInstanceOf(Refused);
		return false;
	}
};
const reason = (promise: Promise<unknown>) =>
	promise.then(
		() => "accepted",
		(error) => (error instanceof Refused ? error.reason : String(error)),
	);

/** The type that the text claims, as the Worker takes it from the route. */
function claimed(text: string): Type {
	try {
		const { type } = JSON.parse(text) as { type: Type };
		return ["registry", "room", "rules", "members", "invite", "join"].includes(type) ? type : "room";
	} catch {
		return "room";
	}
}

describe("the vectors of crates/core", () => {
	it("knows every part of the file", () => {
		expect(Object.keys(vectors).sort()).toEqual(
			["about", "address_proofs", "addresses", "codes", "display_name_refused_ranges", "display_names", "keys", "max_envelope_bytes", "names", "now", "refused", "registration_proofs", "relays", "request", "rights", "sequences", "valid"],
		);
		expect(vectors.max_envelope_bytes).toBe(MAX_ENVELOPE);
	});

	it.each(vectors.valid)("accepts $name", async ({ envelope, payload }) => {
		const doc = await open(envelope.type as Type, envelope);
		expect(doc.body).toEqual(payload);
	});

	it.each(vectors.refused)("refuses $name", async ({ envelope_text, reason: expected }) => {
		expect(await reason(openBytes(claimed(envelope_text), bytes(envelope_text)))).toBe(expected);
	});

	const lists: [string, { text: string; ok: boolean }[], (v: string) => void][] = [
		["names", vectors.names, label],
		["display names", vectors.display_names, (v) => visible(v, 32)],
		["addresses", vectors.addresses, address],
		["relays", vectors.relays, relay],
	];
	it.each(lists)("agrees on %s", (_, list, check) => {
		for (const { text, ok } of list) expect([text, passes(() => check(text))]).toEqual([text, ok]);
	});

	it("refuses exactly the listed characters in display names", () => {
		const refused = (c: number) => vectors.display_name_refused_ranges.some(([a, b]) => a <= c && c <= b);
		const wrong = [];
		for (let c = 0; c <= 0x10ffff; c++) {
			if (c >= 0xd800 && c <= 0xdfff) continue;
			const ok = c !== 0x20 && !refused(c);
			if (passes(() => visible(String.fromCodePoint(c), 32)) !== ok) wrong.push(c.toString(16));
		}
		expect(wrong).toEqual([]);
	});

	it("derives the same keys", async () => {
		for (const { secret, id } of vectors.keys) expect(await testKey(parseInt(secret.slice(0, 2), 16)).id()).toBe(id);
	});

	it.each(vectors.registration_proofs)("agrees on the proof of a new device: $name", async ({ device, invite, proof, ok }) => {
		expect(await verify(invite, proof, deviceMessage(device))).toBe(ok);
	});

	it.each(vectors.address_proofs)("agrees on an address: $name", async ({ device, ip, ip_sig, ok }) => {
		expect(await verify(await ADDRESS.id(), ip_sig, addressMessage(device, ip))).toBe(ok);
	});

	it("signs an address exactly as crates/core does", async () => {
		const { device, ip, ip_sig } = vectors.address_proofs.find((p) => p.ok)!;
		const signer = (await signerOf(ADDRESS.seed))!;
		expect(signer.id).toBe(vectors.keys.find((k) => k.name === "address")!.id);
		expect(await signer.sign(addressMessage(device, ip))).toBe(ip_sig);
	});

	it("agrees on signed requests", async () => {
		const { method, path, body, headers } = vectors.request;
		const message = requestMessage(method, path, headers["Alan-Time"], headers["Alan-Nonce"], await sha256Hex(bytes(body)));
		expect(await verify(headers["Alan-Id"], headers["Alan-Sig"], message)).toBe(true);
	});
});

describe("own cases", () => {
	const L = 2n ** 252n + 27742317777372353535851937790883648493n;
	const little = (n: bigint) => toHex(fromHex(n.toString(16).padStart(64, "0")).reverse());

	it("refuses all keys and R of small order, in every encoding", async () => {
		const p = 2n ** 255n - 19n;
		const order8 = [
			"26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
			"c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
		];
		const encoded = [0n, 1n, p - 1n, p, p + 1n].map(little).concat(order8);
		for (const y of encoded) {
			for (const sign of [0, 0x80]) {
				const raw = fromHex(y);
				raw[31] |= sign;
				const point = toHex(raw);
				// Among many messages, some would pass a check that only looks at the equation.
				for (let i = 0; i < 16; i++) {
					expect(await verify(point, point + "00".repeat(32), bytes(`m${i}`))).toBe(false);
				}
			}
		}
	});

	it("proves that WebCrypto alone would accept a key of small order", async () => {
		const identity = fromHex("01" + "00".repeat(31));
		const key = await crypto.subtle.importKey("raw", identity, { name: "Ed25519" }, false, ["verify"]);
		const sig = fromHex("01" + "00".repeat(63));
		expect(await crypto.subtle.verify({ name: "Ed25519" }, key, sig, bytes("anything"))).toBe(true);
		expect(await verify(toHex(identity), toHex(sig), bytes("anything") as Uint8Array<ArrayBuffer>)).toBe(false);
	});

	it("refuses S + L", async () => {
		const message = prefixed("alan", bytes("text"));
		const sig = await testKey(1).sign(message);
		expect(await verify(await testKey(1).id(), sig, message)).toBe(true);
		const s = BigInt("0x" + toHex(fromHex(sig.slice(64)).reverse()));
		expect(await verify(await testKey(1).id(), sig.slice(0, 64) + little(s + L), message)).toBe(false);
	});

	const room = async (json: string) => reason(open("room", await signText("room", json, testKey(0x10))));
	it.each([
		["a repeated key", (r: string, c: string) => `{"room":"${r}","version":1,"version":1,"created_by":"${c}"}`],
		["a repeated key written with an escape", (r: string, c: string) => `{"room":"${r}","version":1,"v\\u0065rsion":1,"created_by":"${c}"}`],
		["1.0", (r: string, c: string) => `{"room":"${r}","version":1.0,"created_by":"${c}"}`],
		["1e0", (r: string, c: string) => `{"room":"${r}","version":1e0,"created_by":"${c}"}`],
		["-0", (r: string, c: string) => `{"room":"${r}","version":-0,"created_by":"${c}"}`],
		["a byte order mark", (r: string, c: string) => `\ufeff{"room":"${r}","version":1,"created_by":"${c}"}`],
		["__proto__", (r: string, c: string) => `{"room":"${r}","version":1,"created_by":"${c}","__proto__":{}}`],
	])("reads JSON as strictly as serde: %s", async (_, make) => {
		const [r, c] = [await testKey(0x10).id(), await testKey(1).id()];
		expect(await room(`{"room":"${r}","version":1,"created_by":"${c}"}`)).toBe("accepted");
		expect(await room(make(r, c))).toBe("bad_payload");
	});

	it("refuses half a surrogate pair", async () => {
		const [r, c] = [await testKey(0x10).id(), await testKey(1).id()];
		const join = `{"room":"${r}","invite":"${r}","id":"${c}","name":"a\\ud83c","ip":"10.213.1.1","ip_sig":"${"0".repeat(128)}","device_sig":"${"0".repeat(128)}"}`;
		expect(await reason(open("join", await signText("join", join, testKey(0x10))))).toBe("bad_payload");
	});

	it("refuses an envelope that is too large", async () => {
		const envelope = await signText("room", " ".repeat(1000), testKey(1));
		envelope.payload = "A".repeat(MAX_ENVELOPE);
		expect(await reason(open("room", envelope))).toBe("too_large");
	});
});
