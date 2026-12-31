const HEX = /^[0-9a-f]*$/;
const encoder = new TextEncoder();

export const isHex = (value: unknown, bytes: number): value is string =>
	typeof value === "string" && value.length === bytes * 2 && HEX.test(value);

export function fromHex(hex: string): Uint8Array<ArrayBuffer> {
	const out = new Uint8Array(hex.length / 2);
	for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
	return out;
}

export const toHex = (bytes: ArrayBuffer | Uint8Array): string =>
	Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");

export const sha256Hex = async (data: BufferSource): Promise<string> =>
	toHex(await crypto.subtle.digest("SHA-256", data));

const P = (1n << 255n) - 19n;
const TOP = 1n << 255n;

// The y coordinates of the eight points of small order. The sign of x does not matter.
const SMALL_ORDER = new Set([
	0n,
	1n,
	P - 1n,
	littleEndian(fromHex("26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05")),
	littleEndian(fromHex("c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a")),
]);

function littleEndian(bytes: Uint8Array): bigint {
	return BigInt("0x" + toHex(Uint8Array.from(bytes).reverse()));
}

/** Refuses an encoded point that is not canonical or has small order. BoringSSL accepts both. */
function strictPoint(bytes: Uint8Array): boolean {
	const y = littleEndian(bytes) % TOP;
	return y < P && !SMALL_ORDER.has(y);
}

/** Strict Ed25519: WebCrypto checks S < L and the equation, this adds what verify_strict asks for on top. */
export async function verify(key: string, signature: string, message: Uint8Array<ArrayBuffer>): Promise<boolean> {
	if (!isHex(key, 32) || !isHex(signature, 64)) return false;
	const keyBytes = fromHex(key);
	const sigBytes = fromHex(signature);
	if (!strictPoint(keyBytes) || !strictPoint(sigBytes.subarray(0, 32))) return false;
	try {
		const imported = await crypto.subtle.importKey("raw", keyBytes, { name: "Ed25519" }, false, ["verify"]);
		return await crypto.subtle.verify({ name: "Ed25519" }, imported, sigBytes, message);
	} catch {
		return false;
	}
}

export function prefixed(prefix: string, body: Uint8Array): Uint8Array<ArrayBuffer> {
	const head = encoder.encode(prefix);
	const out = new Uint8Array(head.length + body.length);
	out.set(head);
	out.set(body, head.length);
	return out;
}

/** The `n`th address of a device, as in crates/core/src/addresses.rs. */
export async function address(id: string, n: number): Promise<string> {
	const text = prefixed("alan/v1/address\0", new Uint8Array([...fromHex(id), n]));
	const number = new DataView(await crypto.subtle.digest("SHA-256", text)).getUint32(0) % (254 * 254);
	return `10.213.${1 + Math.floor(number / 254)}.${1 + (number % 254)}`;
}

/** What an invite's key signs so that a device may register. */
export const deviceMessage = (id: string) => prefixed("alan/v1/device\0", fromHex(id));

/** What a device signs to enter a room itself, so that nobody can enter another one. */
export const joiningMessage = (room: string, invite: string, id: string) =>
	prefixed("alan/v1/joining\0", fromHex(room + invite + id));

/** What this front desk signs to prove its key to a device. `nonce` is that of the request. */
export const helloMessage = (id: string, nonce: string) => prefixed("alan/v3/desk\0", fromHex(id + nonce));

/** What a room's key signs so that a device may have the room's documents. */
export const restoreMessage = (id: string) => prefixed("alan/v3/restore\0", fromHex(id));

/** What the key of a pass signs for one device and one front desk. */
export const passMessage = (desk: string, id: string) => prefixed("alan/v3/pass\0", fromHex(desk + id));

/** What the setup key signs: for the device that shows it, and for the key that becomes the owner's. */
export const setupMessage = (desk: string, id: string) => prefixed("alan/v3/setup\0", fromHex(desk + id));
export const newOwnerMessage = (desk: string, owner: string) => prefixed("alan/v3/new-owner\0", fromHex(desk + owner));

/** What the owner key signs so that a device may act as owner. */
export const ownerMessage = (desk: string, id: string) => prefixed("alan/v3/owner\0", fromHex(desk + id));

/** Names a set of open invites, each with the device that joined with it. */
export async function openHash(invites: [invite: string, joined: string | null][]): Promise<string> {
	const all = [...invites].sort(([a], [b]) => (a < b ? -1 : 1)).map(([invite, joined]) => invite + (joined ?? "00".repeat(32)));
	return sha256Hex(prefixed("alan/v3/open\0", fromHex(all.join(""))));
}

/** `host`: where it goes, so that no other front desk can pass it on and be this device here. */
export const requestMessage = (method: string, host: string, path: string, time: string, nonce: string, bodyHash: string) =>
	encoder.encode(`alan/v3/request\0${method}\n${host}\n${path}\n${time}\n${nonce}\n${bodyHash}`);
