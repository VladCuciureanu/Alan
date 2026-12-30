import { expect, it } from "vitest";
// @ts-expect-error plain JavaScript, which runs without a build
import { options } from "../../scripts/options.mjs";

it("sets up the first front desk, one beside it, or one on this PC", () => {
	expect(options([])).toEqual({});
	expect(options(["desk.example.com"])).toEqual({ domain: "desk.example.com" });
	expect(options(["--name", "alan-trial"])).toEqual({ name: "alan-trial" });
	expect(options(["--name", "alan-trial", "desk.example.com"])).toEqual({ name: "alan-trial", domain: "desk.example.com" });
	expect(options(["--local"])).toEqual({ local: "8791" });
	expect(options(["--local", "8800"])).toEqual({ local: "8800" });
});

it("changes nothing when a name got lost or makes no sense", () => {
	const wrong = [["--name"], ["--name", ""], ["--name", "Trial"], ["--name", "a_b"], ["--name", "a", "b"], ["--name", "a", "b.example", "c"],
		["alan-trial"], ["a.example", "b.example"], ["Desk.example"], ["--local", "x"], ["--local", "1", "2"], ["--trial"]];
	for (const given of wrong) expect(options(given), given.join(" ")).toBeNull();
	expect(options([], { npm_config_name: "alan-trial" })).toBeNull();
	expect(options(["alan-trial"], { npm_config_name: "true" })).toBeNull();
});
