// Development experiment. Run from the repository root with test:browser's
// environment, Clojure CLI and JDK 21. No Java is served to the browser.
import assert from "node:assert/strict";
import { test } from "node:test";
import { cp, mkdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { gzipSync, brotliCompressSync } from "node:zlib";
import { browsers, cli, run, serve, stage } from "../../tests/browser/runner.mjs";

const median = xs => xs.toSorted((a, b) => a - b)[Math.floor(xs.length / 2)];
const report = data => console.log(JSON.stringify(data));
const fixture = "examples/browser";
const reference = "experiments/runtime-comparison";

async function build(dir) {
  const suss = join(dir, "suss"), cljs = join(dir, "cljs");
  for (const dest of [suss, cljs]) {
    await mkdir(join(dest, "site"), { recursive: true });
    for (const file of ["index.html", "display.js", "sample.tsv", "style.css"]) {
      await cp(join(fixture, "site", file), join(dest, "site", file));
    }
  }
  for (const file of ["src", "wit", "deps.sus", "site/main.js"]) {
    await cp(join(fixture, file), join(suss, file), { recursive: true, dereference: true });
  }
  await cp(join(reference, "deps.edn"), join(cljs, "deps.edn"));
  await cp(join(reference, "browser"), join(cljs, "src"), { recursive: true });
  await cp(join(reference, "browser/main.js"), join(cljs, "site/main.js"));
  for (const name of ["model", "screen"]) {
    await cp(join(fixture, "src/trace", name + ".sus"), join(cljs, "src/trace", name + ".cljs"));
  }

  for (const [name, cwd, tool, args] of [
    ["suss", suss, cli, ["--build-dir", join(suss, "target"), "compile", "--world", ":app"]],
    ["cljs", cljs, "clojure", ["-J-Xmx1536m", "-M", "-m", "cljs.main", "-O", "advanced", "-o", "site/bundle.js", "-c", "relay.browser"]]
  ]) {
    for (const build of ["fresh", "unchanged"]) {
      const start = performance.now();
      run(tool, args, cwd);
      report({ name, build, ms: performance.now() - start });
    }
  }
}

async function size(dir, name, paths) {
  const groups = {};
  for (const path of paths) {
    const bytes = await readFile(join(dir, path));
    const kind = path.endsWith(".wasm") ? "wasm" : path.endsWith(".tsv") ? "fixture" :
      path.endsWith(".js") || path.endsWith(".json") ? "bindingsAndCode" : "htmlAndCss";
    const totals = groups[kind] ??= { count: 0, raw: 0, gzip: 0, brotli: 0 };
    totals.count++;
    totals.raw += bytes.length;
    totals.gzip += gzipSync(bytes, {level: 9}).length;
    totals.brotli += brotliCompressSync(bytes).length;
  }
  report({name, groups});
}

async function measure(browser, url, name) {
  const page = await browser.newPage();
  const files = new Set(), errors = [];
  page.on("response", r => {
    const path = new URL(r.url()).pathname;
    if (path === "/favicon.ico") return;
    if (!r.ok()) errors.push([path, r.status()]);
    files.add(path.slice(1));
  });
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(() => {
    new MutationObserver((_, observer) => {
      if (document.body?.dataset.ready) {
        window.readyAt = performance.now();
        observer.disconnect();
      }
    }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-ready"] });
  });
  try {
    await page.goto(url + "/" + name + "/site/index.html");
    await page.waitForFunction(() => window.readyAt);
    const sample = await page.evaluate(async () => {
      const text = id => document.getElementById(id).textContent;
      const initial = ["count", "errors", "p95", "trace-id"].map(text);
      const timings = [];
      for (let i = 0; i < 24; i++) {
        const start = await new Promise(resolve => {
          const observer = new MutationObserver(() => {
            if (text("count") === (i % 2 ? "96" : "32")) {
              observer.disconnect();
              resolve(begin);
            }
          });
          observer.observe(document.getElementById("count"), {childList: true});
          const select = document.getElementById("service");
          select.value = i % 2 ? "" : "checkout";
          const begin = performance.now();
          select.dispatchEvent(new Event("change"));
        });
        timings.push(performance.now() - start);
        if (text("errors") !== (i % 2 ? "11" : "9")) throw Error("Wrong filtered results");
        await new Promise(requestAnimationFrame);
      }
      return { initial, ready: window.readyAt, timings: timings.slice(4) };
    });
    assert.deepEqual(sample.initial, ["96", "11", "935", "9007199254741053"]);
    assert.deepEqual(errors, []);
    return { files, ...sample };
  } finally { await page.close(); }
}

test("Relay application comparison", {timeout: 900_000}, async t => {
  const dir = await stage(t);
  await build(dir);
  const url = await serve(t, dir);
  const assets = new Map();
  await browsers(t, url, async (page, engine) => {
    const browser = page.context().browser();
    const samples = { suss: [], cljs: [] };
    for (let i = 0; i < 5; i++) {
      for (const name of i % 2 ? ["cljs", "suss"] : ["suss", "cljs"]) {
        const sample = await measure(browser, url, name);
        samples[name].push(sample);
        if (assets.has(name)) assert.deepEqual(sample.files, assets.get(name));
        else assets.set(name, sample.files);
      }
    }
    for (const [name, runs] of Object.entries(samples)) {
      const changes = runs.flatMap(r => r.timings);
      report({ engine, version: browser.version(), name, readyMs: median(runs.map(r => r.ready)),
        filterMs: median(changes), filterP95: changes.toSorted((a,b) => a-b)[94] });
    }
  });
  for (const [name, paths] of assets) await size(dir, name, paths);
});
