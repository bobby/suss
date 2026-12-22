import { initialize, type ImportObject } from "./pkg/index.js";

const imports: ImportObject = {
  "suss:browser-fixture/host@1.0.0": { async increment(n) { return n + 1n; } }
};
const app = await initialize(imports);
const pending: Promise<bigint> = app.run(41n);
// @ts-expect-error this world requires a host implementation
initialize();
