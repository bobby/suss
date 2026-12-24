// Runs in the browser in a separate diagnostic navigation. Wrapping imports
// can change JS/Wasm boundary costs, so keep this out of the headline runs.
export function instrument() {
  const now = () => performance.now();
  const phases = window.phases = { imports: 0, exports: 0, fetch: [], verify: [], compile: [], instance: [], core: [], render: [] };
  // Relay writes the summary first and the selected row's timestamp last.
  const text = Object.getOwnPropertyDescriptor(Node.prototype, "textContent");
  Object.defineProperty(Node.prototype, "textContent", {
    ...text,
    set(value) {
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
    if (new URL(response.url).pathname.endsWith(".wasm")) {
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
      const core = imports?.["suss.fragment.0"];
      if (core?.eval) {
        imports["suss.fragment.0"] = { ...core, eval(...values) {
          const start = now();
          try { return core.eval(...values); }
          finally { phases.core.push([start, now()]); }
        }};
      }
      const start = now();
      const instance = Reflect.construct(target, args);
      phases.instance.push([start, now()]);
      return instance;
    }
  });
}
