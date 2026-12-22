// Canonical callback adapter for Suss's async driver. The guest owns the
// scheduler, continuations, task scopes and cancellation of descendants.
function taskHost(dispose) {
  const pending = new Set(), handles = new Map();
  let current, next = 1, stopped = false;
  function check() {
    if (stopped) throw new Error("Suss instance stopped");
    if (current) throw new Error("Cannot reenter a running Suss instance");
  }
  function sync(call) {
    check();
    current = {};
    try { return call(); }
    catch (error) {
      stop(error ?? new Error("Suss entry failed"));
      throw error;
    } finally { current = undefined; }
  }
  function allocate(record) {
    const id = next++;
    handles.set(id, record);
    return id;
  }
  function finish(task, error) {
    pending.delete(task);
    clearTimeout(task.timer);
    for (const [id, item] of handles) if (item.owner === task) handles.delete(id);
    if (error !== undefined) task.reject(error);
    else task.resolve(task.value);
  }
  function stop(error = new DOMException("Suss instance stopped", "AbortError")) {
    if (stopped) return;
    stopped = true;
    for (const item of handles.values()) item.controller?.abort();
    for (const task of pending) finish(task, error);
    handles.clear();
    dispose?.();
  }
  function dispatch(task, call) {
    if (!pending.has(task)) return;
    current = task;
    try {
      const code = call();
      task.waiting = 0;
      switch (code & 15) {
        case 0:
          if (!task.returned) throw new Error("Suss task exited without returning");
          finish(task, task.failure);
          break;
        case 1: // Yield to the browser event loop before resuming.
          task.timer = setTimeout(() => dispatch(task, () => task.callback(0, 0, 0)), 0);
          break;
        case 2:
          task.waiting = code >>> 4;
          for (const [id, item] of handles) if (item.set === task.waiting) notify(id);
          break;
        default: throw new Error("Invalid Suss callback code " + code);
      }
    } catch (error) {
      stop(error ?? new Error("Suss task failed"));
    } finally { current = undefined; }
  }
  function notify(id) {
    const item = handles.get(id);
    if (!item?.event || !item.set || item.owner.waiting !== item.set || item.queued) return;
    item.queued = true;
    queueMicrotask(() => {
      item.queued = false;
      if (!handles.has(id) || !item.set || item.owner.waiting !== item.set) return;
      const event = item.event;
      item.event = undefined;
      dispatch(item.owner, () => item.owner.callback(event, id, item.status));
    });
  }
  function run(entry, callback, result) {
    return new Promise((resolve, reject) => {
      const task = { resolve, reject, callback, result, context: 0 };
      pending.add(task);
      dispatch(task, entry);
    });
  }
  function start(call, save) {
    const owner = current;
    const item = { owner, status: 1, controller: new AbortController() };
    const id = allocate(item);
    Promise.resolve().then(() => {
      if (handles.has(id)) return call(item.controller.signal);
    }).then(value => {
      if (!handles.has(id)) return;
      save(value);
      item.status = 2;
      item.event = 1;
      notify(id);
    }).catch(error => {
      if (handles.has(id)) stop(error ?? new Error("Suss host promise rejected"));
    });
    return (id << 4) | 1; // STARTED
  }
  const intrinsics = {
    context: () => current.context,
    setContext: value => { current.context = value; },
    newSet: () => allocate({ owner: current }),
    dropSet: id => handles.delete(id),
    join(id, set) {
      handles.get(id).set = set;
      notify(id);
    },
    drop: id => handles.delete(id),
    cancel(id) {
      const item = handles.get(id);
      if (item.status === 2) return 2;
      item.controller.abort();
      return 4;
    },
    cancelTask() {
      current.returned = true;
      current.failure = new DOMException("Suss task cancelled", "AbortError");
    },
    // Unit futures signal a later callback when a source continuation wakes.
    wakePair() {
      const reader = allocate({ owner: current });
      const writer = allocate({ owner: current, reader });
      return (BigInt(writer) << 32n) | BigInt(reader);
    },
    wakeRead: () => -1,
    wakeWrite(writer) {
      const id = handles.get(writer).reader;
      const item = handles.get(id);
      item.event = 4;
      item.status = 0;
      notify(id);
      return 0;
    },
    wakeCancel: () => 0
  };
  function returning(values) {
    return (...raw) => {
      current.value = values.lift(current.result, ...raw);
      current.returned = true;
    };
  }
  return { intrinsics, returning, start, run, sync, check, stop };
}
