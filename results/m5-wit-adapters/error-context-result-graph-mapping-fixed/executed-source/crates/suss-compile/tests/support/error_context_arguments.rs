//! Original Suss context argument guards through two actual Source components.
//! MIT OR Apache-2.0. Invalid commands are paired with otherwise identical controls.
use super::source_sdk::{drive, engine};
use super::*;
use wasmtime::{
    Store,
    component::{Component, Linker},
};
#[path = "async_allocation_attempts.rs"]
mod attempts;
const WIT: &str = r#"package test:context-arguments;
interface contexts {
 record packet {context:error-context,nested:list<option<error-context>>,wide:u64,signed:s64,label:string}
 take:func(value:packet,ticket:u32,tail:u32)->packet;
 take-async:async func(value:packet,ticket:u32,tail:u32)->packet;
 close:func(ticket:u32)->bool;entries:func()->u32;live:func()->u32;
}
world provider {export api:contexts;}
world caller {import api:contexts;export exercise:async func(kind:u32,asynchronous:bool,invalid:bool,wide:u64,signed:s64,label:string)->tuple<u32,u32,u32,u64,s64,string>;}
"#;
const PROVIDER: &str = r#"(ns app (:require [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future]]))
(def calls (atom 0)) (def held (atom {}))
(defn entries [] @calls)
(defn live [] (count @held))
(defn close [ticket]
 (if-let [values (get @held ticket)]
  (do (doseq [value values] (suss.error-context/close! value) (suss.error-context/close! value)) (swap! held dissoc ticket) true) false))
(defn take-value [value ticket tail]
 (swap! calls inc)
 (when-not (and (= ticket 7) (= tail 42) (empty? @held)) (throw "context provider received invalid arguments"))
 (let [values [(:context value) (second (get (:nested value) 0)) (second (get (:nested value) 2))]]
  (doseq [context values]
   (when-not (= (:label value) (suss.error-context/debug-message context)) (throw "context provider decoded wrong message")))
  (swap! held assoc ticket values) value))
(defn take [value ticket tail] (take-value value ticket tail))
(defn take-async [value ticket tail] (future (take-value value ticket tail)))"#;
const CALLER: &str = r#"(ns app (:require [host] [suss.async] [suss.error-context]) (:require-macros [suss.async :refer [future await]]))
(defn rejected [f] (try (do (f) false) (catch :default error true)))
(defn reject-arguments [kind asynchronous value closed]
 (let [effects (atom [])
       bad (case kind
        0 (assoc value :context 7)
        1 (assoc value :context {:context (:context value)})
        2 (assoc value :context [(:context value)])
        3 (assoc value :context closed)
        4 (assoc value :nested [[:some (:context value)] [:some closed]])
        5 (assoc value :nested [[:some (:context value)] [:some {}]])
        6 (assoc value :nested "not-a-list")
        7 (assoc value :nested [[:unknown (:context value)]])
        8 (assoc value :nested [[:some (:context value) (:context value)]])
        9 (assoc value :wide -1)
        10 (assoc value :signed 18446744073709551615N)
        11 (assoc value :label 7)
        12 (dissoc value :context)
        13 (assoc value :unknown (:context value)) value)
       bad-ticket (if (= kind 15) "bad-ticket" 7) bad-tail (if (= kind 14) -1 42)]
  (when-not
   (rejected (fn []
    (if asynchronous
     (host/take-async
      (do (swap! effects conj 1) bad)
      (do (swap! effects conj 2) (if (= kind 16) (throw :argument) bad-ticket))
      (do (swap! effects conj 3) bad-tail))
     (host/take
      (do (swap! effects conj 1) bad)
      (do (swap! effects conj 2) (if (= kind 16) (throw :argument) bad-ticket))
      (do (swap! effects conj 3) bad-tail)))))
   (throw "invalid context call did not reject synchronously"))
  (when-not (= @effects (if (= kind 16) [1 2] [1 2 3])) (throw "context argument evaluation order changed"))
  (reduce (fn [code step] (+ (* code 4) step)) 0 @effects)))
