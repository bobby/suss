import { test } from "node:test";
import assert from "node:assert/strict";
import { copyFile, cp, readFile } from "node:fs/promises";
import { join } from "node:path";
import { browsers, cli, run, serve, stage } from "./runner.mjs";

const fixture = "tests/browser/package";
test("distributable ESM, declarations, isolation and mixed deployments", { timeout: 480_000 }, async t => {
  const dir = await stage(t);
  const dist = join(dir, "dist");
  run(cli, ["compile", "--target", "browser", "-n", "counter", "-o", dist], fixture);
  await copyFile(join(fixture, "consumer.ts"), join(dir, "consumer.ts"));
  run("tsc", ["--strict", "--noEmit", "--target", "es2022", "--module", "esnext",
    "--moduleResolution", "bundler", "consumer.ts"], dir);
  const manifest = JSON.parse(await readFile(join(dist, "suss-package.json")));
  assert.ok(Object.keys(manifest.modules).length > 0);
  for (const file of ["LICENSE-MIT", "LICENSE-APACHE", "LICENSE-EPL", "NOTICE", "licenses/NOTICE"]) {
    assert.ok((await readFile(join(dist, file))).length);
  }
  const url = await serve(t, dir);
  await browsers(t, url, async page => {
    const requests = [];
    page.on("request", r => requests.push(r.url()));
    await page.evaluate(async () => { window.pkg = await import("/dist/index.js"); });
    assert.deepEqual(requests, [url + "/dist/index.js"]);
    const observed = await page.evaluate(async () => {
      const a = await pkg.initialize();
      const b = await pkg.initialize();
      try {
        return [a.tick(), a.tick(), b.tick(), a.echo("λ🚲"), a.nextId(9007199254740993n),
          a.echo(""), a.echo("\ufeffa\0"), a.nextId(9223372036854775808n)];
      } finally { a._util.stop(); b._util.stop(); }
    });
    assert.deepEqual(observed, [1, 2, 1, "λ🚲", 9007199254740994n,
      "", "\ufeffa\0", 9223372036854775809n]);
    for (const [method, arg, kind] of [["nextId", -1n, "u64"], ["nextId", 1, "u64"], ["echo", "\ud800", "string"]]) {
      await assert.rejects(page.evaluate(async ([method, arg]) => {
        const lib = await pkg.initialize();
        try { lib[method](arg); } finally { lib._util.stop(); }
      }, [method, arg]), new RegExp("Expected WIT " + kind));
    }

    for (const key of ["runtimeAbi", "compiler", "format"]) {
      await page.route("**/suss-package.json", route => route.fulfill({ json: { ...manifest, [key]: -1 } }));
      await assert.rejects(page.evaluate(() => pkg.initialize()), new RegExp(key));
      await page.unroute("**/suss-package.json");
    }
    const asset = "**/" + Object.keys(manifest.modules)[0];
    await page.route(asset, route => route.fulfill({ body: "wrong module" }));
    await assert.rejects(page.evaluate(() => pkg.initialize()), /module mismatch/);
    await page.unroute(asset);
    await page.route(asset, route => route.fulfill({ status: 404 }));
    await assert.rejects(page.evaluate(() => pkg.initialize()), /404/);
  });
});

test("project resolves a versioned asynchronous host interface", { timeout: 420_000 }, async t => {
  const dir = await stage(t);
  await cp(join(fixture, "async"), dir, { recursive: true });
  run(cli, ["check", "--world", ":app"], dir);
  await assert.rejects(readFile(join(dir, "pkg", "index.js")), { code: "ENOENT" });
  run(cli, ["compile", "--world", ":app"], dir);
  run("tsc", ["--strict", "--noEmit", "--target", "es2022", "--module", "esnext",
    "--moduleResolution", "bundler", "consumer.ts"], dir);
  await browsers(t, await serve(t, dir), async page => {
    await assert.rejects(page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      return initialize({ "suss:browser-fixture/host@0.9.0": {} });
    }), /Missing Suss host capability suss:browser-fixture\/host@1\.0\.0/);
    const result = await page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      const instance = await initialize({
        "suss:browser-fixture/host@1.0.0": {
          async increment(value) {
            await new Promise(resolve => setTimeout(resolve, 1));
            return value + 1n;
          }
        }
      });
      try { return await instance.run(9007199254740993n); }
      finally { instance._util.stop(); }
    });
    assert.equal(result, 9007199254740994n);
  });
});
