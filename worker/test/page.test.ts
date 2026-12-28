import { exports } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import vectors from "./vectors.json";
import { invitePage } from "../src/page";

const get = async (language?: string) => {
	const headers: Record<string, string> = language ? { "Accept-Language": language } : {};
	const response = await exports.default.fetch(new Request("https://alan.test/i", { headers }));
	return { response, html: await response.text() };
};

describe("the invite page", () => {
	it("allows only its own script and style, and connects to nothing", async () => {
		const { response, html } = await get();
		const policy = response.headers.get("Content-Security-Policy")!;
		expect(policy).toMatch(/^default-src 'none'; style-src 'nonce-[^']{24}'; script-src 'nonce-[^']{24}'; base-uri 'none'/);
		expect(policy).not.toMatch(/unsafe|http|\*/);
		expect(response.headers.get("Referrer-Policy")).toBe("no-referrer");
		expect(html).not.toMatch(/<(script|img|link|iframe)[^>]*(src|href)=/);
		expect(html).not.toMatch(/fetch\(|XMLHttp|sendBeacon|innerHTML/);
		expect((await get()).response.headers.get("Content-Security-Policy")).not.toBe(policy);
	});

	it.each([
		[undefined, "en"],
		["ro-RO,ro;q=0.9,en;q=0.8", "ro"],
		["en-GB,ro;q=0.5", "en"],
		["de,ro;q=0.3", "ro"],
		["de", "en"],
		["constructor", "en"],
	])("speaks the browser's language: %s", async (header, lang) => {
		expect((await get(header)).html).toContain(`<html lang="${lang}">`);
	});

	it("takes the download address from the setting, if it is one", async () => {
		expect((await get()).html).toContain('href="https://downloads.example/alan.exe?a=1&#38;b=2"');
		const page = (url: string) => invitePage(new Request("https://alan.test/i"), url).text();
		for (const url of ["", "javascript:alert(1)", "http://plain.example"]) expect(await page(url)).not.toContain("Download Alan");
		expect(await page('https://a.example/"><script>')).not.toContain('"><script>');
	});

	it("recognises the codes of crates/core", async () => {
		const pattern = /good=\/(.+?)\/\.test/.exec((await get()).html)![1];
		expect(vectors.codes.invite).toMatch(new RegExp(pattern));
		expect(vectors.codes.link).toBe(`https://alan.example/i#${vectors.codes.invite}`);
		expect('"><script>alert(1)</script>-----').not.toMatch(new RegExp(pattern));
	});
});
