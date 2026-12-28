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
					DOWNLOAD_URL: "https://downloads.example/alan.exe?a=1&b=2",
				},
			},
		})),
	],
	test: { include: ["test/**/*.test.ts"] },
});
