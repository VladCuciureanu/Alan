// Takes over the test vectors of alan-core if the rest of the repository is here: whoever hosts one may have only this folder. They are written there.
import { copyFileSync, existsSync } from "node:fs";

const source = new URL("../../crates/core/tests/vectors.json", import.meta.url);
if (existsSync(source)) copyFileSync(source, new URL("../test/vectors.json", import.meta.url));
