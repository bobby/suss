// One module map per realm and package directory. Never retain an import
// object, instance, task, memory or unverified response in the cache.
const modules = new Map();
const maxEntries = 128;
const maxSourceBytes = 32 * 1024 * 1024;
let sourceBytes = 0;
const failed = new Set();

function remove(key, entry) {
  if (modules.get(key) !== entry) return;
  modules.delete(key);
  sourceBytes -= entry.size;
}

function trim() {
  while (modules.size > maxEntries || sourceBytes > maxSourceBytes) {
    remove(...modules.entries().next().value);
  }
}

async function verified(name, digest, entry) {
  const response = await fetch(new URL(name, import.meta.url),
    { cache: failed.delete(name) ? "reload" : "default" });
  if (!response.ok) throw new Error(`Suss asset ${name} returned HTTP ${response.status}`);
  const bytes = await response.arrayBuffer();
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  const hex = Array.from(hash, b => b.toString(16).padStart(2, "0")).join("");
  if (hex !== digest) throw new Error(`Suss module mismatch for ${name}`);
  let module;
  try {
    module = await WebAssembly.compile(bytes);
  } catch (cause) {
    throw new Error(`Cannot compile ${name}. Suss requires WasmGC, typed functions, tail calls and exceptions. ${cause.message}`, {cause});
  }
  if (modules.get(entry.key) === entry) {
    entry.size = bytes.byteLength;
    sourceBytes += entry.size;
    trim();
  }
  return module;
}

export function compile(identity, name, digest) {
  if (name !== `core-${digest}.wasm`) throw new Error(`Suss module mismatch for ${name}`);
  const key = JSON.stringify([identity, digest]);
  let entry = modules.get(key);
  if (entry) {
    modules.delete(key);
  } else {
    entry = { key, size: 0 };
    entry.promise = verified(name, digest, entry).catch(error => {
      if (failed.size >= maxEntries) failed.delete(failed.values().next().value);
      failed.add(name);
      remove(key, entry);
      throw error;
    });
  }
  modules.set(key, entry);
  trim();
  return entry.promise;
}
