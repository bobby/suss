import { test } from "node:test";
import assert from "node:assert/strict";
import { cp } from "node:fs/promises";
import { join } from "node:path";
import { browsers, cli, run, serve, stage } from "./runner.mjs";

test("typed capabilities, pull streams, cancellation and host faults", { timeout: 480_000 }, async t => {
  const dir = await stage(t);
  await cp("tests/browser/bridge", dir, { recursive: true });
  await cp("runtime/browser/browser.wit", join(dir, "wit/deps/browser.wit"));
  run(cli, ["compile", "--world", ":app"], dir);
  run("tsc", ["--strict", "--noEmit", "--target", "es2022", "--module", "esnext",
    "--moduleResolution", "bundler", "consumer.ts"], dir);
  let opened = 0, closed = 0;
  const url = await serve(t, dir, (path, req, res) => {
    if (path === "/chunks") {
      const bytes = Buffer.from("λ🚃");
      res.write(bytes.subarray(0, 3));
      setTimeout(() => res.end(bytes.subarray(3)), 20);
    } else if (path === "/hold") {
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
        requests: { ok: "/chunks", failure: "/failure", held: "/hold" }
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
    await page.evaluate(() => { window.pending = Promise.all([app.listen(), app.load("held")]); });
    await page.waitForFunction(() => host.counts().subscriptions && host.counts().requests);
    await until(() => opened > before);
    const cancelled = await page.evaluate(() => { app.stop(); return pending; });
    assert.deepEqual(cancelled, ["closed", "error:closed"]);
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
