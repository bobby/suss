import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { gzipSync } from "node:zlib";
import { test } from "node:test";
import assert from "node:assert/strict";
import { copyFile, cp, mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { browsers, cli, mergeSources, optimization, referenceEnv, run, serve, stage } from "./runner.mjs";

const strategy = mergeSources ? /^source-group-binaryen-/ : /^per-module-binaryen-/;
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
  for (const [file, source] of Object.entries({
    "LICENSE-MIT": "LICENSE-MIT",
    "LICENSE-APACHE": "LICENSE-APACHE",
    "LICENSE-EPL": "runtime/core-import/LICENSE",
    "NOTICE": "crates/suss-cli/src/browser/NOTICE",
    "licenses/NOTICE": "runtime/numeric/NOTICE",
    "licenses/epl-v10.html": "runtime/core-import/epl-v10.html",
    "licenses/Rust-1.98.0-COPYRIGHT-library.html": "runtime/numeric/licenses/Rust-1.98.0-COPYRIGHT-library.html",
    "licenses/ryu-js-APACHE.txt": "runtime/numeric/licenses/ryu-js-APACHE.txt",
    "licenses/ryu-js-BOOST.txt": "runtime/numeric/licenses/ryu-js-BOOST.txt"
  })) {
    assert.ok((await readFile(join(dist, file))).equals(await readFile(source)), file);
  }
  const names = Object.keys(manifest.modules);
  for (const file of names) {
    const hash = createHash("sha256").update(await readFile(join(dist, file))).digest("hex");
    assert.equal(file, "core-" + hash + ".wasm");
    assert.equal(manifest.modules[file], hash);
  }
  // An application-only edit with the same reachable core.
  await cp(join(fixture, "src"), join(dir, "src"), { recursive: true });
  await copyFile(join(fixture, "world.wit"), join(dir, "world.wit"));
  const source = join(dir, "src/counter.sus");
  await writeFile(source, (await readFile(source, "utf8")).replace("(atom 0)", "(atom 7)"));
  run(cli, ["compile", "--target", "browser", "-n", "counter", "-o", "updated"], dir);
  const updated = JSON.parse(await readFile(join(dir, "updated/suss-package.json")));
  const changed = Object.keys(updated.modules).filter(file => !names.includes(file));
  assert.ok(changed.length && changed.length < names.length);
  const sizes = await Promise.all(names.map(async file => (await readFile(join(dist, file))).length));
  assert.ok(Object.hasOwn(updated.modules, names[sizes.indexOf(Math.max(...sizes))]));
  const url = await serve(t, dir);
  await browsers(t, url, async page => {
    const requests = [];
    page.on("request", r => requests.push(r.url()));
    await page.evaluate(async () => { window.pkg = await import("/dist/index.js"); });
    assert.deepEqual(requests, [url + "/dist/index.js"]);
    const observed = await page.evaluate(async () => {
      const compile = WebAssembly.compile;
      window.compiles = 0;
      WebAssembly.compile = (...args) => { compiles++; return compile(...args); };
      const [a, b] = await Promise.all([pkg.initialize(), pkg.initialize()]);
      try {
        return [a.tick(), a.tick(), b.tick(), a.echo("λ🚲"), a.nextId(9007199254740993n),
          a.echo(""), a.echo("\ufeffa\0"), a.nextId(9223372036854775808n)];
      } finally { a._util.stop(); b._util.stop(); }
    });
    assert.deepEqual(observed, [1, 2, 1, "λ🚲", 9007199254740994n,
      "", "\ufeffa\0", 9223372036854775809n]);
    assert.equal(requests.filter(url => url.endsWith("suss-package.json")).length, 1);
    assert.equal(requests.filter(url => url.endsWith(".wasm")).length, names.length);
    assert.equal(await page.evaluate(() => compiles), names.length);
    for (const [method, arg, kind] of [["nextId", -1n, "u64"], ["nextId", 1, "u64"], ["echo", "\ud800", "string"]]) {
      await assert.rejects(page.evaluate(async ([method, arg]) => {
        const lib = await pkg.initialize();
        try { lib[method](arg); } finally { lib._util.stop(); }
      }, [method, arg]), new RegExp("Expected WIT " + kind));
    }

    assert.equal(requests.filter(url => url.endsWith("suss-package.json")).length, 4);
    assert.equal(requests.filter(url => url.endsWith(".wasm")).length, names.length);
    assert.equal(await page.evaluate(() => compiles), names.length);
    for (const key of ["runtimeAbi", "compiler", "compilerSource", "format", "bindings", "modules"]) {
      await page.route("**/suss-package.json", route => route.fulfill({ json: { ...manifest, [key]: -1 } }));
      await assert.rejects(page.evaluate(() => pkg.initialize()), new RegExp(key));
      await page.unroute("**/suss-package.json");
    }
    await page.route("**/dist/**", async route => {
      const path = new URL(route.request().url()).pathname.slice("/dist/".length);
      await route.fulfill({path:join(dir, "updated", path)});
    });
    await assert.rejects(page.evaluate(() => pkg.initialize()), /package mismatch/);
    const upgrade = await page.evaluate(async () => {
      const next = await import("/dist/index.js?upgrade");
      const lib = await next.initialize();
      try { return [lib.tick(), compiles]; } finally { lib._util.stop(); }
    });
    assert.deepEqual(upgrade, [8, names.length + changed.length]);
    await page.unroute("**/dist/**");

    // Start with an empty module map. A bad response, a missing asset and a
    // compile failure must each leave the same initialize function retryable.
    await page.goto(url);
    await page.evaluate(async () => { window.pkg = await import("/dist/index.js"); });
    await page.route("**/cache-*.js", route => route.fulfill({
      contentType: "text/javascript", body: "export const sussAssetId = 'other'; export function compile() {}"
    }));
    await assert.rejects(page.evaluate(() => pkg.initialize()), /cache version mismatch/);
    await page.unroute("**/cache-*.js");
    assert.equal(await page.evaluate(async () => {
      const lib = await pkg.initialize();
      try { return lib.tick(); } finally { lib._util.stop(); }
    }), 1);
    await page.goto(url);
    await page.evaluate(async () => { window.pkg = await import("/dist/index.js"); });
    await page.route("**/bindings-*.js", route => route.fulfill({
      contentType: "text/javascript", body: "export const sussAssetId = 'other'; export function instantiate() {}"
    }));
    await assert.rejects(page.evaluate(() => pkg.initialize()), /binding version mismatch/);
    await page.unroute("**/bindings-*.js");
    const asset = "**/" + Object.keys(manifest.modules)[0];
    await page.route(asset, route => route.fulfill({ body: "wrong module" }));
    await assert.rejects(page.evaluate(() => pkg.initialize()), /module mismatch/);
    await page.unroute(asset);
    await page.route(asset, route => route.fulfill({ status: 404 }));
    await assert.rejects(page.evaluate(() => pkg.initialize()), /404/);
    await page.unroute(asset);
    await assert.rejects(page.evaluate(async () => {
      const compile = WebAssembly.compile;
      try {
        WebAssembly.compile = async () => { throw new WebAssembly.CompileError("unsupported feature"); };
        await pkg.initialize();
      } finally { WebAssembly.compile = compile; }
    }), /Suss requires WasmGC.*unsupported feature/);
    assert.equal(await page.evaluate(async () => {
      const lib = await pkg.initialize();
      try { return lib.tick(); } finally { lib._util.stop(); }
    }), 1);

    // More outstanding keys than the completed cache can hold. Keep the
    // module small and vary the compiler identity to exercise both limits.
    const small = names[sizes.indexOf(Math.min(...sizes))];
    const pressure = await page.evaluate(async ([cache, name, digest]) => {
      const {compile} = await import("/dist/cache-" + cache + ".js?pressure");
      const fetch = window.fetch;
      const bytes = await (await fetch("/dist/" + name)).arrayBuffer();
      let loads = 0;
      window.fetch = async () => { loads++; return new Response(bytes); };
      const batch = () => Array.from({length:129}, (_, id) => compile([id], name, digest));
      try {
        const [a, b] = await Promise.all([Promise.all(batch()), Promise.all(batch())]);
        const pendingLoads = loads;
        await Promise.all(batch());
        return [pendingLoads, loads, a.every((module, i) => module === b[i])];
      } finally { window.fetch = fetch; }
    }, [manifest.cache, small, manifest.modules[small]]);
    assert.deepEqual(pressure, [129, 130, true]);
  });
});