(defn exercise [kind asynchronous invalid wide signed label]
 (future
  (let [a (suss.error-context/new label) closed (suss.error-context/new label)
        value {:context a :nested [[:some a] [:none] [:some a]] :wide wide :signed signed :label label}
        before (host/entries)]
   (suss.error-context/close! closed)
   (let [steps (if invalid (reject-arguments kind asynchronous value closed) 0)]
    (when-not (and (= before (host/entries)) (= 0 (host/live)) (= label (suss.error-context/debug-message a)))
     (throw "invalid context arguments reached provider or changed valid prefix"))
    (let [returned (if asynchronous (await (host/take-async value 7 42)) (host/take value 7 42))
          owners [(:context returned) (second (get (:nested returned) 0)) (second (get (:nested returned) 2))]]
     (when-not (and (= (inc before) (host/entries)) (= 1 (host/live)) (host/close 7) (not (host/close 7)) (= 0 (host/live)))
      (throw "valid context provider did not enter/close exactly once"))
     (suss.error-context/close! a)
     (let [text (suss.error-context/debug-message (first owners))]
      (when-not (and (= wide (:wide returned)) (= signed (:signed returned)) (= label (:label returned)) (= label text))
       (throw "context argument control changed exact payload"))
      (doseq [owner owners] (when-not (= label (suss.error-context/debug-message owner)) (throw "repeated context copy changed"))
       (suss.error-context/close! owner) (suss.error-context/close! owner)
       (when-not (rejected (fn [] (suss.error-context/debug-message owner))) (throw "closed return alias revived")))
      [steps kind 1 (:wide returned) (:signed returned) text]))))))"#;
