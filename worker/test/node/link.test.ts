import { expect, it } from "vitest";
// @ts-expect-error plain JavaScript, which runs without a build
import { newSetup, setupLink } from "../../scripts/link.mjs";
import vectors from "../vectors.json";

it("makes the setup link of crates/core, and the setting that belongs to it", () => {
	const { id, secret } = vectors.keys.find((key) => key.name === "setup")!;
	const { desk } = vectors.codes;
	expect(setupLink(desk.id, Buffer.from(secret, "hex"), desk.address)).toBe(vectors.codes.others.find((code) => code.kind === "setup")!.link);
	expect(newSetup(Buffer.from(secret, "hex"), 1000).setting).toBe(`${id}.4600`);
	expect(newSetup().setting).not.toBe(newSetup().setting);
});
