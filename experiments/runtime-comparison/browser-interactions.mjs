// Separate development builds avoid adding probes to either timed app.
import assert from "node:assert/strict";
import { cp, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { cli, run } from "../../tests/browser/runner.mjs";

const source = "experiments/runtime-comparison";
const copies = 16;

export async function prepareInteractions(dir, builds) {
  const original = await readFile("examples/browser/site/sample.tsv", "utf8");
  // Duplicate latencies deliberately. A stable sort must keep the first ID.
  const lines = original.trimEnd().split("\n");
  const text = Array.from({length:copies}, (_, i) =>
    lines.map(line => i ? line + "-" + i : line).join("\n")).join("\n");
  assert.ok(Buffer.byteLength(text) <= 256 * 1024);
  for (const build of builds) {
    const { name, cljs } = build;
    const cwd = join(dir, name);
    const probe = await readFile(join(source, "phases.sus"), "utf8");
    if (cljs) {
      await writeFile(join(cwd, "src/trace/phases.cljs"), probe +
        '\n(aset js/window "probeIngest" ingest)\n(aset js/window "probeSample" sample)\n');
      run("clojure", ["-J-Xmx1536m", "-M", "-m", "cljs.main", "-O", "advanced",
        "-o", "site/probe.js", "-c", "trace.phases"], cwd);
    } else {
      await writeFile(join(cwd, "src/trace/phases.sus"), probe);
      await cp(join(source, "phases.wit"), join(cwd, "phases.wit"));
      // This import-free model can be fully merged at the same Binaryen level.
      run(cli, ["--build-dir", join(cwd, "target"), "compile", "--target", "browser", "-n",
        "trace.phases", "-w", "phases.wit", "-o", "site/probe",
        ...(name === "default" ? [] : ["--opt-level", name.split("-")[0]])], cwd);
    }
  }
  return text;
}

async function modelTimings({path, cljs, text, copies}) {
  let probe;
  if (cljs) {
    await import(path + "probe.js");
    probe = { ingest: window.probeIngest, sample: window.probeSample };
  } else {
    const {initialize} = await import(path + "probe/index.js");
    probe = await initialize();
  }
  try {
    if (probe.ingest(text) !== 96 * copies) throw Error("Wrong capture size");
    const series = {};
    // Amortize timer quantization for the very short operations. Each call
    // crosses the public boundary and returns a checked scalar.
    for (const [kind, [key, expected]] of [
      ["count", 96 * copies], ["select", 32 * copies],
      ["sortRows", 1842], ["p95", 935],
      ["sum", 16961 * copies], ["sumRows", 16961 * copies],
      ["sortNumbers", 1842], ["errors", 11 * copies],
      ["selectAll", 96 * copies]
    ].entries()) {
      const times = [];
      let batch = 1;
      for (let i = 0; i < 24; i++) {
        let total = 0;
        const start = performance.now();
        for (let j = 0; j < batch; j++) total += probe.sample(kind);
        const elapsed = performance.now() - start;
        times.push(elapsed / batch);
        if (total !== expected * batch) throw Error("Wrong model result for " + key);
        if (i < 4 && elapsed < 2) batch = Math.min(16384, batch * (elapsed ? 2 : 16));
      }
      series[key] = times.slice(4);
    }
    return series;
  } finally { probe._util?.stop(); }
}

// Instrument a separate pass through the same controls. Count-to-timestamp
// includes guest chart computation and host calls between the two DOM writes.
function observeView() {
  const text = Object.getOwnPropertyDescriptor(Node.prototype, "textContent");
  window.views = [];
  let start;
  for (const id of ["count", "timestamp"]) {
    Object.defineProperty(document.getElementById(id), "textContent", {
      ...text,
      set(value) {
        if (id === "count") start = performance.now();
        text.set.call(this, value);
        if (id === "timestamp") views.push(performance.now() - start);
      }
    });
  }
}

export async function interactions(browser, url, {name, cljs}, text, interact, stats) {
  const page = await browser.newPage();
  const path = "/" + name + "/site/";
  try {
    await page.goto(url + path + "index.html");
    await page.waitForSelector("body[data-ready=true]");
    await page.setInputFiles("#file", {
      name: "large.tsv", mimeType: "text/tab-separated-values", buffer: Buffer.from(text)
    });
    await page.waitForFunction(n => document.getElementById("count").textContent === String(n), 96 * copies);
    const filter = await page.evaluate(interact, copies);
    await page.evaluate(observeView);
    await page.evaluate(interact, copies);
    const view = await page.evaluate(() => views);
    assert.equal(view.length, 24);
    await page.goto(url);
    const model = await page.evaluate(modelTimings, {path, cljs, text, copies});
    const metrics = {filter:filter.slice(4), view:view.slice(4), ...model};
    return Object.fromEntries(Object.entries(metrics).map(([key, values]) => [key, stats(values)]));
  } finally { await page.close(); }
}
