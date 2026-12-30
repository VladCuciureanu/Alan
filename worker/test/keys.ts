const PKCS8 = "302e020100300506032b657004220420";
export const hex = (bytes: ArrayBuffer | Uint8Array) =>
	Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");
const unhex = (text: string) => Uint8Array.from(text.match(/../g)!, (b) => parseInt(b, 16));

/** A key made from a seed of repeated bytes, as in the tests of crates/core. For tests only. */
export class Key {
	private pair?: Promise<{ key: CryptoKey; id: string }>;
	constructor(readonly seed: string) {}

	private load() {
		return (this.pair ??= (async () => {
			const key = await crypto.subtle.importKey("pkcs8", unhex(PKCS8 + this.seed), { name: "Ed25519" }, true, ["sign"]);
			const jwk = (await crypto.subtle.exportKey("jwk", key)) as { x: string };
			const raw = atob(jwk.x.replace(/-/g, "+").replace(/_/g, "/"));
			return { key, id: hex(Uint8Array.from(raw, (c) => c.charCodeAt(0))) };
		})());
	}
	id = async () => (await this.load()).id;
	sign = async (message: Uint8Array<ArrayBuffer>) =>
		hex(await crypto.subtle.sign({ name: "Ed25519" }, (await this.load()).key, message));
}

export const testKey = (n: number) => new Key(n.toString(16).padStart(2, "0").repeat(32));
export const randomKey = () => new Key(hex(crypto.getRandomValues(new Uint8Array(32))));

/** Of the front desk. */
export const OWNER = testKey(0x30);
export const SETUP = testKey(0x32);
/** Of the device that counts as owner. */
export const ADMIN = testKey(0x33);
