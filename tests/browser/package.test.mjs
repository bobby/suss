import { test } from "node:test";
import assert from "node:assert/strict";
import { copyFile, cp, mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { browsers, cli, run, serve, stage } from "./runner.mjs";

const fixture = "tests/browser/package";
test("distributable ESM, declarations, isolation and mixed deployments", { timeout: 480_000 }, async t => {
  const dir = await stage(t);
  const dist = join(dir, "dist");
  run(cli, ["compile", "--target", "browser", "-n", "counter", "-o", dist], fixture);
  // A real package can be rebuilt. An unrelated manifest confers no ownership.
  run(cli, ["compile", "--target", "browser", "-n", "counter", "-o", dist], fixture);
  const foreign = join(dir, "foreign");
  await mkdir(foreign);
  await writeFile(join(foreign, "suss-package.json"), "{}");
  await writeFile(join(foreign, "index.js"), "unrelated");
  assert.throws(() => run(cli, ["compile", "--target", "browser", "-n", "counter", "-o", foreign], fixture),
    /unrelated directory/);
  assert.equal(await readFile(join(foreign, "index.js"), "utf8"), "unrelated");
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
  // Both single-table entry points infer suspension. The split Rust API
  // rejects these async imports in its synchronous table before macro expansion.
  const members = ["increment", "echo", "check"];
  run(cli, ["compile", "--target", "browser", "-n", "app", "--src", ".", "-w", "api.wit",
    "--wit-world", "app", "-o", "explicit",
    ...members.flatMap(name => ["--import", `suss:browser-fixture/host@1.0.0#${name}=host/${name}`]),
    ...["run", "roundtrip", "probe"].flatMap(name => ["--export", `${name}=app/${name}`])], dir);
  const component = async path =>
    JSON.parse(await readFile(join(dir, path, "suss-package.json"))).component;
  assert.equal(await component("explicit"), await component("pkg"));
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
          check() {
            try { instance.probe(); } catch (error) {
              if (/Cannot reenter/.test(error.message)) return 42;
              throw error;
            }
            throw new Error("Reentry should fail");
          },
          async echo(text) { return text; },
          async increment(value) {
            await new Promise(resolve => setTimeout(resolve, 1));
            return value + 1n;
          }
        }
      });
      try {
        const n = instance.run(9007199254740993n);
        const probe = instance.probe();
        return [probe, await instance.roundtrip("λ🚃"), await instance.roundtrip(""), await n];
      }
      finally { instance._util.stop(); }
    });
    assert.deepEqual(result, [42, "λ🚃", "", 9007199254740994n]);
    const failures = await page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      const instance = await initialize({
        "suss:browser-fixture/host@1.0.0": {
          check() { throw new Error("provider fault"); },
          async echo(text) { return text; },
          increment() { return new Promise(() => {}); }
        }
      });
      const pending = instance.run(7n).catch(e => e.message);
      const errors = [];
      for (let i = 0; i < 2; i++) {
        try { instance.probe(); } catch (e) { errors.push(e.message); }
      }
      return [...errors, await pending];
    });
    assert.deepEqual(failures, ["provider fault", "Suss instance stopped", "provider fault"]);
  });
});


test("a later unsupported browser world cannot replace earlier output", { timeout: 420_000 }, async t => {
  const dir = await stage(t);
  await writeFile(join(dir, "app.sus"), "(ns app) (defn then [] 1) (defn tick [] 2)");
  await writeFile(join(dir, "api.wit"), `package test:worlds;
    world good { export tick: func() -> u32; }
    world bad { export then: func() -> u32; }`);
  await writeFile(join(dir, "deps.sus"), `{:src-paths ["."]
    :worlds {:a {:namespace app :wit "api.wit" :wit-world "good" :exports {"tick" app/tick} :output "first"}
             :z {:namespace app :wit "api.wit" :wit-world "bad" :exports {"then" app/then} :target :browser :output "last"}}}`);
  await writeFile(join(dir, "first"), "prior artifact");
  assert.throws(() => run(cli, ["compile"], dir), /thenable/);
  assert.equal(await readFile(join(dir, "first"), "utf8"), "prior artifact");
});
