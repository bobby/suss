// Development experiment. Run from the repository root with test:browser's
// environment, Clojure CLI and JDK 21. No Java is served to the browser.
import assert from "node:assert/strict";
import { test } from "node:test";
import { cp, mkdir, readFile, writeFile, rename } from "node:fs/promises";
import { createHash } from "node:crypto";
import { arch, cpus, platform } from "node:os";
import { join } from "node:path";
import { gzipSync, brotliCompressSync } from "node:zlib";
import { browsers, cli, run, serve, stage } from "../../tests/browser/runner.mjs";
import { interactions, prepareInteractions } from "./browser-interactions.mjs";
import { cacheProbe } from "./browser-cache.mjs";
import { instrument } from "./browser-phases.mjs";

const report = data => console.log(JSON.stringify(data));
const fixture = "examples/browser";
const reference = "experiments/runtime-comparison";
const repeats = 5;
const treeShake = process.env.SUSS_TREE_SHAKE;
assert.ok([undefined, "0", "1"].includes(treeShake));
const selection = treeShake === undefined ? [] : [treeShake === "1" ? "--tree-shake" : "--no-tree-shake"];
const compareLinks = process.env.SUSS_COMPARE_LINK === "1";
const levels = (process.env.SUSS_OPT_LEVELS ?? "Os,O3").split(",");
assert.ok(levels.every(level => ["Os","O2","O3"].includes(level)));
assert.equal(new Set(levels).size, levels.length);

function stats(xs) {
  assert.ok(xs.length && xs.every(Number.isFinite), "missing or invalid measurement");
  const sorted = xs.toSorted((a,b) => a-b);
  const mid = Math.floor(xs.length / 2);
  return { n: xs.length, min: sorted[0], median: (sorted[mid] + sorted[(xs.length-1)-mid]) / 2,
    p95: sorted[Math.ceil(0.95 * xs.length)-1], max: sorted.at(-1) };
}

