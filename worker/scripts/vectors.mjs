// Takes over the test vectors of alan-core when this repository is checked out inside `alan`. They are written there.
import { copyFileSync, existsSync } from "node:fs";

const source = new URL("../../crates/core/tests/vectors.json", import.meta.url);
if (existsSync(source)) copyFileSync(source, new URL("../test/vectors.json", import.meta.url));
