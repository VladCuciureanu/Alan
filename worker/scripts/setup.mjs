// Puts this front desk on Cloudflare and prints the link that makes you its owner, or updates one that has an owner.
//
//     npm run setup                       at an address of workers.dev
//     npm run setup -- desk.example.com   at a domain that is at Cloudflare
//     npm run setup -- --local 8791       on this PC only, to try it out, until Ctrl+C
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { newSetup, setupLink, waitForDesk } from "./link.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const fail = (text) => {
	console.error(text);
	process.exit(1);
};

function wrangler(args, env = {}) {
	const all = [`${root}node_modules/wrangler/bin/wrangler.js`, ...args];
	const child = spawn(process.execPath, all, { cwd: root, stdio: "inherit", env: { ...process.env, WRANGLER_SEND_METRICS: "false", ...env } });
	return { child, ended: new Promise((done) => child.once("exit", (code) => done(code ?? 1))) };
}

/** Answers with the address. */
async function deploy(domain, setting) {
	const folder = mkdtempSync(join(tmpdir(), "alan-"));
	const output = join(folder, "output");
	try {
		const args = ["deploy", "--var", `SETUP:${setting}`, ...(domain ? ["--domain", domain] : [])];
		if (await wrangler(args, { WRANGLER_OUTPUT_FILE_PATH: output }).ended) fail("Nothing was set up. See above for the reason.");
		if (domain) return `https://${domain}`;
		const targets = readFileSync(output, "utf8").trim().split("\n").flatMap((line) => JSON.parse(line).targets ?? []);
		const found = targets.map((target) => /https:\/\/[a-z0-9.-]+\.workers\.dev/.exec(target)?.[0]).find(Boolean);
		return found ?? fail("It is there, but its address is not known. Run this again with a domain.");
	} finally {
		rmSync(folder, { recursive: true, force: true });
	}
}

function tell({ desk, owned }, secret, address) {
	if (owned) return console.log(`\nThe front desk at ${address} has an owner, and is up to date.`);
	console.log(`
The front desk runs at ${address}. This link makes you its owner:

${setupLink(desk, secret, address)}

Open it on your own PC, or paste it into Alan. It works once and for an hour. Give it to nobody.
If the hour is over, run this again.`);
}

const [first, port = "8791", ...more] = process.argv.slice(2);
const local = first === "--local";
if (more.length || (!local && process.argv.length > 3) || !/^\d{1,5}$/.test(port)) fail("Usage: npm run setup -- [domain | --local [port]]");
if (first && !local && !/^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z][a-z0-9-]*$/.test(first)) {
	fail("Give the domain alone and in small letters, such as desk.example.com");
}

const { secret, setting } = newSetup();
if (local) {
	const address = `http://127.0.0.1:${port}`;
	const { child, ended } = wrangler(["dev", "--local", "--ip", "127.0.0.1", "--port", port, "--var", `SETUP:${setting}`]);
	const about = await waitForDesk(address, 60, () => child.exitCode === null);
	if (!about) {
		child.kill();
		fail("The front desk does not answer.");
	}
	tell(about, secret, address);
	process.exitCode = await ended;
} else {
	const address = await deploy(first, setting);
	console.log(`Waiting for ${address} ...`);
	const about = await waitForDesk(address, 600);
	if (!about) fail(`${address} does not answer yet. A new domain can take longer; then run this again.`);
	tell(about, secret, address);
}
