// Shared browser integration harness. Serve only staged package assets over HTTP.
import { execFileSync } from "node:child_process";
import { readFile, mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve, sep } from "node:path";
import { chromium, firefox, webkit } from "playwright";

export const cli = resolve(process.env.SUSS_CLI ?? join(process.env.CARGO_TARGET_DIR ?? "target", "debug/suss"));
// Only direct browser builds opt in. The Wasmtime reference and separate
// Jco interoperability route keep the ordinary component.
export const mergeSources = process.env.SUSS_BROWSER_MERGE === "1";
export const optimization = process.env.SUSS_BROWSER_OPT_LEVEL
  ? ["--opt-level", process.env.SUSS_BROWSER_OPT_LEVEL, ...(mergeSources ? ["--merge-sources"] : [])] : [];
// The Wasmtime and Jco references need the browser's core policy for
// byte identity, even though they emit plain components.
export const referenceEnv = {...process.env, SUSS_AOT_CORE: process.env.SUSS_AOT_CORE ?? "pruned"};
export function run(cmd, args, cwd, env = process.env) {
  return execFileSync(cmd, args, { cwd, env, encoding: "utf8", timeout: 300_000 });
}

export async function stage(t) {
  const dir = await mkdtemp(join(tmpdir(), "suss-browser-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

export async function serve(t, dir, handle = () => false) {
  const server = createServer(async (req, res) => {
    try {
      const { pathname } = new URL(req.url, "http://localhost");
      if (await handle(pathname, req, res)) return;
      if (pathname === "/") {
        res.setHeader("content-type", "text/html");
        return res.end("<!doctype html><title>Suss test</title>");
      }
      const path = resolve(dir, "." + decodeURIComponent(pathname));
      if (!path.startsWith(dir + sep)) throw new Error("outside package");
      const bytes = await readFile(path);
      const mime = { js: "text/javascript", mjs: "text/javascript", wasm: "application/wasm", json: "application/json", html: "text/html", css: "text/css" };
      res.setHeader("content-type", mime[path.split(".").at(-1)] ?? "application/octet-stream");
      res.end(bytes);
    } catch {
      res.writeHead(404).end();
    }
  });
  await new Promise((ok, reject) => server.once("error", reject).listen(0, "127.0.0.1", ok));
  t.after(() => new Promise(ok => { server.close(ok); server.closeAllConnections(); }));
  return "http://127.0.0.1:" + server.address().port;
}

export async function browsers(t, url, check) {
  const engines = { chromium, firefox, webkit };
  for (const name of (process.env.SUSS_BROWSERS ?? "chromium,firefox,webkit").split(",")) {
    const browser = await engines[name].launch({
      ...(name === "chromium" && process.env.SUSS_CHROMIUM ? { executablePath: process.env.SUSS_CHROMIUM } : {}),
    });
    try {
      t.diagnostic(name + " " + browser.version());
      const page = await browser.newPage();
      const errors = [];
      page.on("pageerror", e => errors.push(e));
      await page.goto(url);
      await check(page, name);
      if (errors.length) throw errors[0];
    } finally {
      await browser.close();
    }
  }
}
