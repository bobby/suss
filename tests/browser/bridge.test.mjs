import { test } from "node:test";
import assert from "node:assert/strict";
import { cp, mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { browsers, cli, optimization, run, serve, stage } from "./runner.mjs";

test("typed capabilities, pull streams, cancellation and host faults", { timeout: 480_000 }, async t => {
  const dir = await stage(t);
  await cp("tests/browser/bridge", dir, { recursive: true });
  await cp("runtime/browser/browser.wit", join(dir, "wit/deps/browser.wit"));
  run(cli, ["compile", ...optimization, "--world", ":app"], dir);
  const pkg = join(dir, "pkg");
  const manifest = JSON.parse(await readFile(join(pkg, "suss-package.json")));
  assert.deepEqual(Object.keys(manifest.host), ["host.d.ts", "host.js"]);
  await mkdir(join(dir, "node_modules"));
  await cp(pkg, join(dir, "node_modules/bridge-app"), { recursive: true });
  run("tsc", ["--strict", "--noEmit", "--target", "es2022", "--module", "esnext",
    "--moduleResolution", "bundler", "consumer.ts"], dir);
  const hostPath = join(pkg, "host.js");
  const original = await readFile(hostPath);
  await writeFile(hostPath, "unrelated");
  assert.throws(() => run(cli, ["compile", ...optimization, "--world", ":app"], dir), /unrelated directory/);
  assert.equal(await readFile(hostPath, "utf8"), "unrelated");
  await writeFile(hostPath, original);
  let opened = 0, closed = 0;
  const url = await serve(t, dir, (path, req, res) => {
    if (path === "/chunks") {
      const bytes = Buffer.from("λ🚃");
      res.write(bytes.subarray(0, 3));
      setTimeout(() => res.end(bytes.subarray(3)), 20);
    } else if (path === "/hold" || path === "/hold-two") {
      opened++;
      res.on("close", () => { closed++; });
      res.write("pending");
    } else if (path === "/failure") {
      res.writeHead(503).end();
    } else return false;
    return true;
  });
  await browsers(t, url, async page => {
    await page.evaluate(async () => {
      document.body.innerHTML = '<button value="tap">start</button><input value="field"><output></output>';
      const { initialize } = await import("/pkg/index.js");
      const { createBrowserHost } = await import("/pkg/host.js");
      const elements = { start: document.querySelector("button"), field: document.querySelector("input"), status: document.querySelector("output") };
      window.messages = [];
      window.setup = () => createBrowserHost({
        elements, timers: true, log: text => messages.push(text),
        requests: { ok: "/chunks", failure: "/failure", held: "/hold", second: "/hold-two" }
      });
      window.host = setup();
      window.app = await initialize(host.imports);
    });
    const empty = { subscriptions: 0, requests: 0, timers: 0 };
    await page.evaluate(() => { window.result = app.listen(); });
    await page.waitForFunction(() => host.counts().subscriptions === 1);
    await page.fill("input", "<b>λ</b>");
    await page.click("button");
    assert.equal(await page.evaluate(() => result), "tap:<b>λ</b>");
    assert.equal(await page.locator("output").textContent(), "tap:<b>λ</b>");
    assert.equal(await page.locator("output b").count(), 0);
    assert.deepEqual(await page.evaluate(() => messages), ["tap:<b>λ</b>"]);
    assert.deepEqual(await page.evaluate(() => host.counts()), empty);
    assert.equal(await page.evaluate(() => app.load("ok")), "λ🚃");
    assert.equal(await page.evaluate(() => app.load("failure")), "error:HTTP 503");
    assert.deepEqual(await page.evaluate(() => host.counts()), empty);
    const before = opened;
    await page.evaluate(() => { window.pending = Promise.all([app.listen(), app.load("held"), app.listen(), app.load("second")]); });
    await page.waitForFunction(() => host.counts().subscriptions && host.counts().requests);
    await until(() => opened === before + 2);
    const cancelled = await page.evaluate(() => { app.stop(); return pending; });
    assert.deepEqual(cancelled, ["closed", "error:closed", "closed", "error:closed"]);
    await until(() => closed === opened);
    assert.deepEqual(await page.evaluate(() => host.counts()), empty);
    await page.click("button");
    assert.deepEqual(await page.evaluate(() => messages), ["tap:<b>λ</b>"]);
    // Instance retirement also stops outstanding work without an app-level close.
    const prior = opened;
    await page.evaluate(() => {
      window.disposed = Promise.all([app.listen(), app.load("held")].map(p => p.catch(e => e.name)));
    });
    await until(() => opened > prior);
    assert.deepEqual(await page.evaluate(() => { app._util.stop(); return disposed; }), ["AbortError", "AbortError"]);
    await until(() => closed === opened);
    assert.deepEqual(await page.evaluate(() => host.counts()), empty);
    await assert.rejects(page.evaluate(() => app.load("ok")), /instance stopped/);
    await assert.rejects(page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      return initialize({});
    }), /Missing Suss host capability/);
    const startup = await page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      const { createBrowserHost } = await import("/pkg/host.js");
      const button = document.createElement("button");
      const listeners = new Set();
      button.addEventListener = (event, fn) => listeners.add(fn);
      button.removeEventListener = (event, fn) => listeners.delete(fn);
      const host = createBrowserHost({ elements: { start: button }, requests: {}, timers: true, log() {} });
      const error = await initialize(host.imports).then(() => "unexpected success", e => e.message);
      return [error, host.counts(), listeners.size];
    });
    assert.match(startup[0], /Missing browser capability field/);
    assert.deepEqual(startup.slice(1), [empty, 0]);

    const early = await page.evaluate(async () => {
      const host = setup();
      const signal = AbortSignal.abort();
      const events = host.imports["suss:browser/events@0.1.0"];
      const requests = host.imports["suss:browser/requests@0.1.0"];
      const clock = host.imports["wasi:clocks/monotonic-clock@0.3.1"];
      const tick = clock.getResolution(), mark = clock.now();
      await clock.waitUntil(mark + tick);
      const aligned = clock.now() >= mark + tick && clock.now() % tick === 0n;
      const closed = await events.next(events.listen("start", "click"), signal);
      const aborted = await requests.read(requests.open("held"), signal);
      const before = await clock.waitFor(1000000n, signal).catch(e => e.name);
      host.stop();
      const after = await clock.waitFor(1000000n).catch(e => e.name);
      return [aligned, closed, aborted, before, after, host.counts()];
    });
    assert.deepEqual(early, [true, undefined, {tag: "err", val: "closed"}, "AbortError", "AbortError", empty]);

    const failed = await page.evaluate(async () => {
      const { initialize } = await import("/pkg/index.js");
      const host = setup();
      host.imports["suss:browser/events@0.1.0"].next = async () => { throw new Error("host rejected"); };
      const instance = await initialize(host.imports);
      const reason = await instance.listen().catch(error => error.message);
      const retry = await instance.load("ok").catch(error => error.message);
      return [reason, retry, host.counts()];
    });
    assert.deepEqual(failed, ["host rejected", "Suss instance stopped", empty]);
  });
});

async function until(done) {
  for (let i = 0; i < 200; i++) {
    if (done()) return;
    await new Promise(resolve => setTimeout(resolve, 25));
  }
  assert.fail("Timed out waiting for network lifecycle");
}
