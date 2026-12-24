// Runs in the browser in a separate diagnostic navigation. Wrapping imports
// can change JS/Wasm boundary costs, so keep this out of the headline runs.
export function instrument() {
  const now = () => performance.now();
  const phases = window.phases = { imports: 0, exports: 0, fetch: [], verify: [], compile: [], instance: [],
    core: [], source: [], subscriptions: [], render: [] };
  const listen = Element.prototype.addEventListener;
  Element.prototype.addEventListener = function (...args) {
    if (this.id && ["click", "change"].includes(args[0])) phases.subscriptions.push(now());
    return listen.apply(this, args);
  };
  // Relay writes the summary first and the selected row's timestamp last.
  const text = Object.getOwnPropertyDescriptor(Node.prototype, "textContent");
  Object.defineProperty(Node.prototype, "textContent", {
    ...text,
    set(value) {
      if (this.id === "filename") phases.parsed = now();
      if (this.id === "count" && value === "96") phases.render.push(now());
      text.set.call(this, value);
      if (this.id === "timestamp" && phases.render.length === 1) phases.render.push(now());
    }
  });
  const time = (fn, spans) => async function (...args) {
    const start = now();
    try { return await fn.apply(this, args); }
    finally { spans.push([start, now()]); }
  };
  const fetch = window.fetch;
  window.fetch = async function (...args) {
    const start = now();
    const response = await fetch.apply(this, args);
    const path = new URL(response.url).pathname;
    if (path.endsWith("/sample.tsv")) phases.sample = start;
    if (path.endsWith(".wasm")) {
      const read = response.arrayBuffer.bind(response);
      response.arrayBuffer = async () => {
        const bytes = await read();
        phases.fetch.push([start, now()]);
        return bytes;
      };
    }
    return response;
  };
  crypto.subtle.digest = time(crypto.subtle.digest, phases.verify);
  WebAssembly.compile = time(WebAssembly.compile, phases.compile);
  WebAssembly.Instance = new Proxy(WebAssembly.Instance, {
    construct(target, args) {
      phases.imports += WebAssembly.Module.imports(args[0]).length;
      phases.exports += WebAssembly.Module.exports(args[0]).length;
      const imports = args[1];
      // Only the outer driver imports both core and the ordered source
      // loader. Measuring its nested fragment calls as well would double count.
      if (imports?.["suss.fragment.0"]?.eval) {
        const source = imports["suss.load"] ? "suss.load" : "suss.fragment.1";
        for (const [name, spans] of [["suss.fragment.0", phases.core], [source, phases.source]]) {
          const exports = imports[name];
          if (!exports?.eval) continue;
          imports[name] = { ...exports, eval(...values) {
            const start = now();
            try { return exports.eval(...values); }
            finally { spans.push([start, now()]); }
          }};
        }
      }
      const start = now();
      const instance = Reflect.construct(target, args);
      phases.instance.push([start, now()]);
      return instance;
    }
  });
}