test("project resolves a versioned asynchronous host interface", { timeout: 420_000 }, async t => {
  const dir = await stage(t);
  await cp(join(fixture, "async"), dir, { recursive: true });
  if (optimization.length) {
    const config = join(dir, "deps.sus");
    const source = await readFile(config, "utf8");
    const flags = mergeSources ? `{:level :${optimization[1]} :merge-sources true}` : ":" + optimization[1];
    await writeFile(config, source.replace(":target :browser", ":target :browser :optimize " + flags));
  }
  run(cli, ["check", "--world", ":app"], dir);
  await assert.rejects(readFile(join(dir, "pkg", "index.js")), { code: "ENOENT" });
  run(cli, ["compile", "--world", ":app"], dir);
  // Both single-table entry points infer suspension. The split Rust API
  // rejects these async imports in its synchronous table before macro expansion.
  const members = ["increment", "echo", "check"];
  const library = (output, options) => run(cli, ["compile", ...options, "--target", "browser", "-n", "app", "--src", ".", "-w", "api.wit",
    "--wit-world", "app", "-o", output,
    ...members.flatMap(name => ["--import", `suss:browser-fixture/host@1.0.0#${name}=host/${name}`]),
    ...["run", "roundtrip", "probe"].flatMap(name => ["--export", `${name}=app/${name}`])], dir);
  library("explicit", optimization);
  const component = async path =>
    JSON.parse(await readFile(join(dir, path, "suss-package.json"))).component;
  assert.equal(await component("explicit"), await component("pkg"));
  if (optimization.length) {
    const path = join(dir, "pkg", "suss-package.json");
    const current = await readFile(path, "utf8");
    assert.match(JSON.parse(current).optimization, strategy);
    if (mergeSources) {
      const separate = join(dir, "separate");
      library(separate, optimization.slice(0, 2));
      const prior = JSON.parse(await readFile(join(separate, "suss-package.json")));
      const linked = JSON.parse(current);
      assert.match(prior.optimization, /^per-module-binaryen-/);
      assert.notEqual(prior.component, linked.component);
      assert.ok(Object.keys(linked.modules).length < Object.keys(prior.modules).length);
      for (const file of ["index.d.ts", "bindings.d.ts"]) {
        assert.equal(await readFile(join(separate, file), "utf8"), await readFile(join(dir, "explicit", file), "utf8"));
      }
      assert.throws(() => run(cli, ["compile", "--merge-sources", "--closed-world"], dir), /cannot be combined/);
      // Exercise the synchronous assembler independently. The two host
      // calls must see their own grants and the same source order on retry.
      await writeFile(join(dir, "ordered.sus"), `(ns ordered (:require [host]))
(def state (atom (host/step 1)))
(swap! state + (host/step @state))
(defn tick [] (swap! state inc))`);
      await writeFile(join(dir, "ordered.wit"), `package test:ordered;
world ordered { import step: func(n: u32) -> u32; export tick: func() -> u32; }`);
      run(cli, ["compile", ...optimization, "--target", "browser", "-n", "ordered", "--src", ".",
        "-w", "ordered.wit", "--import", "step=host/step", "--export", "tick=ordered/tick", "-o", "ordered"], dir);
    }
    // Even on a warm build, missing tools or a different version producing
    // invalid output must fail before updating the installed package.
    const tool = join(dir, "wasm-opt");
    const build = () => execFileSync(cli, ["compile", "--world", ":app"],
      {cwd: dir, env: {...process.env, SUSS_WASM_OPT: tool}, stdio: "pipe", timeout: 300_000});
    assert.throws(build, /needs Binaryen/);
    assert.equal(await readFile(path, "utf8"), current);
    if (process.platform !== "win32") {
      for (const name of ["wasm-opt", "wasm-merge"]) {
        await writeFile(join(dir, name), `#!/usr/bin/env node
if (process.argv.includes("--version")) console.log("version 999");
else require("node:fs").writeFileSync(process.argv.at(-1), "invalid module");
`, {mode: 0o755});
      }
      assert.throws(build, /Binaryen did not return a (browser )?core module/);
      assert.equal(await readFile(path, "utf8"), current);
    }
    assert.throws(() => run(cli, ["compile", "--world", ":app", "--closed-world"], dir), /requires merged modules/);
    assert.equal(await readFile(path, "utf8"), current);
  }
  run("tsc", ["--strict", "--noEmit", "--target", "es2022", "--module", "esnext",
    "--moduleResolution", "bundler", "consumer.ts"], dir);
  await browsers(t, await serve(t, dir), async page => {
    if (mergeSources) {
      const observed = await page.evaluate(async () => {
        const { initialize } = await import("/ordered/index.js");
        const calls = [];
        const make = delta => initialize({step(n) {
          calls.push(n);
          if (delta === 0) throw new Error("initialization failed");
          return n + delta;
        }});
        const a = await make(1);
        const failed = await make(0).then(() => false, e => e.message.includes("initialization failed"));
        const b = await make(3);
        try { return [calls, failed, a.tick(), b.tick(), a.tick()]; }
        finally { a._util.stop(); b._util.stop(); }
      });
      assert.deepEqual(observed, [[1, 2, 1, 1, 4], true, 6, 12, 7]);
    }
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
      const sibling = await initialize({
        "suss:browser-fixture/host@1.0.0": {
          check() { return 1; },
          async echo(text) { return text; },
          async increment(value) { return value + 3n; }
        }
      });
      const pending = instance.run(7n).catch(e => e.message);
      const errors = [];
      for (let i = 0; i < 2; i++) {
        try { instance.probe(); } catch (e) { errors.push(e.message); }
      }
      try { return [...errors, await pending, await sibling.run(7n)]; }
      finally { sibling._util.stop(); }
    });
    assert.deepEqual(failures, ["provider fault", "Suss instance stopped", "provider fault", 10n]);
    // Exercise original runtime code with test-only observation at the private
    // core import boundary. Keep these counters out of the public WIT world.
    const stress = await page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      const Native = WebAssembly.Instance;
      const live = new Set(), observers = new Map();
      let allocated = 0, peak = 0;
      WebAssembly.Instance = new Proxy(Native, {
        construct(target, args) {
          const instance = Reflect.construct(target, args);
          const exports = instance.exports;
          for (const kind of ["retirement", "ownership", "wake"]) {
            const read = exports["suss.async." + kind + "-stats"];
            if (read) observers.set(read, kind);
          }
          if (!exports.cabi_realloc || !exports.release) return instance;
          return { exports: { ...exports,
            cabi_realloc(old, size, alignment, next) {
              const ptr = exports.cabi_realloc(old, size, alignment, next);
              if (old && !live.delete(old)) throw new Error("unobserved reallocation");
              if (ptr) {
                if (live.has(ptr)) throw new Error("duplicate live canonical allocation");
                live.add(ptr);
                allocated++;
                peak = Math.max(peak, live.size);
              }
              return ptr;
            },
            release(ptr, size) {
              exports.release(ptr, size);
              if (ptr && !live.delete(ptr)) throw new Error("unobserved release");
            }
          }};
        }
      });
      let app;
      try {
        app = await initialize({
          "suss:browser-fixture/host@1.0.0": {
            check() { return 1; },
            async echo(text) { return text; },
            async increment(n) { return n + 1n; }
          }
        });
      } finally { WebAssembly.Instance = Native; }
      function idle() {
        if (live.size !== 0) throw new Error("unreleased canonical allocations " + live.size);
        for (const [read, kind] of observers) {
          const value = read();
          const roots = kind === "ownership" ? Number(value & 0xffffffffn) : value;
          if (roots !== 0) throw new Error("live " + kind + " roots " + roots);
        }
      }
      try {
        idle();
        for (let i = 0; i < 5000; i++) {
          const text = "λ🚲".repeat(i % 17) + "\0" + i;
          const n = 9007199254740993n + BigInt(i);
          const [message, answer] = await Promise.all([app.roundtrip(text), app.run(n)]);
          if (message !== text || answer !== n + 1n) throw new Error("wrong result at pair " + i);
          idle();
        }
        return { allocated, peak, observed: [...new Set(observers.values())].sort() };
      } finally { app._util.stop(); }
    });
    assert.deepEqual(stress.observed, ["ownership", "retirement", "wake"]);
    assert.ok(stress.allocated >= 10000 && stress.peak > 1);
    t.diagnostic("10,000 async calls, " + stress.allocated + " allocations, peak live " + stress.peak);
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

