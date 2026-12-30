import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";
import { SETUP } from "./test/keys.ts";

// The public halves are computed here, so that no key has to be written into a file.
const workers = cloudflareTest(async () => ({
	wrangler: { configPath: "./wrangler.jsonc" },
	miniflare: {
		bindings: {
			SETUP: `${await SETUP.id()}.${Math.floor(Date.now() / 1000) + 3600}`,
			RELAY_URL: "https://relay.example",
			DOWNLOAD_URL: "https://downloads.example/alan.exe?a=1&b=2",
		},
	},
}));

// Generous, for a PC that compiles something else at the same time.
const testTimeout = 60_000;

export default defineConfig({
	test: {
		projects: [
			{ plugins: [workers], test: { name: "worker", testTimeout, include: ["test/*.test.ts"] } },
			{ test: { name: "node", testTimeout, include: ["test/node/*.test.ts"] } },
		],
	},
});