fn artifact(output: &std::path::Path, name: &str, bytes: &[u8]) {
    std::fs::write(output.join(format!("{name}.wasm")), bytes).unwrap();
    println!(
        "error-context-arguments artifact={name} bytes={} sha256={:x}",
        bytes.len(),
        Sha256::digest(bytes)
    );
}
#[test]
fn invalid_context_inputs_preserve_source_order_before_transfer_allocation_and_provider_effects() {
    let dir = tempfile::tempdir().unwrap();
    let provider = dir.path().join("provider.sus");
    let caller = dir.path().join("caller.sus");
    let wit = dir.path().join("api.wit");
    std::fs::write(&provider, PROVIDER).unwrap();
    std::fs::write(&caller, CALLER).unwrap();
    std::fs::write(&wit, WIT).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let output = std::env::var_os("SUSS_TYPED_VALUE_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    for (role, program) in [("provider", PROVIDER), ("caller", CALLER)] {
        std::fs::write(
            output.join(format!("error-context-arguments-{role}.sus")),
            program,
        )
        .unwrap();
        std::fs::write(
            output.join(format!("error-context-arguments-{role}.wit")),
            WIT,
        )
        .unwrap();
        println!(
            "public-file-aot error-context-arguments role={role} compiler-source-sha256={} Source-sha256={:x} WIT-sha256={:x}",
            suss_compile::compiler_source_sha256(),
            Sha256::digest(program),
            Sha256::digest(WIT)
        );
    }
    let provider = compile_file_with_options(
        &provider,
        &wit,
        Some("provider"),
        &[],
        &AotOptions {
            exports: ["take", "take-async", "close", "entries", "live"]
                .into_iter()
                .map(|n| (format!("api#{n}"), Symbol::namespaced("app", n)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let caller = compile_file_with_options(
        &caller,
        &wit,
        Some("caller"),
        &[],
        &AotOptions {
            imports: ["take", "close", "entries", "live"]
                .into_iter()
                .map(|n| (format!("api#{n}"), Symbol::namespaced("host", n)))
                .collect(),
            async_imports: vec![suss_compile::portable_aot::AsyncImportMapping {
                wit_name: "api#take-async".into(),
                source: Symbol::namespaced("host", "take-async"),
            }],
            exports: vec![("exercise".into(), Symbol::namespaced("app", "exercise"))],
            ..Default::default()
        },
    )
    .unwrap();
    for (role, bytes) in [("provider", &provider), ("caller", &caller)] {
        artifact(
            &output,
            &format!("error-context-arguments-{role}-production"),
            bytes,
        );
    }
    let provider_readonly = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&provider),
    );
    let caller_readonly = super::source_runtime::observe(
        &super::source_runtime::canonical_stats::instrument(&caller),
    );
    assert!(provider_readonly.starts_with(&provider) && caller_readonly.starts_with(&caller));
    for (role, bytes) in [
        ("provider", &provider_readonly),
        ("caller", &caller_readonly),
    ] {
        artifact(
            &output,
            &format!("error-context-arguments-{role}-readonly"),
            bytes,
        );
    }
    let provider_observed = attempts::instrument_canonical_allocator(&provider_readonly);
    let caller_observed = attempts::instrument_canonical_allocator(&caller_readonly);
    for (observe, provider, caller) in [
        (false, provider, caller),
        (true, provider_observed, caller_observed),
    ] {
        let bytes = super::composites::compose(&provider, &caller, 2);
        for (role, bytes) in [
            ("provider", &provider),
            ("caller", &caller),
            ("composed", &bytes),
        ] {
            artifact(
                &output,
                &format!("error-context-arguments-{role}-observed-{observe}"),
                bytes,
            );
        }
        let component = Component::new(engine(), &bytes).unwrap();
        let mut store = Store::new(engine(), ());
        store.set_fuel(300_000_000).unwrap();
        macro_rules! healthy{($v:expr)=>{match $v{Ok(v)=>v,Err(e)=>{drop(store);panic!("context arguments entire failed Store consumed before Native-only error: {e:#}")}}};}
        let instance = healthy!(drive(
            Linker::<()>::new(engine()).instantiate_async(&mut store, &component)
        ));
        let caller_view = instance
            .get_export_index(&mut store, None, "caller-view")
            .unwrap();
        let provider_view = instance
            .get_export_index(&mut store, None, "source-view")
            .unwrap();
        let index = instance
            .get_export_index(&mut store, Some(&caller_view), "exercise")
            .unwrap();
        let exercise=healthy!(instance.get_typed_func::<(u32,bool,bool,u64,i64,String),((u32,u32,u32,u64,i64,String),)>(&mut store,index));
        let mut counters = Vec::new();
        if observe {
            for view in [&provider_view, &caller_view] {
                let mut group = Vec::new();
                for name in [
                    "error-context-stats",
                    "error-context-drops",
                    "canonical-stats",
                    "canonical-allocation-attempts",
                ] {
                    let index = instance
                        .get_export_index(&mut store, Some(view), name)
                        .unwrap();
                    group.push(healthy!(
                        instance.get_typed_func::<(), (u64,)>(&mut store, index)
                    ));
                }
                counters.push(group);
            }
        }
        let mut completed = 0u64;
        for asynchronous in [false, true] {
            for kind in 0..17u32 {
                let wide = u64::MAX - u64::from(kind) * 19;
                let signed = i64::MIN + i64::from(kind) * 37;
                let label = match kind % 3 {
                    0 => String::new(),
                    1 => format!("arguments:{kind}:λ🦀\0é"),
                    _ => format!("雪\0{kind}"),
                };
                let mut control = None;
                for invalid in [false, true] {
                    store.set_fuel(300_000_000).unwrap();
                    let mut before = [0u64; 2];
                    if observe {
                        for i in 0..2 {
                            before[i] =
                                healthy!(drive(counters[i][3].call_async(&mut store, ()))).0;
                        }
                    }
                    let actual = healthy!(drive(exercise.call_async(
                        &mut store,
                        (kind, asynchronous, invalid, wide, signed, label.clone())
                    )))
                    .0;
                    assert_eq!(
                        actual,
                        (
                            if invalid {
                                if kind == 16 { 6 } else { 27 }
                            } else {
                                0
                            },
                            kind,
                            1,
                            wide,
                            signed,
                            label.clone()
                        )
                    );
                    completed += 1;
                    healthy!(store.gc(None));
                    if observe {
                        let mut delta = [0u64; 2];
                        for i in 0..2 {
                            let all = healthy!(drive(counters[i][0].call_async(&mut store, ()))).0;
                            let created = completed * if i == 0 { 3 } else { 5 };
                            assert_eq!((all >> 32, all & 0xffffffff), (created, 0));
                            assert_eq!(
                                healthy!(drive(counters[i][1].call_async(&mut store, ()))).0,
                                created
                            );
                            assert_eq!(
                                healthy!(drive(counters[i][2].call_async(&mut store, ()))).0,
                                0
                            );
                            delta[i] = healthy!(drive(counters[i][3].call_async(&mut store, ()))).0
                                - before[i];
                            assert!(delta[i] > 0);
                        }
                        if invalid {
                            assert_eq!(
                                Some(delta),
                                control,
                                "invalid context arguments added canonical allocation attempts"
                            );
                        } else {
                            control = Some(delta);
                        }
                        println!(
                            "error-context-arguments-allocation async={asynchronous} kind={kind} invalid={invalid} provider-delta={} caller-delta={} actual-order-code={}",
                            delta[0], delta[1], actual.0
                        );
                    }
                }
            }
        }
        println!(
            "error-context-arguments observed={observe} invalid-cases-per-mode=17 modes=2 paired-commands=68 successful-provider-entries=68 repeated-reference-leaves=3 exact-source-order=true forged-closed-late-invalid-and-Source-throw=true extra-invalid-transfer-allocations=0 local-live-end=0 buffer-end=0 exact-wide-signed-Unicode-NUL-empty-Native-decode=true move-semantics-not-invented=true"
        );
    }
}
