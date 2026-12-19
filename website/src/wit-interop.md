# WIT Interoperability

Suss resolves arbitrary WebAssembly Interface Types (WIT) worlds directly and generates canonical ABI adapters and native Suss bindings automatically—no manual glue table and no version flags required.

## Type Mapping

| WIT Type | Suss Representation | Notes |
| --- | --- | --- |
| `bool` | Boolean (`true` / `false`) | — |
| `s8`–`s64`, `u8`–`u32` | `Long` | Range-checked when leaving Suss |
| `u64` | `Long` (≤ 2⁶³−1) or `BigInt` | Range-checked when leaving Suss |
| `f32`, `f64` | `Double` | `f32` rounds when leaving Suss |
| `string` | UTF-16 string | Lone surrogates rejected at Unicode WIT boundary |
| `char` | String (one Unicode scalar) | — |
| `list<T>` | Persistent vector | Packed primitive arrays also accepted leaving Suss |
| `tuple<...>` | Persistent list | Length-checked at boundary |
| `record` | Generated `defrecord` in `suss.wit` | Keyword access (`(:field r)`), `assoc`, nominal identity (`suss.wit/->RecordName`) |
| `enum` / `flags` | Keyword / keyword set | — |
| `variant` | Tagged vector `[:case]` or `[:case payload]` | — |
| `option<T>` | `nil` or bare value (including `false`) | Nested `option<option<T>>` uses `(suss.wit/present v)` |
| `result<T, E>` | Nominal `suss.result/ok` or `suss.result/err` | Use `(suss.result/unwrap! r)` to throw on `Err` |
| `own<R>` / `borrow<R>` | Opaque resource handle | Explicit lifetime & `(suss.resource/close! h)` |
| `future<T>` / `stream<T>` | Typed async endpoint | `suss.wit.future/*`, `suss.wit.stream/*`, `(suss.async/future ...)` / `await` |

## Example: Records, Variants, Options, Results, and Async

Given a WIT interface (`api.wit`):

```wit
package suss:flagship;

interface pricing {
  record line-item {
    sku: string,
    unit-price: string,
    quantity: u32,
  }

  variant discount-tier {
    none,
    percent(u32),
    flat(string),
  }

  record quote-request {
    items: list<line-item>,
    tier: discount-tier,
    coupon: option<string>,
    tax-rate: string,
  }

  record quote {
    subtotal: string,
    discount: string,
    tax: string,
    total: string,
    item-count: u32,
    applied-coupon: option<string>,
  }

  variant pricing-error {
    empty-order,
    invalid-amount(string),
    unknown-coupon(string),
  }

  quote-order: func(req: quote-request) -> result<quote, pricing-error>;
  quote-order-async: async func(req: quote-request) -> result<quote, pricing-error>;
}

world engine {
  export pricing;
}
```

In Suss (`pricing.sus`), generated `defrecord` constructors (`suss.wit/->Quote`) and nominal results (`suss.result/ok`, `suss.result/err`) work directly:

```clojure
(ns pricing
  (:require [suss.wit :as wit]
            [suss.result :as result]
            [suss.async])
  (:require-macros [suss.async :refer [future]]))

(defn quote-order [req]
  (if (empty? (:items req))
    (result/err [:empty-order])
    (result/ok
      (wit/->Quote "60.17" "11.017" "3.93224" "53.08524" 5 (:coupon req)))))

(defn quote-order-async [req]
  (future (quote-order req)))
```

## Calling from a Rust Host

On the Rust side, standard `wasmtime::component::bindgen!` binds directly to the compiled `pricing.wasm` component (enable `wasm_gc`, `wasm_function_references`, `wasm_tail_call`, `wasm_exceptions`, `wasm_component_model_async`, and `Collector::Copying`). See [`examples/flagship/host/src/main.rs`](https://github.com/bobby/suss/blob/main/examples/flagship/host/src/main.rs) and [`examples/usermanager/`](https://github.com/bobby/suss/tree/main/examples/usermanager) for complete runnable hosts.
