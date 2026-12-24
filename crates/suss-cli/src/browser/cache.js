// One module map per realm and package directory. Never retain an import
// object, instance, task, memory or unverified response in the cache.
export const sussAssetId = "__SUSS_CACHE_ID__";
const modules = new Map();
// A large component may have more outstanding requests than the LRU
// holds. Share all pending work and release it on either outcome.
const loading = new Map();
const maxEntries = 128;
const maxSourceBytes = 32 * 1024 * 1024;
let sourceBytes = 0;
const failed = new Set();

async function verified(name, digest, key) {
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
  modules.set(key, { module, size: bytes.byteLength });
  sourceBytes += bytes.byteLength;
  while (modules.size > maxEntries || sourceBytes > maxSourceBytes) {
    const [oldest, entry] = modules.entries().next().value;
    modules.delete(oldest);
    sourceBytes -= entry.size;
  }
  return module;
}

export function compile(identity, name, digest) {
  if (name !== `core-${digest}.wasm`) throw new Error(`Suss module mismatch for ${name}`);
  const key = JSON.stringify([identity, digest]);
  const entry = modules.get(key);
  if (entry) {
    modules.delete(key);
    modules.set(key, entry);
    return entry.module;
  }
  if (!loading.has(key)) {
    loading.set(key, verified(name, digest, key).catch(error => {
      if (failed.size >= maxEntries) failed.delete(failed.values().next().value);
      failed.add(name);
      throw error;
    }).finally(() => loading.delete(key)));
  }
  return loading.get(key);
}
