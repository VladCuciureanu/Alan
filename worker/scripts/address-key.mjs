// Makes the address key: node scripts/address-key.mjs <file>. Shows the public half only.
import { generateKeyPairSync } from "node:crypto";
import { writeFileSync } from "node:fs";

const file = process.argv[2];
if (!file) {
	console.error("Say where to write the key: node scripts/address-key.mjs <file>");
	process.exit(1);
}
const { privateKey, publicKey } = generateKeyPairSync("ed25519");
const seed = privateKey.export({ format: "der", type: "pkcs8" }).subarray(-32).toString("hex");
// Never over an existing file: without the old key all addresses would have to be signed again.
writeFileSync(file, `${JSON.stringify({ ADDRESS_KEY: seed })}\n`, { flag: "wx", mode: 0o600 });
console.log(`Written to ${file}. Public half, for the app:`);
console.log(publicKey.export({ format: "der", type: "spki" }).subarray(-32).toString("hex"));
