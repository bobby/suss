import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { browsers, cli, run, serve, stage } from "./runner.mjs";

test("a generated browser project displays its compiled answer", { timeout: 480_000 }, async t => {
  const parent = await stage(t);
  run(cli, ["-Srepro", "new", "browser", "org.example/first-page"], parent);
  const dir = join(parent, "first-page");
  assert.throws(() => run(cli, ["-Srepro", "new", "browser", "org.example/first-page"], parent));
  const url = await serve(t, dir);
  const source = join(dir, "src/org/example/first_page.cljc");
  const original = await readFile(source, "utf8");
  assert.match(original, /\(defn answer \[\] 42\)/);
  for (const answer of ["42", "43"]) {
    await writeFile(source, original.replace("[] 42", `[] ${answer}`));
    for (const command of ["check", "compile"]) {
      run(cli, ["-Srepro", command, "--build", "app"], dir);
    }
    await browsers(t, url, async page => {
      const errors = [];
      page.on("pageerror", error => errors.push(error.message));
      await page.goto(url + "/index.html");
      await page.waitForFunction(() => document.querySelector("output").textContent !== "Loading…");
      assert.equal(await page.textContent("output"), answer);
      assert.deepEqual(errors, []);
    });
  }
});
