// Imports for suss:browser@0.1.0 and the WASI monotonic clock. Each host
// instance owns its subscriptions, timers and requests. No ambient selectors.
export function createBrowserHost({ elements, requests, log, timers = false, eventLimit = 32 } = {}) {
  if (!Number.isSafeInteger(eventLimit) || eventLimit < 1) throw new RangeError("Invalid event limit");
  const imports = Object.create(null);
  const events = new Map(), bodies = new Map(), waits = new Set();
  let next = 1, stopped = false;
  function grant(table, name) {
    if (stopped) throw new Error("Browser host stopped");
    if (!Object.hasOwn(table, name)) throw new Error("Missing browser capability " + name);
    return table[name];
  }
  function textValue(element) {
    return String(element.value ?? "");
  }
  function allocate(table, item) {
    if (next > 0xffffffff) throw new RangeError("Browser handles exhausted");
    table.set(next, item);
    return next++;
  }

  if (log) imports["suss:browser/console@0.1.0"] = { log(message) { log(message); } };
  if (elements) {
    imports["suss:browser/dom@0.1.0"] = {
      setText(name, text) { grant(elements, name).textContent = text; },
      value(name) { return textValue(grant(elements, name)); }
    };
    imports["suss:browser/events@0.1.0"] = {
      listen(name, event) {
        if (!["click", "change", "input"].includes(event)) throw new Error("Unsupported event " + event);
        const element = grant(elements, name);
        const queue = [];
        const item = { queue, close };
        function receive() {
          const value = textValue(element);
          if (item.resolve) {
            const resolve = item.resolve;
            item.resolve = undefined;
            resolve(value);
          } else {
            if (queue.length === eventLimit) queue.shift();
            queue.push(value);
          }
        }
        function close() {
          element.removeEventListener(event, receive);
          item.resolve?.(undefined);
          queue.length = 0;
        }
        const id = allocate(events, item);
        element.addEventListener(event, receive);
        return id;
      },
      async next(id, signal) {
        const item = events.get(id);
        if (!item) return undefined;
        if (item.resolve) throw new Error("Concurrent event read");
        const abort = () => { item.close(); events.delete(id); };
        if (signal?.aborted) { abort(); return undefined; }
        if (item.queue.length) return item.queue.shift();
        signal?.addEventListener("abort", abort, { once: true });
        try { return await new Promise(resolve => { item.resolve = resolve; }); }
        finally { signal?.removeEventListener("abort", abort); }
      },
      close(id) {
        events.get(id)?.close();
        events.delete(id);
      }
    };
  }

  if (requests) {
    imports["suss:browser/requests@0.1.0"] = {
      open(name) {
        const url = new URL(grant(requests, name), location.href);
        if (!["http:", "https:"].includes(url.protocol)) throw new Error("Unsupported request scheme");
        const controller = new AbortController();
        // Fetch starts on first pull so an unused handle cannot trigger a rejection.
        return allocate(bodies, { url, controller });
      },
      async read(id, signal) {
        const item = bodies.get(id);
        if (!item) return { tag: "err", val: "closed" };
        if (item.reading) return { tag: "err", val: "busy" };
        if (signal?.aborted) {
          closeRequest(id);
          return { tag: "err", val: "closed" };
        }
        item.reading = true;
        const abort = () => closeRequest(id);
        signal?.addEventListener("abort", abort, { once: true });
        let more = false;
        try {
          if (!item.reader) {
            const response = await fetch(item.url, {
              signal: item.controller.signal, credentials: "omit", redirect: "error"
            });
            if (!response.ok) return { tag: "err", val: "HTTP " + response.status };
            if (!response.body) return { tag: "ok", val: undefined };
            item.reader = response.body.pipeThrough(new TextDecoderStream("utf-8", { fatal: true })).getReader();
          }
          const { value, done } = await item.reader.read();
          if (!bodies.has(id)) return { tag: "err", val: "closed" };
          more = !done;
          return { tag: "ok", val: value };
        } catch {
          return { tag: "err", val: item.controller.signal.aborted ? "closed" : "fetch failed" };
        } finally {
          item.reading = false;
          signal?.removeEventListener("abort", abort);
          if (!more) closeRequest(id);
        }
      },
      close: closeRequest
    };
  }
  function closeRequest(id) {
    const item = bodies.get(id);
    if (!item) return;
    bodies.delete(id);
    item.controller.abort();
    if (item.reader) item.reader.cancel().catch(() => {}).finally(() => item.reader.releaseLock());
  }

  if (timers) {
    const tick = 1000000n;
    const now = () => BigInt(Math.floor(performance.now())) * tick;
    const precise = () => BigInt(Math.floor(performance.now() * 1e6));
    function waitUntil(mark, signal, clock = now) {
      return new Promise((resolve, reject) => {
        function schedule() {
          const remaining = mark - clock();
          if (remaining <= 0n) {
            signal?.removeEventListener("abort", cancel);
            waits.delete(cancel);
            resolve();
          } else {
            timer = setTimeout(schedule, Math.min(2147483647, Math.ceil(Number(remaining) / 1e6)));
          }
        }
        function cancel() {
          clearTimeout(timer);
          signal?.removeEventListener("abort", cancel);
          waits.delete(cancel);
          reject(new DOMException("Timer cancelled", "AbortError"));
        }
        let timer;
        if (stopped || signal?.aborted) return cancel();
        waits.add(cancel);
        signal?.addEventListener("abort", cancel, { once: true });
        schedule();
      });
    }
    imports["wasi:clocks/types@0.3.1"] = {};
    imports["wasi:clocks/monotonic-clock@0.3.1"] = {
      now, getResolution: () => tick, waitUntil,
      waitFor: (duration, signal) => waitUntil(precise() + duration, signal, precise)
    };
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    for (const item of events.values()) item.close();
    events.clear();
    for (const id of bodies.keys()) closeRequest(id);
    for (const cancel of waits) cancel();
    waits.clear();
  }
  function counts() {
    return { subscriptions: events.size, requests: bodies.size, timers: waits.size };
  }
  imports[Symbol.for("suss.browser.dispose")] = stop;
  return { imports, stop, counts };
}
