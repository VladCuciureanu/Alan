import { expect, it, vi } from "vitest";
// @ts-expect-error plain JavaScript, which runs without a build
import { newSetup, setupLink, waitForDesk } from "../../scripts/link.mjs";
import vectors from "../vectors.json";

it("makes the setup link of crates/core, and the setting that belongs to it", () => {
	const { id, secret } = vectors.keys.find((key) => key.name === "setup")!;
	const { desk } = vectors.codes;
	expect(setupLink(desk.id, Buffer.from(secret, "hex"), desk.address)).toBe(vectors.codes.others.find((code) => code.kind === "setup")!.link);
	expect(newSetup(Buffer.from(secret, "hex"), 1000).setting).toBe(`${id}.4600`);
	expect(newSetup().setting).not.toBe(newSetup().setting);
});

it("waits until the front desk knows the new link", async () => {
	const { id: desk } = vectors.codes.desk;
	const { setting } = newSetup();
	const answers = [{ desk, owned: false }, { desk, owned: false, setup: "0".repeat(64) }, { desk, owned: false, setup: setting.split(".")[0] }];
	vi.stubGlobal("fetch", async () => Response.json(answers.length > 1 ? answers.shift() : answers[0]));
	const address = "https://desk.example.com";
	expect(await waitForDesk(address, 10, setting)).toEqual({ desk, owned: false });
	expect(answers).toHaveLength(1);
	answers[0] = { desk, owned: true };
	expect(await waitForDesk(address, 10, setting)).toEqual({ desk, owned: true });
	vi.unstubAllGlobals();
});