async function build(dir) {
  const builds = [];
  const variants = ["default", ...levels, "cljs"];
  if (compareLinks) variants.push(...levels.map(l => l + "-linked"));
  for (const variant of variants) {
    const linked = variant.endsWith("-linked");
    for (const counter of variant === "cljs" || linked ? [false] : [false, true]) {
      const name = counter ? "counter-" + variant : variant;
      const cwd = join(dir, name);
      const cljs = variant === "cljs";
      await mkdir(join(cwd, "site"), { recursive: true });
      if (counter) {
        for (const file of ["src", "world.wit"]) {
          await cp(join("tests/browser/package", file), join(cwd, file), { recursive: true });
        }
      } else {
        for (const file of ["index.html", "display.js", "sample.tsv", "style.css"]) {
          await cp(join(fixture, "site", file), join(cwd, "site", file));
        }
      }
      if (cljs) {
        await cp(join(reference, "deps.edn"), join(cwd, "deps.edn"));
        await cp(join(reference, "browser"), join(cwd, "src"), { recursive: true });
        await cp(join(reference, "browser/main.js"), join(cwd, "site/main.js"));
        for (const part of ["model", "screen"]) {
          await cp(join(fixture, "src/trace", part + ".sus"), join(cwd, "src/trace", part + ".cljs"));
        }
      } else if (!counter) {
        for (const file of ["src", "wit", "deps.sus", "site/main.js"]) {
          await cp(join(fixture, file), join(cwd, file), { recursive: true, dereference: true });
        }
      }
      const args = cljs
        ? ["-J-Xmx1536m", "-M", "-m", "cljs.main", "-O", "advanced", "-o", "site/bundle.js", "-c", "relay.browser"]
        : ["--build-dir", join(cwd, "target"), "compile", ...selection,
          ...(counter ? ["--target", "browser", "-n", "counter", "-o", "site/app"] : ["--world", ":app"]),
          ...(variant === "default" ? [] : ["--opt-level", variant.split("-")[0]]), ...(linked ? ["--merge-sources"] : [])];
      const times = [];
      for (const build of ["fresh", "unchanged"]) {
        const start = performance.now();
        try { run(cljs ? "clojure" : cli, args, cwd); }
        catch (error) {
          const reason = String(error.stderr).trim();
          if (build !== "fresh" || cljs || variant === "default" ||
              !/--optimize (doesn't support async imports yet|needs Binaryen)/.test(reason)) throw error;
          report({ name, unsupported: reason });
          break;
        }
        times.push(performance.now() - start);
      }
      if (times.length) {
        const identity = {};
        if (!cljs) {
          const {compilerSource, component, wasmTools} = JSON.parse(
            await readFile(join(cwd, "site/app/suss-package.json"), "utf8"));
          Object.assign(identity, { selection, compilerSource, component, wasmTools });
          if (variant !== "default") {
            identity.binaryen = run(process.env.SUSS_WASM_OPT || "wasm-opt", ["--version"]).trim();
          }
        }
        report({ name, ...identity, freshMs: times[0], unchangedMs: times[1] });
        builds.push({ name, counter, cljs });
        if (compareLinks && !counter && !cljs && variant !== "default") {
          const changed = name + "-edit";
          const next = join(dir, changed);
          // Rebuild in place for cache fidelity, then serve both versions.
          await cp(join(cwd, "site"), join(next, "site"), {recursive:true});
          const app = join(cwd, "src/trace/app.sus");
          const before = await readFile(app, "utf8");
          const after = before.replace('"Loaded "', '"Opened "');
          assert.notEqual(before, after);
          await writeFile(app, after);
          const start = performance.now();
          run(cli, args, cwd);
          const changedMs = performance.now() - start;
          const original = join(next, "site/app");
          const updated = join(cwd, "site/app");
          const manifest = async root => JSON.parse(await readFile(join(root, "suss-package.json")));
          const a = await manifest(original), b = await manifest(updated);
          assert.notEqual(a.component, b.component);
          const known = new Set(Object.values(a.modules));
          const fresh = Object.keys(b.modules).filter(file => !known.has(b.modules[file]));
          assert.ok(fresh.length && fresh.length < Object.keys(b.modules).length);
          report({name:changed, changedMs, changedWasm:fresh.length,
            changedWasmBytes:(await Promise.all(fresh.map(async f => (await readFile(join(updated,f))).length)))
              .reduce((a,b) => a+b,0)});
          await rename(updated, join(next, "edited"));
          await rename(original, updated);
          await rename(join(next, "edited"), original);
          builds.push({name:changed, counter, cljs});
        }
      }
    }
  }
  return builds;
}

const sizes = new Map();
async function size(dir, {name, counter}, paths) {
  const groups = {}, total = { count: 0, raw: 0, gzip: 0, brotli: 0 };
  for (const path of paths) {
    assert.ok(path.startsWith(name + "/site/"), path);
    const bytes = await readFile(join(dir, path));
    const key = createHash("sha256").update(bytes).digest("hex");
    if (!sizes.has(key)) sizes.set(key, { count: 1, raw: bytes.length,
      gzip: gzipSync(bytes, {level: 9}).length, brotli: brotliCompressSync(bytes).length });
    const kind = path.endsWith(".wasm") ? "wasm" : path.endsWith(".tsv") ? "fixture" :
      path.endsWith(".js") || path.endsWith(".json") ? "bindingsAndCode" : "htmlAndCss";
    const group = groups[kind] ??= { count: 0, raw: 0, gzip: 0, brotli: 0 };
    for (const [field, amount] of Object.entries(sizes.get(key))) {
      group[field] += amount;
      if (kind !== "fixture") total[field] += amount;
    }
  }
  const target = counter ? 75000 : 200000;
  report({name, groups, total, brotliTarget: target, withinTarget: total.brotli <= target});
}

async function interact(copies = 1) {
  const text = id => document.getElementById(id).textContent;
  const timings = [];
  for (let i = 0; i < 24; i++) {
    await new Promise((resolve,reject) => {
      const timeout = setTimeout(() => reject(Error("Filter did not update")), 5000);
      const observer = new MutationObserver(() => {
        if (text("count") === String(copies * (i % 2 ? 96 : 32))) {
          timings.push(performance.now() - begin);
          observer.disconnect();
          clearTimeout(timeout);
          resolve();
        }
      });
      observer.observe(document.getElementById("count"), {childList: true});
      const select = document.getElementById("service");
      select.value = i % 2 ? "" : "checkout";
      const begin = performance.now();
      select.dispatchEvent(new Event("change"));
    });
    if (text("errors") !== String(copies * (i % 2 ? 11 : 9)) ||
        text("p95") !== (i % 2 ? "935" : "1303") ||
        text("trace-id") !== "9007199254741053") throw Error("Wrong filtered results");
    await new Promise(requestAnimationFrame);
  }
  return timings;
}

async function measure(browser, url, { name, counter }, profile = false) {
  const page = await browser.newPage();
  const errors = [], results = [];
  let requests = [];
  page.on("response", r => {
    const path = new URL(r.url()).pathname;
    if (path === "/favicon.ico" || path === "/") return;
    if (!r.ok()) errors.push([path, r.status()]);
    requests.push(path.slice(1));
  });
  page.on("pageerror", e => errors.push(String(e)));
  if (profile) await page.addInitScript(instrument);
  await page.addInitScript(() => {
    new MutationObserver((_, observer) => {
      if (document.body?.dataset.ready) {
        window.readyAt = performance.now();
        observer.disconnect();
      }
    }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-ready"] });
  });
  try {
    for (const navigation of profile ? ["diagnostic"] : ["cold", "repeat"]) {
      requests = [];
      const path = "/" + name + "/site/";
      await page.goto(counter ? url + "/" : url + path + "index.html");
      if (counter) {
        const actual = await page.evaluate(async path => {
          const start = performance.now();
          const { initialize } = await import(path + "app/index.js");
          const lib = await initialize();
          try {
            const values = [lib.tick(), lib.echo("λ🚲"), lib.nextId(9007199254740993n)];
            window.readyAt = performance.now() - start;
            return values;
          } finally { lib._util.stop(); }
        }, path);
        assert.deepEqual(actual, [1, "λ🚲", 9007199254740994n]);
      } else {
        await page.waitForFunction(() => window.readyAt);
        const actual = await page.evaluate(() =>
          ["count","errors","p95","trace-id"].map(id => document.getElementById(id).textContent));
        assert.deepEqual(actual, ["96", "11", "935", "9007199254741053"]);
      }
      if (profile) {
        const { phases, readyAt, resources } = await page.evaluate(() => ({
          phases, readyAt, resources: performance.getEntriesByType("resource")
            .map(r => [new URL(r.name).pathname, r.startTime, r.responseEnd])
        }));
        const duration = pattern => {
          const entry = resources.find(([path]) => pattern.test(path));
          return entry ? entry[2] - entry[1] : null;
        };
        const span = events => Math.max(...events.map(x => x[1])) - Math.min(...events.map(x => x[0]));
        const sum = events => events.reduce((acc, [a,b]) => acc + b-a, 0);
        const { fetch, verify, compile, instance, core } = phases;
        assert.ok(fetch.length && verify.length && compile.length && instance.length, "missing phase");
        assert.equal(fetch.length, compile.length);
        assert.equal(verify.length, compile.length);
        assert.equal(phases.render.length, 2, "missing initial DOM updates");
        assert.equal(phases.subscriptions.length, 15);
        assert.deepEqual(errors, []);
        return { manifestMs: duration(/\/suss-package\.json$/),
          bindingsMs: duration(/\/bindings(-[a-f0-9]+)?\.js$/),
          sampleFetchMs: duration(/\/sample\.tsv$/),
          ingestMs: phases.parsed - phases.sample,
          prepareMs: phases.render[0] - phases.parsed,
          subscriptionsMs: phases.subscriptions.at(-1) - phases.subscriptions[0],
          sourceMs: phases.source.length ? sum(phases.source) : null,
          imports: phases.imports, exports: phases.exports, fetchMs: span(fetch), verifyMs: span(verify), compileMs: span(compile),
          loadMs: span([...fetch, ...verify, ...compile]), instanceMs: sum(instance),
          coreMs: core.length ? sum(core) : null,
          postInstanceMs: readyAt - instance.at(-1)[1],
          renderMs: phases.render[1] - phases.render[0] };
      }
      const ready = await page.evaluate(() => window.readyAt);
      const timings = counter ? [] : await page.evaluate(interact);
      if (!counter) assert.equal(timings.length, 24);
      assert.ok(requests.length, "no package responses");
      results.push({ navigation, ready, first: timings[0], timings: timings.slice(4), requests });
      assert.deepEqual(errors, []);
    }
    return results;
  } finally { await page.close(); }
}

test("Relay application comparison", { timeout: 1_800_000 }, async t => {
  const dir = await stage(t);
  report({ system: [arch(),platform(),cpus()[0].model], node: process.version,
    cli, compiler: run(cli, ["--version"]).trim(), harnessRevision: run("git", ["rev-parse","HEAD"]).trim(),
    cljsDependencies: (await readFile(join(reference,"deps.edn"),"utf8")).trim(), repeats });
  const selected = (process.env.SUSS_BROWSERS ?? "chromium,firefox,webkit").split(",");
  for (const engine of ["chromium", "firefox", "webkit"]) {
    if (!selected.includes(engine)) report({ engine, omitted: true });
  }
  const builds = await build(dir);
  const interactive = builds.filter(b => !b.counter && !b.name.endsWith("-edit"));
  const capture = process.env.SUSS_INTERACTIONS === "1" ? await prepareInteractions(dir, interactive) : null;
  const delay = Number(process.env.SUSS_BROWSER_DELAY_MS ?? 0);
  assert.ok(Number.isSafeInteger(delay) && delay >= 0);
  report({ responseDelayMs: delay });
  const url = await serve(t, dir, async () => {
    if (delay) await new Promise(resolve => setTimeout(resolve, delay));
    return false;
  });
  const assets = new Map();
  await browsers(t, url, async (page, engine) => {
    const browser = page.context().browser();
    const host = {engine, version: browser.version()};
    const samples = new Map(builds.map(({name}) => [name, []]));
    for (let i = 0; i < repeats; i++) {
      const first = i % builds.length;
      for (const build of builds.slice(first).concat(builds.slice(0, first))) {
        const pair = await measure(browser, url, build);
        samples.get(build.name).push(...pair);
        for (const sample of pair) {
          const files = new Set(sample.requests);
          if (assets.has(build.name)) assert.deepEqual(files, assets.get(build.name));
          else assets.set(build.name, files);
        }
      }
    }
    for (const navigation of ["cold", "repeat"]) {
      const runs = name => samples.get(name).filter(s => s.navigation === navigation);
      const filters = name => stats(runs(name).flatMap(r => r.timings));
      const referenceTime = filters("cljs").median;
      for (const { name, counter } of builds) {
        const data = runs(name);
        assert.equal(data.length, repeats);
        const readyMs = stats(data.map(s => s.ready));
        const requests = stats(data.map(s => s.requests.length));
        if (counter) report({...host,name,navigation,firstCallMs:readyMs,requests});
        else {
          const filterMs = filters(name);
          const ratio = referenceTime > 0 ? filterMs.median / referenceTime : null;
          report({...host,name,navigation,requests,readyMs,firstFilterMs:stats(data.map(s => s.first)),filterMs,within200ms:readyMs.median <= 200,
            filterVsCljs:ratio,within2x:ratio == null ? null : ratio <= 2});
        }
      }
    }
    if (capture) {
      const results = new Map();
      for (const build of interactive) {
        results.set(build.name, await interactions(browser, url, build, capture, interact, stats));
      }
      const referenceTime = results.get("cljs").filter.median;
      for (const [name, metrics] of results) {
        const ratio = referenceTime > 0 ? metrics.filter.median / referenceTime : null;
        report({...host, name, large:metrics, filterVsCljs:ratio, within2x:ratio == null ? null : ratio <= 2});
      }
    }
    for (const build of builds.filter(b => !b.cljs && !b.counter)) {
      const phases = [];
      for (let i = 0; i < repeats; i++) phases.push(await measure(browser, url, build, true));
      const metrics = {};
      for (const key of Object.keys(phases[0])) {
        const values = phases.map(p => p[key]);
        metrics[key] = values.every(v => v === null) ? "not separately observable" : stats(values);
      }
      report({...host,name:build.name,diagnostic:metrics});
      if (process.env.SUSS_CACHE_PROBE === "1") {
        const samples = [];
        for (let i = 0; i < repeats; i++) samples.push(await cacheProbe(t, dir, browser, build.name));
        for (const navigation of Object.keys(samples[0])) {
          const cache = {};
          for (const key of Object.keys(samples[0][navigation])) {
            cache[key] = stats(samples.map(sample => sample[navigation][key]));
          }
          report({...host,name:build.name,navigation,cache});
        }
      }
    }
  });
  for (const build of builds) await size(dir, build, assets.get(build.name));
});
