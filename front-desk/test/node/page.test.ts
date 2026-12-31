import { expect, it } from "vitest";
import vectors from "../vectors.json";
import { linkPage } from "../../src/page";

/** Runs in Node, because the Workers runtime makes no code out of text: what the page's script does with a code. */
async function show(hash: string, language = "en") {
	const html = await linkPage(new Request("https://alan.test/i", { headers: { "Accept-Language": language } }), "").text();
	const script = /<script nonce="[^"]+">([^]+)<\/script>/.exec(html)![1];
	const make = (textContent: string) => ({ textContent, hidden: true, href: "", onclick: null });
	const byId: Record<string, ReturnType<typeof make>> = {};
	const parts = [...html.matchAll(/data-kind="(\d)" hidden>([^<]+)</g)].map(([, kind, text]) => ({ kind, ...make(text) }));
	const document = {
		title: "Alan",
		getElementById: (id: string) => (byId[id] ??= make("")),
		querySelectorAll: (query: string) => parts.filter(({ kind }) => query === `[data-kind='${kind}']`),
	};
	new Function("document", "location", "navigator", "addEventListener", script)(document, { hash }, {}, () => {});
	const shown = parts.filter((part) => !part.hidden);
	return { title: document.title, kinds: [...new Set(shown.map((part) => part.kind))], count: shown.length, byId };
}

const other = (kind: string) => vectors.codes.others.find((code) => code.kind === kind)!.code;
it.each([
	["invite", vectors.codes.invite, "0", "You are invited to Alan"],
	["pass", other("pass"), "2", "You have a pass for Alan"],
	["setup", other("setup"), "3", "Set up your front desk"],
	["backup of a room", vectors.codes.backup_of_room_key, "4", "Backup of a room"],
	["backup of an owner", other("owner_backup"), "5", "Backup of a front desk"],
])("says the right thing for a code of the kind: %s", async (_, code, kind, title) => {
	for (const typed of [code, code.toLowerCase(), code.replaceAll("0", "O"), code.replaceAll("1", "l")]) {
		const { byId, ...page } = await show(`#${typed}`);
		expect(page).toEqual({ title, kinds: [kind], count: 3 });
		expect([byId.steps.hidden, byId.open.href, byId.missing]).toEqual([false, `alan://join#${typed}`, undefined]);
	}
	expect((await show(`#${code}`, "ro")).title).not.toBe(title);
});

it.each(["", "#", "#abc", `#${"Z".repeat(200)}`, `#"><script>${"A".repeat(30)}`, `#${"0".repeat(1001)}`])("does nothing with %s", async (hash) => {
	const { title, count, byId } = await show(hash);
	expect([title, count, byId.steps, byId.open, byId.missing.hidden]).toEqual(["Alan", 0, undefined, undefined, false]);
});
