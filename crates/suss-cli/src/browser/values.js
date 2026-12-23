// Suss uses canonical UTF-16 with a code-unit count. Copy before post-return
// or resumption. No view of guest memory may survive a realloc or host call.
const decoder = new TextDecoder("utf-16le", { fatal: true, ignoreBOM: true });
const stores = {
  bool: "Uint8", char: "Uint32", u8: "Uint8", s8: "Int8", u16: "Uint16",
  s16: "Int16", u32: "Uint32", s32: "Int32", u64: "BigUint64",
  s64: "BigInt64", f32: "Float32", f64: "Float64"
};
function pair(kind) { return kind === "string" || kind === "bytes"; }

function check(kind, value) {
  let ok;
  switch (kind) {
    case "void": ok = value === undefined; break;
    case "bool": ok = typeof value === "boolean"; break;
    case "bytes": ok = value instanceof Uint8Array; break;
    case "char": case "string":
      ok = typeof value === "string" && value.isWellFormed() &&
        (kind !== "char" || [...value].length === 1);
      break;
    case "u64": case "s64":
      ok = typeof value === "bigint" &&
        (kind === "u64" ? BigInt.asUintN : BigInt.asIntN)(64, value) === value;
      break;
    case "f32": case "f64": ok = typeof value === "number"; break;
    default: {
      const signed = kind[0] === "s";
      const bound = 2 ** (Number(kind.slice(1)) - Number(signed));
      ok = Number.isInteger(value) && value >= (signed ? -bound : 0) && value < bound;
    }
  }
  if (!ok) throw new TypeError("Expected WIT " + kind);
}

function codec(options, memories, functions) {
  const memory = () => memories[options.memory].buffer;
  function lower(kind, value) {
    if (kind === "void") return [];
    if (kind === "bool") return [+value];
    if (kind === "char") return [value.codePointAt(0)];
    if (!pair(kind)) return [value];
    if (!value.length) return [0, 0];
    const size = kind === "string" ? 2 : 1;
    const ptr = functions[options.realloc](0, 0, size, size * value.length) >>> 0;
    if (kind === "string") {
      const view = new DataView(memory(), ptr, 2 * value.length);
      for (let i = 0; i < value.length; i++) view.setUint16(2 * i, value.charCodeAt(i), true);
    } else {
      new Uint8Array(memory(), ptr, value.length).set(value);
    }
    return [ptr, value.length];
  }
  function lift(kind, raw, length) {
    switch (kind) {
      case "void": return undefined;
      case "bool": return Boolean(raw);
      case "char": return String.fromCodePoint(raw);
      case "u32": return raw >>> 0;
      case "u64": return BigInt.asUintN(64, raw);
      case "string": case "bytes": {
        if (length === undefined) {
          const view = new DataView(memory(), raw >>> 0, 8);
          raw = view.getUint32(0, true);
          length = view.getUint32(4, true);
        }
        if (kind === "bytes") return new Uint8Array(memory(), raw >>> 0, length >>> 0).slice();
        return decoder.decode(new Uint8Array(memory(), raw >>> 0, 2 * (length >>> 0)));
      }
      default: return raw;
    }
  }
  function store(kind, value, ptr) {
    if (typeof kind === "object") {
      const tag = kind.option ? Number(value !== undefined) : Number(value?.tag === "err");
      new DataView(memory()).setUint8(ptr, tag);
      const payload = ptr + kind.offset;
      if (kind.option) {
        if (tag) store(kind.option, value, payload);
      } else {
        if (value?.tag !== "ok" && value?.tag !== "err") throw new TypeError("Expected WIT result");
        store(kind[value.tag], value.val, payload);
      }
      return;
    }
    check(kind, value);
    if (kind === "void") return;
    const [raw, length] = lower(kind, value);
    if (ptr === undefined) return raw;
    const view = new DataView(memory());
    if (pair(kind)) {
      view.setUint32(ptr, raw, true);
      view.setUint32(ptr + 4, length, true);
    } else {
      view["set" + stores[kind]](ptr, raw, true);
    }
  }
  return { lower, lift, store };
}