test("shared JVM oracle projections and async lifecycle on Wasmtime and browsers", {timeout: 720_000}, async t => {
  const dir = await stage(t);
  const cases = JSON.parse(await readFile("tests/browser/cases.json"));
  assert.ok(cases.length);
  assert.equal(new Set(cases.map(c => c.id)).size, cases.length);
  const declarations = [], functions = [];
  for (const c of cases) {
    if (c.oracle) {
      const [file, id] = c.oracle.split("/");
      const corpus = JSON.parse(await readFile("tests/oracle/" + file + "-cases.json"));
      const original = corpus.cases.find(item => item.id === id);
      assert.ok(original, c.oracle);
      c.source = original.source;
      if (c.expected === "utf16") {
        // Oracle records surround the literal with quote code units.
        const units = original["expected-utf16"];
        assert.equal(units.at(0), 34);
        assert.equal(units.at(-1), 34);
        c.expected = units.slice(1, -1).reduce((n, u) => n * 65536n + BigInt(u), 0n).toString();
      }
      c.expected ??= original.expected;
    }
    assert.equal(typeof c.expected, "string", c.id);
    const body = c.project ? "(let [x " + c.source + "] " + c.project + ")" : c.source;
    declarations.push(`  export ${c.id}: ${c.async ? "async " : ""}func() -> ${c.type};`);
    if (c.setup) functions.push(c.setup);
    functions.push(`(defn ^:export ${c.id} [] ${body})`);
  }
  await writeFile(join(dir, "world.wit"), "package test:shared;\nworld suite {\n" + declarations.join("\n") + "\n}\n");
  await mkdir(join(dir, "src"));
  await writeFile(join(dir, "src/shared.sus"), `(ns shared
    (:require [suss.async] [suss.core.async :as a] [clojure.string :as string])
    (:require-macros [suss.async :refer [future await]] [suss.core.async :refer [go <!]]))
${functions.join("\n")}
`);
  run(cli, ["compile", "-n", "shared", "-w", "world.wit", "-o", "suite.wasm"], dir, referenceEnv);
  run(cli, ["compile", ...optimization, "--target", "browser", "-n", "shared", "-o", "dist"], dir);
  const metadata = JSON.parse(await readFile(join(dir, "dist/suss-package.json")));
  const reference = createHash("sha256").update(await readFile(join(dir, "suite.wasm"))).digest("hex");
  if (optimization.length) {
    assert.notEqual(metadata.component, reference);
    assert.match(metadata.optimization, strategy);
  } else {
    assert.equal(metadata.component, reference);
  }
  const server = [];
  const decode = (type, value) => {
    if (type === "s64") return BigInt(value);
    if (type === "f64") {
      assert.ok(Number.isFinite(Number(value)) && value.length > 0);
      return Number(value);
    }
    assert.equal(type, "string");
    return value;
  };
  for (const c of cases) {
    const value = run(cli, ["run", "suite.wasm", "--invoke", c.id], dir).replace(/\r?\n$/, "");
    const actual = decode(c.type, value);
    assert.equal(actual, decode(c.type, c.expected), "Wasmtime " + c.id);
    server.push(actual);
  }
  await browsers(t, await serve(t, dir), async (page, engine) => {
    const observed = await page.evaluate(async ids => {
      const { initialize } = await import("/dist/index.js");
      const lib = await initialize(), values = [];
      try {
        for (const id of ids) values.push(await lib[id]());
        return values;
      } finally { lib._util.stop(); }
    }, cases.map(c => c.id));
    assert.equal(observed.length, cases.length);
    cases.forEach(({id}, i) => assert.equal(observed[i], server[i], engine + " " + id));
    t.diagnostic(engine + " shared cases passed " + cases.length);
  });
});

