import { test } from "node:test";
import assert from "node:assert/strict";
import { cp, readFile } from "node:fs/promises";
import { join } from "node:path";
import { browsers, cli, mergeSources, optimization, run, serve, stage } from "./runner.mjs";

test("Relay replay and import-free library use the same trace model", { timeout: 600_000 }, async t => {
  const dir = await stage(t);
  const fixture = "examples/browser";
  await cp(fixture, dir, {
    recursive: true, dereference: true,
    filter: path => !["site/app", "site/library", "consumer.js", "target"].includes(path.slice(fixture.length + 1))
  });
  if (mergeSources) {
    run(cli, ["compile", "--world", ":app", ...optimization], dir);
    run(cli, ["compile", "--world", ":library", ...optimization.slice(0, 2)], dir);
  } else run(cli, ["compile", ...optimization], dir);
  run("tsc", ["--strict", "--target", "es2022", "--module", "esnext",
    "--moduleResolution", "bundler", "consumer.ts"], dir);
  const text = await readFile(join(dir, "site/sample.tsv"), "utf8");
  run(cli, ["compile", "--src", "src", "-n", "trace.library", "-w", "library.wit", "-o", "library.wasm"], dir);
  const server = run(cli, ["run", "library.wasm", "--invoke", "trace-p95", "--", text], dir);
  assert.equal(server.trim(), "935");

  // A separate web root contains only the static distribution and transpiled consumer.
  const root = await stage(t);
  await cp(join(dir, "site"), join(root, "site"), { recursive: true });
  await cp(join(dir, "consumer.js"), join(root, "consumer.js"));
  const url = await serve(t, root);
  await browsers(t, url, async page => {
    const summary = await page.evaluate(async text => (await import("/consumer.js")).analyze(text), text);
    assert.deepEqual(summary, { rejected: 0, total: 96, checkoutErrors: 9, p95: 935, slowest: "9007199254741053" });
    const edgeCases = [
      "", " \t ", "00:00:00\tcheckout\t/a\t100\t0\t000007",
      "23:59:59\tcheckout\t/λ🚲\t599\t3600000\t9007199254740993",
      ...["24:00:00", "09:60:00", "09:00:60", "+1:02:03", "1:02:03", "00.00.00", "00:0x:00"]
        .map(time => time + "\tcheckout\t/b\t500\t7\tid"),
      "10:00:00\ta\t/b\t200\t4\t", "10:00:00\ta\t/b\t200\t4\tid\t",
      "01:02:03\tclient\t/c\t201\t18\tfinal"
    ].join("\r\n");
    const parsed = await page.evaluate(async input => (await import("/consumer.js")).analyze(input), edgeCases);
    assert.deepEqual(parsed, { rejected: 9, total: 3, checkoutErrors: 1, p95: 3600000, slowest: "9007199254740993" });

    const visit = async () => {
      await page.goto(url + "/site/index.html");
      await page.waitForSelector("body[data-ready=true]");
    };
    const expect = (id, value) => page.waitForFunction(([id, value]) =>
      document.getElementById(id).textContent === value, [id, String(value)], {timeout: 15000});
    await visit();
    await expect("p95", summary.p95);
    await expect("trace-id", summary.slowest);
    await expect("errors", 11);
    await expect("p50", 104);
    await expect("max", 1842);
    await page.selectOption("#service", "checkout");
    await expect("count", 32);
    await page.selectOption("#outcome", "error");
    await expect("count", summary.checkoutErrors);
    await page.click("#row1");
    await expect("route", "/v1/payment");
    await expect("elapsed", "1303 ms");
    await page.click("#next");
    await expect("pages", "2 / 2");
    await page.selectOption("#sort", "recent");
    await expect("pages", "1 / 2");
    await expect("timestamp", "14:30:40");
    await page.selectOption("#service", "catalog");
    await expect("count", 0);
    await expect("p95", "—");
    await page.selectOption("#service", "");
    await page.selectOption("#outcome", "");
    await page.click("#replay");
    await page.waitForFunction(() => document.querySelector("#state").textContent.startsWith("Replaying"));
    // Repeated clicks must not queue another replay behind the current one.
    await page.evaluate(() => document.getElementById("replay").click());
    assert.equal(await page.isDisabled("#replay"), true);
    await page.click("#pause");
    await expect("state", "Paused");
    const frozen = await page.textContent("#count");
    await page.waitForTimeout(350);
    await expect("count", frozen);
    await page.click("#pause");
    await page.waitForFunction(n => Number(document.querySelector("#count").textContent) > n, Number(frozen));
    await page.click("#stop");
    await expect("state", "Stopped");
    const stopped = await page.textContent("#count");
    await page.waitForTimeout(600);
    assert.equal(await page.textContent("#state"), "Stopped");
    assert.equal(await page.textContent("#count"), stopped);

    // Resolve File.text out of order without depending on filesystem timing.
    await page.evaluate(() => {
      const read = File.prototype.text;
      File.prototype.text = function () {
        if (this.name !== "slow.tsv") return read.call(this);
        return new Promise(resolve => {
          window.finishRead = async () => resolve(await read.call(this));
        });
      };
    });
    const slowRead = async () => {
      await page.setInputFiles("#file", {
        name: "slow.tsv", mimeType: "text/tab-separated-values",
        buffer: Buffer.from("02:03:04\tclient\t/old\t200\t18\tstale\n")
      });
      await page.waitForFunction(() => window.finishRead);
    };
    const finishRead = () => page.evaluate(async () => {
      await window.finishRead();
      delete window.finishRead;
      await new Promise(requestAnimationFrame);
    });
    await slowRead();
    await page.setInputFiles("#file", {
      name: "trace.tsv", mimeType: "text/tab-separated-values",
      buffer: Buffer.from("bad\n02:03:04\tclient\t/λ🚲\t200\t18\t000007\n")
    });
    await expect("state", "1 malformed rows");
    await finishRead();
    await expect("filename", "trace.tsv");
    await expect("trace-id", "000007");
    await expect("route", "/λ🚲");
    await page.setViewportSize({ width: 390, height: 844 });
    assert.equal(await page.evaluate(() => document.body.scrollWidth <= innerWidth), true);

    await page.route("**/sample.tsv", route => route.fulfill({ status: 503 }));
    await slowRead();
    await page.click("#replay");
    await expect("state", "HTTP 503 · Retry replay");
    await finishRead();
    await expect("filename", "trace.tsv");
    await expect("trace-id", "000007");
    await visit();
    await expect("state", "HTTP 503 · Retry replay");
    await page.unroute("**/sample.tsv");
    await page.click("#replay");
    await expect("state", "Complete");
    await expect("filename", "sample.tsv");
    assert.equal(await page.isDisabled("#pause"), true);
    assert.equal(await page.isEnabled("#replay"), true);
    await expect("p95", summary.p95);

    // Equal latencies retain arrival order in both directions. With an even
    // selection the ascending lower median is not the descending lower one.
    const tied = [0, 0, 2, 20, 3600000, 3600000].map((ms, i) =>
      "00:00:00\tclient\t/" + i + "\t" + (i % 2 ? 500 : 200) + "\t" + ms + "\t000" + i);
    await page.setInputFiles("#file", {
      name: "ties.tsv", mimeType: "text/tab-separated-values", buffer: Buffer.from(tied.join("\n"))
    });
    await expect("count", 6);
    for (const [order, id] of [["slow", "0004"], ["fast", "0000"], ["recent", "0005"]]) {
      await page.selectOption("#sort", order);
      await expect("trace-id", id);
      await expect("errors", 3);
      await expect("p50", 2);
      await expect("p95", 3600000);
      await expect("max", 3600000);
    }
  });
});
