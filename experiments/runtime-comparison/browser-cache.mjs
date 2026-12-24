// Observe actual server responses separately from Resource Timing and the
// headline navigation run. An HTTP cache hit need not reach the server.
import assert from "node:assert/strict";
import { stat } from "node:fs/promises";
import { join } from "node:path";
import { serve } from "../../tests/browser/runner.mjs";

export async function cacheProbe(t, dir, browser, name) {
  const paths = [];
  const url = await serve(t, dir, (path, req, res) => {
    if (path === "/" || path === "/favicon.ico") return false;
    paths.push(path);
    const immutable = /\/(?:core|bindings|cache)-[0-9a-f]{64}\.(?:wasm|js)$/.test(path);
    res.setHeader("cache-control", immutable ? "public, max-age=31536000, immutable" : "no-cache");
    return false;
  });
  const page = await browser.newPage();
  try {
    const samples = {};
    for (const kind of ["cold", "samePage", "repeat"]) {
      if (kind !== "samePage") await page.goto(url);
      paths.length = 0;
      const metrics = await page.evaluate(async path => {
        let compilations = 0;
        const compile = WebAssembly.compile;
        WebAssembly.compile = (...args) => { compilations++; return compile(...args); };
        const start = performance.now();
        try {
          const { initialize } = await import(path + "index.js");
          const { createBrowserHost } = await import(path + "host.js");
          const host = createBrowserHost({ elements: {}, requests: {}, timers: true, log() {} });
          const display = { playback() {}, services() {}, bar() {}, row() {} };
          const app = await initialize({ ...host.imports, "relay:viewer/display@0.1.0": display });
          try { return { compilations, initializeMs: performance.now() - start }; }
          finally { app._util.stop(); }
        } finally { WebAssembly.compile = compile; }
      }, "/" + name + "/site/app/");
      const sizes = await Promise.all(paths.map(path => stat(join(dir, path))));
      samples[kind] = { ...metrics, requests: sizes.length, bytes: sizes.reduce((n, s) => n + s.size, 0) };
      assert.ok(paths.some(p => p.endsWith("/suss-package.json")));
    }
    return samples;
  } finally { await page.close(); }
}
