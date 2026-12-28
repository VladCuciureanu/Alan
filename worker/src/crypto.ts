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

/** What an invite's key signs so that a device may register. */
export const deviceMessage = (id: string) => prefixed("alan/v1/device\0", fromHex(id));

/** What a device signs to enter a room itself, so that nobody can enter another one. */
export const joiningMessage = (room: string, invite: string, id: string, ip: string) =>
	prefixed("alan/v1/joining\0", new Uint8Array([...fromHex(room + invite + id), ...ip.split(".").map(Number)]));

export const requestMessage = (method: string, path: string, time: string, nonce: string, bodyHash: string) =>
	encoder.encode(`alan/v1/request\0${method}\n${path}\n${time}\n${nonce}\n${bodyHash}`);
