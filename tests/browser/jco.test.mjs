import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { browsers, cli, referenceEnv, run, serve, stage } from "./runner.mjs";

const fixture = "tests/browser/package";
test("separate Jco CLI route executes a Suss component", { timeout: 420_000 }, async t => {
  const dir = await stage(t);
  const component = join(dir, "library.wasm");
  run(cli, ["compile", "-n", "counter", "-w", "world.wit", "-o", component], fixture, referenceEnv);
  const dist = join(dir, "direct");
  run(cli, ["compile", "--target", "browser", "-n", "counter", "-o", dist], fixture);
  const manifest = JSON.parse(await readFile(join(dist, "suss-package.json")));
  assert.equal(createHash("sha256").update(await readFile(component)).digest("hex"), manifest.component);
  run("jco", ["transpile", component, "--bindgen-enable-wasm-exnref", "--instantiation", "async", "-o", "optional"], dir);
  await browsers(t, await serve(t, dir), async page => {
    assert.deepEqual(await page.evaluate(async () => {
      const { instantiate } = await import("/optional/library.js");
      const lib = await instantiate(path => WebAssembly.compileStreaming(fetch("/optional/" + path)), {});
      try { return [lib.nextId(9007199254740993n), lib.echo("λ🚲"), lib.tick(), lib.tick()]; } finally { lib._util.stop(); }
    }), [9007199254740994n, "λ🚲", 1, 2]);
  });
});
