import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";
import { ADMIN, ALAN } from "./test/keys.ts";

// The public halves are computed here, so that no key has to be written into a file.
export default defineConfig({
	plugins: [
		cloudflareTest(async () => ({
			wrangler: { configPath: "./wrangler.jsonc" },
			miniflare: {
				bindings: {
					ALAN_KEY: await ALAN.id(),
					ADMIN_IDS: await ADMIN.id(),
					RELAY_URL: "https://relay.example",
					DOWNLOAD_URL: "https://downloads.example/alan.exe?a=1&b=2",
				},
			},
		})),
	],
	// Generous, for a PC that compiles something else at the same time.
	test: { testTimeout: 60_000, include: ["test/**/*.test.ts"] },
});
