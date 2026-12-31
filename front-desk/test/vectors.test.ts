import { describe, expect, it } from "vitest";
import vectors from "./vectors.json";
import {
	address,
	deviceMessage,
	fromHex,
	helloMessage,
	newOwnerMessage,
	openHash,
	ownerMessage,
	passMessage,
	prefixed,
	requestMessage,
	restoreMessage,
	setupMessage,
	sha256Hex,
	toHex,
	verify,
} from "../src/crypto";
import { isRelay, MAX_ENVELOPE, open, sealed, strictJson, type Type } from "../src/docs";
import { Refused } from "../src/errors";
import { signText } from "./helpers";
import { testKey } from "./keys";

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

/** As a document arrives alone. The Worker gets it inside of a request, and stores only its four parts. */
const read = async (text: string) => open(claimed(text), strictJson(bytes(text), "bad_envelope"));

/** The type that the text claims. */
function claimed(text: string): Type {
	try {
		const { type } = JSON.parse(text) as { type: Type };
		return ["registry", "pass", "room", "rules", "members", "invite", "join"].includes(type) ? type : "room";
	} catch {
		return "room";
	}
}

describe("the vectors of crates/core", () => {
	it("knows every part of the file", () => {
		expect(Object.keys(vectors).sort()).toEqual(
			["about", "addresses", "codes", "display_name_refused_ranges", "display_names", "front_desk", "keys", "max_envelope_bytes", "names", "now", "refused", "registration_proofs", "relays", "request", "rights", "sealing", "sequences", "valid"],
		);
		expect(vectors.max_envelope_bytes).toBe(MAX_ENVELOPE);
	});

	it.each(vectors.valid)("accepts $name", async ({ envelope, payload }) => {
		const doc = await open(envelope.type as Type, envelope);
		expect(doc.body).toEqual(payload);
	});

	it.each(vectors.refused)("refuses $name", async ({ envelope_text, reason: expected }) => {
		expect(await reason(read(envelope_text))).toBe(expected);
	});

	it("agrees on relays", () => {
		for (const { text, ok } of vectors.relays) expect([text, isRelay(text)]).toEqual([text, ok]);
	});

	it("agrees on what a front desk and a device show each other", async () => {
		const { hello, restore, open } = vectors.front_desk;
		expect(await verify(hello.desk, hello.sig, helloMessage(hello.device, hello.nonce))).toBe(true);
		expect(await verify(hello.desk, hello.sig, helloMessage(restore.room, hello.nonce))).toBe(false);
		expect(await verify(restore.room, restore.proof, restoreMessage(restore.device))).toBe(true);
		const { pass, setup, owner } = vectors.front_desk;
		expect(await verify(pass.pass, pass.proof, passMessage(pass.desk, pass.device))).toBe(true);
		expect(await verify(setup.setup, setup.proof, setupMessage(setup.desk, setup.device))).toBe(true);
		expect(await verify(setup.setup, setup.owner_proof, newOwnerMessage(setup.desk, setup.owner))).toBe(true);
		expect(await verify(owner.owner, owner.proof, ownerMessage(owner.desk, owner.device))).toBe(true);
		expect(await openHash((open.invites as [string, string | null][]).reverse())).toBe(open.hash);
		expect(await openHash([])).toBe(open.of_none);
	});

	it("knows the form of what it cannot read", () => {
		const kinds = { "rules/about": "about", "members/name": "name", "join/name": "name", "invite/label": "label", relay: "relay" } as const;
		for (const { kind, version, sealed: text } of vectors.sealing.texts) {
			const known = kinds[kind as keyof typeof kinds];
			expect(passes(() => sealed(known, text, version))).toBe(true);
			expect(passes(() => sealed(known, text, version + 1))).toBe(version > 0);
			if (version > 0) expect(passes(() => sealed(known, text, version - 1))).toBe(false);
			expect(passes(() => sealed(known, text.slice(4), version))).toBe(false);
		}
	});

	it("derives the same keys", async () => {
		for (const { secret, id } of vectors.keys) expect(await testKey(parseInt(secret.slice(0, 2), 16)).id()).toBe(id);
	});

	it.each(vectors.registration_proofs)("agrees on the proof of a new device: $name", async ({ device, invite, proof, ok }) => {
		expect(await verify(invite, proof, deviceMessage(device))).toBe(ok);
	});

	it("derives the same addresses", async () => {
		expect(vectors.addresses.length).toBeGreaterThan(5);
		for (const { id, n, ip } of vectors.addresses) expect(await address(id, n)).toBe(ip);
	});

	it("agrees on signed requests", async () => {
		const { method, host, path, body, headers } = vectors.request;
		const message = requestMessage(method, host, path, headers["Alan-Time"], headers["Alan-Nonce"], await sha256Hex(bytes(body)));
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
		["a repeated key", (r: string, c: string) => `{"format":3,"room":"${r}","version":1,"version":1,"created_by":"${c}"}`],
		["a repeated key written with an escape", (r: string, c: string) => `{"format":3,"room":"${r}","version":1,"v\\u0065rsion":1,"created_by":"${c}"}`],
		["1.0", (r: string, c: string) => `{"format":3,"room":"${r}","version":1.0,"created_by":"${c}"}`],
		["1e0", (r: string, c: string) => `{"format":3,"room":"${r}","version":1e0,"created_by":"${c}"}`],
		["-0", (r: string, c: string) => `{"format":3,"room":"${r}","version":-0,"created_by":"${c}"}`],
		["a byte order mark", (r: string, c: string) => `\ufeff{"format":3,"room":"${r}","version":1,"created_by":"${c}"}`],
		["2^53", (r: string, c: string) => `{"format":3,"room":"${r}","version":1,"created_by":"${c}","x":9007199254740992}`],
	])("reads JSON as strictly as serde: %s", async (_, make) => {
		const [r, c] = [await testKey(0x10).id(), await testKey(1).id()];
		expect(await room(`{"format":3,"room":"${r}","version":1,"created_by":"${c}"}`)).toBe("accepted");
		expect(await room(make(r, c))).toBe("bad_payload");
	});

	it("reads as deeply nested additions as crates/core", async () => {
		const [r, c] = [await testKey(0x10).id(), await testKey(1).id()];
		const nested = (n: number) => `{"format":3,"room":"${r}","version":1,"created_by":"${c}","x":${"[".repeat(n)}${"]".repeat(n)}}`;
		expect([await room(nested(126)), await room(nested(127))]).toEqual(["accepted", "bad_payload"]);
	});

	it("refuses half a surrogate pair", async () => {
		const [r, c] = [await testKey(0x10).id(), await testKey(1).id()];
		const join = `{"format":3,"room":"${r}","invite":"${r}","id":"${c}","name":"a\\ud83c","x":0,"device_sig":"${"0".repeat(128)}"}`;
		expect(await reason(open("join", await signText("join", join, testKey(0x10))))).toBe("bad_payload");
	});

	it("refuses an envelope that is too large", async () => {
		const envelope = await signText("room", " ".repeat(1000), testKey(1));
		envelope.payload = "A".repeat(MAX_ENVELOPE);
		expect(await reason(open("room", envelope))).toBe("too_large");
	});
});