if (!optimization.length) test("core reachability follows dependency changes and preserves initialization", {timeout: 540_000}, async t => {
  const dir = await stage(t);
  await cp(join(fixture, "src"), join(dir, "src"), { recursive: true });
  await copyFile(join(fixture, "world.wit"), join(dir, "world.wit"));
  const build = async (mode, name) => {
    run(cli, ["--build-dir", join(dir, "cache"), "compile", "--target", "browser",
      "-n", "counter", "-o", "pkg"], dir, {...process.env, SUSS_AOT_CORE: mode});
    const path = join(dir, "pkg");
    const manifest = JSON.parse(await readFile(join(path, "suss-package.json")));
    await cp(path, join(dir, name), {recursive: true});
    const bindings = new Set();
    for (const file of Object.keys(manifest.modules)) {
      const module = await WebAssembly.compile(await readFile(join(path, file)));
      for (const item of WebAssembly.Module.imports(module)) {
        if (item.module === "suss.bindings.runtime") bindings.add(item.name);
      }
    }
    return {bindings, digest: manifest.component};
  };
  const full = await build("full", "unpruned");
  const reduced = await build("pruned", "counter");
  assert.notEqual(full.digest, reduced.digest);
  for (const cell of ["suss.core/group-by", "suss.core/juxt"]) {
    assert.ok(full.bindings.has(cell), cell);
    assert.ok(!reduced.bindings.has(cell), cell);
  }
  const source = join(dir, "src/counter.sus");
  const dependency = join(dir, "src/buckets.sus");
  await writeFile(source, (await readFile(source, "utf8"))
    .replace("(ns counter)", "(ns counter (:require [buckets :as b]))")
    .replace("(swap! calls inc)", "(+ (b/size) (swap! calls inc))"));
  await writeFile(dependency, "(ns buckets) (defn size [] 5)");
  const first = await build("pruned", "first");
  await writeFile(dependency, `(ns buckets)
    (def group group-by)
    (def project juxt)
    (defn size [] (count (group (project identity) [2 3 2])))`);
  const second = await build("pruned", "second");
  assert.notEqual(second.digest, first.digest);
  for (const cell of ["suss.core/group-by", "suss.core/juxt"]) {
    assert.ok(second.bindings.has(cell), cell);
  }
  const rejected = "(ns buckets) (defn size [] 99) (def unused (throw (ex-info \"initializer\" {})))";
  await writeFile(dependency, rejected);
  await build("full", "fails-full");
  await build("pruned", "fails-pruned");

  await browsers(t, await serve(t, dir), async page => {
    const values = await page.evaluate(async () => {
      const out = [];
      for (const name of ["unpruned", "counter", "first", "second"]) {
        const pkg = await import("/" + name + "/index.js");
        const a = await pkg.initialize(), b = await pkg.initialize();
        try { out.push([a.tick(), a.tick(), b.tick()]); }
        finally { a._util.stop(); b._util.stop(); }
      }
      for (const name of ["fails-full", "fails-pruned"]) {
        const pkg = await import("/" + name + "/index.js");
        out.push(await pkg.initialize().then(() => "unexpected success", e => e.constructor.name));
      }
      return out;
    });
    assert.deepEqual(values.slice(0, 4), [[1,2,1], [1,2,1], [6,7,6], [3,4,3]]);
    assert.notEqual(values[4], "unexpected success");
    assert.equal(values[4], values[5]);
  });
});

