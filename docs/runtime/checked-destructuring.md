# Checked map bindings and selectors

A required key must be present. Its value can be `nil`, `false` or an empty
collection. Use `:keys!`, `:syms!` and `:strs!` for required keyword, symbol
and string keys. Use `:req!` to rename a required key or require a nested map
entry. A missing key throws unless the pattern binds `:missing`.

```clojure
(let [{:keys! [enabled] :missing missing :as row} {:enabled false}]
  [enabled missing row])
;; [false nil {:enabled false}]

(let [{:req! {identifier :id} :missing missing} {}]
  [identifier missing])
;; [nil {:id nil}]
```

Use `:or` for defaults on optional fields. The pinned Clojure version rejects
`:defaults` as a directive and rejects defaults on required keys. A default
never overwrites an explicit `nil`. The `:as` binding holds the normalized input,
while `:all` includes defaults. Nested projections retain their input paths.

```clojure
(let [{{:keys [x] :or {x 17}} :slot :select selected :all complete} {}]
  [selected complete])
;; [{:slot {:x 17}} {:slot {:x 17}}]
```

A `selector` builds a reusable function. A single output directive returns
its value directly. Several directives return a map with nil outputs omitted.
Use `:select` for requested fields and `:excess` for unused ones. Literal keys
after `&` participate in selection without introducing locals.

```clojure
(def inspect-field
  (selector {:keys! [enabled] :select s :missing m :excess e}))

(inspect-field {})                  ;; {:select {}, :missing {:enabled nil}}
(inspect-field {:enabled nil})      ;; {:select {:enabled nil}}
(inspect-field {:enabled false})    ;; {:select {:enabled false}}
(inspect-field {:enabled 1 :id 2})  ;; {:select {:enabled 1}, :excess {:id 2}}

((selector {:keys [id & :kind] :select s}) {:id 7 :kind :ok :extra 9})
;; {:id 7, :kind :ok}
```

Selectors operate on ordinary Suss values, including records. They can prepare
inputs before a WIT call. They do not enforce the WIT type of each field.

## Reference and reproduction

The checked cases in `tests/oracle/function-parameter-cases.json` pin
`org.clojure/clojure` 1.13.0-alpha12. Existing cases use 1.12.6. Run
`python3 scripts/oracle.py record function-parameter` to compare against
both JVM versions, then `cargo test --locked -p suss-cli --test cli_portable_lang
portable_function_parameters:: -- --test-threads=2` to execute the compiled
cases in both phases. The oracle digest covers the version of each opt-in case.

The Rust expansion in `portable/hir/destructuring/checked.rs` adapts
`destmap*` and `selector-impl`. The Suss functions in
`docs/compatibility/bootstrap/checked-bindings.sus` adapt `req!`, `some-vals`
and the map projections. Both sources retain the upstream EPL 1.0 notice.

| 1.13.0-alpha12 input | SHA-256 |
| --- | --- |
| Maven jar | `3baa80069a9fc2edb1905489488b5427e6537295c98a4fa73b524b81efcf3b53` |
| `clojure/core.clj` in that jar | `3205eebe267befacb706a5e0513d6c88ee0f505b52b2b341f7ead113fa4234a6` |
