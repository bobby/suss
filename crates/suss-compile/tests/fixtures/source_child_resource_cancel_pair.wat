;; Development-only composition. The exact generated Rust provider and Suss
;; replace the two empty component sections before validation and execution.
(component
 (import "work" (func $work async (param "ticket" u32) (param "mode" u32) (param "label" string) (result string)))
 (import "cleanup" (func $cleanup async (param "ticket" u32) (param "mode" u32) (param "label" string) (result string)))
 (import "control" (func $control async (param "ticket" u32) (param "mode" u32) (param "label" string) (result string)))
 (import "done" (func $done (param "ticket" u32)))
 (import "latch" (func $latch))
 (component $rust)
 (instance $rust (instantiate $rust))
 (alias export $rust "fixture:rust-resources/provider@0.1.0" (instance $provider))
 (component $source)
 (instance $source (instantiate $source
  (with "fixture:rust-resources/provider@0.1.0" (instance $provider))
  (with "work" (func $work)) (with "cleanup" (func $cleanup))
  (with "control" (func $control)) (with "done" (func $done)) (with "latch" (func $latch))))
 (export "rust-view" (instance $rust))
 (export "source-view" (instance $source)))