test("dev reloads edited exports, preserving the previous instance on errors", { timeout: 1800000 }, async t => {
  const dir = await stage(t);
  await mkdir(join(dir,"src"));
  const file = join(dir,"src/demo.cljc");
  const program = n => `(ns demo)
(def state (atom ${n}))
(defn tick [x] (swap! state + x))`;
  await writeFile(file, program(0));
  await writeFile(join(dir,"api.wit"), "package demo:app; world api { export tick: func(x: u32) -> u32; }");
  await writeFile(join(dir,"deps.edn"), `{:paths ["src"]
    :suss/builds {:web {:target :browser :namespace demo :wit "api.wit"
                        :exports {"tick" demo/tick} :output "dist"}}}`);
  let child;
  const serve = port => new Promise((resolve,reject)=>{
    child = spawn(cli, ["-Srepro", "dev", "--build", "web", "--compile-fuel", "1000000000", "--port", port],
      {cwd:dir, stdio:["ignore","pipe","pipe"]});
    child.stderr.on("data", chunk=>t.diagnostic(chunk.toString()));
    child.once("error",reject);
    child.once("exit",code=>reject(Error("dev exited "+code)));
    let out = "";
    child.stdout.on("data",chunk=>{
      out+=chunk;
      const match=out.match(/http:\/\/127\.0\.0\.1:\d+\//);
      if(match)resolve(match[0]);
    });
  });
  t.after(()=>child.kill());
  const url = await serve("0");
  let generation = 1, initial = 0;
  await browsers(t, url, async page=>{
    const loaded = () => page.waitForFunction(n=>document.querySelector("#state").textContent.startsWith("Build "+n+" ·"), generation, {timeout:480000});
    await loaded();
    assert.equal(await page.evaluate(()=>sussCall("tick",1)),initial+1);
    await assert.rejects(page.evaluate(()=>sussCall("tick",-1)),/Expected WIT u32/);
    assert.match(await page.textContent("#error"),/demo\.cljc:3/);
    const map = await page.evaluate(async n=>(await fetch("/"+n+"/calls.js.map")).json(),generation);
    assert.ok(map.sources[0].endsWith("demo.cljc"));
    assert.equal(map.mappings,";;AAEA;");
    await page.evaluate(()=>{
      window.hooks=[];
      for(const name of ["before-reload","after-reload"]){
        addEventListener("suss:"+name,e=>hooks.push([name,e.detail]));
      }
      // The documented pattern: one application listener per live instance.
      window.clicks=0;
      const click=()=>clicks++;
      addEventListener("suss:before-reload",()=>document.body.removeEventListener("click",click));
      addEventListener("suss:after-reload",()=>document.body.addEventListener("click",click));
      document.body.addEventListener("click",click);
    });
    const manifest=join(dir,"dist/suss-package.json");
    const prior=await readFile(manifest);
    await writeFile(file,"(ns demo) (defn tick [x] missing-on-edit)");
    await page.waitForFunction(()=>document.querySelector("#error").textContent.includes("missing-on-edit"),null,{timeout:480000});
    assert.deepEqual(await readFile(manifest),prior);
    assert.equal(await page.evaluate(()=>sussCall("tick",1)),initial+2);
    initial+=10;
    await writeFile(file,program(initial));
    generation++;
    await loaded();
    assert.equal(await page.textContent("#error"),"");
    assert.equal(await page.evaluate(()=>sussCall("tick",1)),initial+1);
    assert.deepEqual(await page.evaluate(()=>hooks),[["before-reload",generation-1],["after-reload",generation]]);
    assert.equal(await page.evaluate(async n=>(await fetch("/"+n+"/index.js")).status,generation-1),404);
    // Repeated reloads leave one listener and one live instance.
    for(let edit=0; edit<2; edit++){
      initial+=10;
      await writeFile(file,program(initial));
      generation++;
      await loaded();
    }
    assert.equal(await page.evaluate(()=>{document.body.click();return clicks}),1);
    assert.equal(await page.evaluate(()=>hooks.length),6);
    assert.equal(await page.evaluate(()=>sussCall("tick",1)),initial+1);
    // A Suss exception shows its own message at the export's declaration.
    await writeFile(file,`(ns demo)\n\n(defn tick [x] (throw (ex-info "seven is λ bad" {:x x})))`);
    generation++;
    await loaded();
    await assert.rejects(page.evaluate(()=>sussCall("tick",7)));
    assert.match(await page.textContent("#error"),/demo\.cljc:3 · seven is λ bad\nThe instance stopped/);
    // A failing initializer is reported and runs once, not on every poll.
    await page.evaluate(()=>{
      window.created=0;
      const Instance=WebAssembly.Instance;
      WebAssembly.Instance=class extends Instance{constructor(...args){super(...args);created++}};
    });
    await writeFile(file,`(ns demo)\n(throw (ex-info "init failed" {}))\n(defn tick [x] x)`);
    generation++;
    await page.waitForFunction(()=>document.querySelector("#error").textContent.includes("init failed"),null,{timeout:480000});
    const created=await page.evaluate(()=>window.created);
    await page.waitForTimeout(2500);
    assert.equal(await page.evaluate(()=>window.created),created);
    assert.match(await page.textContent("#error"),/init failed/);
    // Another server process counts from one again. An open page follows it.
    child.removeAllListeners("exit");
    child.kill();
    await once(child,"close");
    initial+=10;
    await writeFile(file,program(initial));
    generation=1;
    assert.equal(await serve(new URL(url).port),url);
    await page.waitForFunction(()=>window.hooks===undefined,null,{timeout:480000});
    await loaded();
    assert.equal(await page.textContent("#error"),"");
    assert.equal(await page.evaluate(()=>sussCall("tick",1)),initial+1);
  });
});

if (!optimization.length) test("explicit tree shaking preserves browser exports and instance isolation", { timeout: 900_000 }, async t => {
  const dir = await stage(t);
  await cp(join(fixture, "src"), join(dir, "src"), { recursive: true });
  await copyFile(join(fixture, "world.wit"), join(dir, "world.wit"));
  const cases = [
    ["full", "--no-tree-shake"],
    ["linked", "--tree-shake"],
  ];
  const sizes = {};
  for (const [name, flag] of cases) {
    const start = performance.now();
    const args = ["--no-cache", "compile", "--target", "browser", "-n", "counter", flag, "-o", name];
    execFileSync(cli, args, { cwd: dir, timeout: 420_000 });
    const compileMs = performance.now() - start;
    const path = join(dir, name);
    const manifest = JSON.parse(await readFile(join(path, "suss-package.json")));
    let raw = 0, gzip = 0;
    for (const file of Object.keys(manifest.modules)) {
      const data = await readFile(join(path, file));
      raw += data.length;
      gzip += gzipSync(data, { level: 9 }).length;
    }
    sizes[name] = raw;
    t.diagnostic(JSON.stringify({ args, compiler: manifest.compilerSource, compileMs, wasmModules: { raw, gzip } }));
  }
  assert.ok(sizes.linked < sizes.full);
  await browsers(t, await serve(t, dir), async (page, engine) => {
    for (const [name] of cases) {
      const { values, startupMs } = await page.evaluate(async name => {
        const start = performance.now();
        const pkg = await import("/" + name + "/index.js");
        const a = await pkg.initialize();
        try {
          const first = a.tick();
          const startupMs = performance.now() - start;
          const b = await pkg.initialize();
          try { return { values: [first, a.tick(), b.tick(), a.echo("ok"), Number(b.nextId(41n))], startupMs }; }
          finally { b._util.stop(); }
        } finally { a._util.stop(); }
      }, name);
      assert.deepEqual(values, [1, 2, 1, "ok", 42]);
      t.diagnostic(JSON.stringify({ name, engine, startupMs }));
    }
  });
});
