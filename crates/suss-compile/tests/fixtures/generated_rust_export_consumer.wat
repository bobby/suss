;; Original test composition. Replace the two empty sections with exact Suss
;; and pinned Rust consumer components. The native gate belongs only to Rust.
(component
 (import "work" (func $work async (param "value" u32) (result u32)))
 (import "gate" (func $gate (result bool)))
 (component $suss)
 (instance $suss (instantiate $suss (with "work" (func $work))))
 (alias export $suss "run" (func $run))
 (alias export $suss "run-alt" (func $alt))
 (alias export $suss "peek" (func $peek))
 (component $rust)
 (instance $rust (instantiate $rust
  (with "run" (func $run)) (with "run-alt" (func $alt))
  (with "peek" (func $peek)) (with "gate" (func $gate))))
 (alias export $rust "exercise" (func $exercise))
 (export "exercise" (func $exercise))
 (export "source-view" (instance $suss))
 (export "consumer-view" (instance $rust)))
