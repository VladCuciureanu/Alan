// The pair of keys that makes somebody the owner of a new front desk, and the link with its secret half. The code in the
// link is coded as in crates/core/src/code.rs.
import { createHash, createPrivateKey, createPublicKey, randomBytes } from "node:crypto";

const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const PKCS8 = Buffer.from("302e020100300506032b657004220420", "hex");
const HOUR = 3600;

/** `setting` is for the front desk, `secret` for the link only. */
export function newSetup(secret = randomBytes(32), now = Math.floor(Date.now() / 1000)) {
	const key = createPrivateKey({ key: Buffer.concat([PKCS8, secret]), format: "der", type: "pkcs8" });
	const id = createPublicKey(key).export({ format: "der", type: "spki" }).subarray(-32).toString("hex");
	return { secret, setting: `${id}.${now + HOUR}` };
}

export function setupLink(desk, secret, address) {
	const data = Buffer.concat([Buffer.from([0x33]), Buffer.from(desk, "hex"), secret, Buffer.from(address.replace("https://", ""))]);
	const sum = createHash("sha256").update("alan/v1/code\0").update(data).digest().subarray(0, 2);
	let bits = "";
	for (const byte of Buffer.concat([data, sum])) bits += byte.toString(2).padStart(8, "0");
	const digits = bits.match(/.{1,5}/g).map((five) => ALPHABET[parseInt(five.padEnd(5, "0"), 2)]);
	return `${address}/i#${digits.join("").match(/.{1,5}/g).join("-")}`;
}

/**
 * What the front desk at this address says of itself, once it answers and has an owner or knows this setting: after an update, the
 * version before can go on answering for a while. `running`: false gives up.
 */
export async function waitForDesk(address, seconds, setting, running = () => true) {
	for (const end = Date.now() + seconds * 1000; Date.now() < end && running(); ) {
		try {
			const answer = await fetch(`${address}/v1/desk`, { redirect: "error", signal: AbortSignal.timeout(5000) });
			const { desk, owned, setup } = await answer.json();
			if (/^[0-9a-f]{64}$/.test(desk) && (owned === true || setup === setting.split(".")[0])) return { desk, owned };
		} catch {
			// Not yet: a new address takes a while.
		}
		await new Promise((done) => setTimeout(done, 500));
	}
	return null;
}
