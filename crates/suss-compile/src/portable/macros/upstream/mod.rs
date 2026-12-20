#[cfg(suss_host)]
pub(crate) mod defn;
pub(crate) mod lazy_seq;
pub(crate) mod core_macros;
pub(crate) mod state_macros;
pub(crate) mod when_let;

pub(crate) const COMPILED_MACROS: [&str; 39] = [
    "bound-fn",
    "->>",
    "assert",
    "defmethod",
    "defmulti",
    "defn",
    "defrecord",
    "delay",
    "doseq",
    "lazy-seq",
    "vswap!",
    "when-let",
    "if-some",
    "when-some",
    "with-precision",
    "case",
    "comment",
    "defn-",
    "while",
    "when-first",
    "lazy-cat",
    "some->",
    "some->>",
    "cond->",
    "cond->>",
    "condp",
    "for",
    "amap",
    "areduce",
    "doto",
    "..",
    "memfn",
    "extend-protocol",
    "with-out-str",
    "dotimes",
    "divide",
    "unsafe-bit-and",
    "unchecked-max",
    "unchecked-min",
];
