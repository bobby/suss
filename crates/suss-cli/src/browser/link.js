const links = __SUSS_LINKS__;
const world = __SUSS_WORLD__;

export async function instantiate(compile, imports) {
  const modules = await Promise.all(links.filter(([op]) => op === "module").map(([, name]) => compile(name)));
  const instances = [], functions = [], memories = [], interfaces = [], components = [];
  const tasks = taskHost(imports[Symbol.for("suss.browser.dispose")]);
  const root = Object.create(null);
  root._util = { stop: tasks.stop };

  function host(object, spec, name) {
    if (!Object.hasOwn(object, spec.key) || typeof object[spec.key] !== "function") {
      throw new TypeError("Missing Suss host function " + name);
    }
    return { spec, call: object[spec.key].bind(object) };
  }

  function lower({spec, call}, options) {
    const values = codec(options, memories, functions);
    return (...raw) => {
      let i = 0;
      const args = spec.params.map(kind => pair(kind)
        ? values.lift(kind, raw[i++], raw[i++]) : values.lift(kind, raw[i++]));
      const save = value => values.store(spec.result, value, raw[i]);
      if (options.async) return tasks.start(signal => call(...args, signal), save);
      return save(call(...args));
    };
  }

  function lift({entry, options}, spec) {
    const values = codec(options, memories, functions);
    return (...args) => {
      tasks.check();
      if (args.length !== spec.params.length) throw new TypeError("Wrong arity for " + spec.key);
      spec.params.forEach((kind, i) => check(kind, args[i]));
      const invoke = () => entry(...spec.params.flatMap((kind, i) => values.lower(kind, args[i])));
      if (options.async) {
        return tasks.run(invoke, functions[options.callback], spec.result);
      }
      return tasks.sync(() => {
        const raw = invoke();
        try { return values.lift(spec.result, raw); }
        finally { if (options.post !== undefined) functions[options.post](raw); }
      });
    };
  }

  try {
    for (const [op, a, b] of links) {
      switch (op) {
        case "module": break;
        case "instance": {
          const args = Object.fromEntries(b.map(([key, i]) => [key, instances[i]]));
          instances.push(new WebAssembly.Instance(modules[a], args).exports);
          break;
        }
        case "functions": instances.push(Object.fromEntries(a.map(([k, i]) => [k, functions[i]]))); break;
        case "function": functions.push(instances[a][b]); break;
        case "memory": memories.push(instances[a][b]); break;
        case "interface": interfaces.push(a); break;
        case "host": components.push(host(imports, world.imports[a], a)); break;
        case "method": {
          const name = interfaces[a];
          components.push(host(imports[name], world.imports[name][b], name + "#" + b));
          break;
        }
        case "intrinsic": functions.push(tasks.intrinsics[a]); break;
        case "return": functions.push(tasks.returning(codec(a, memories, functions))); break;
        case "lower": functions.push(lower(components[a], b)); break;
        case "lift": components.push({ entry: functions[a], options: b }); break;
        case "export": {
          const spec = world.exports[b];
          const fn = lift(components[a], spec);
          root[spec.key] = spec.async ? async (...args) => fn(...args) : fn;
          components.push(components[a]);
          break;
        }
        default: throw new Error("Unsupported Suss link operation " + op);
      }
    }
  } catch (error) {
    // A synchronous initializer may have acquired host resources before
    // failure. The caller cannot stop an instance it never received.
    tasks.stop(error);
    throw error;
  }
  return root;
}
