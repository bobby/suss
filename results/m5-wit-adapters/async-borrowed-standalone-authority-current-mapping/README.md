# Standalone authority matrix after imported borrowed-method support

The focused matrix passes in 143.373 seconds with 5,559 unchanged inputs and HEAD
b85066e0 at unchanged production compiler d3750145: one pass, ten filtered tests.
The complete matrix still verifies the supported positive Macro witness and every
strict schema/mapping/namespace/kind negative before user Macro effects. The case
that declares an imported async borrowed method deliberately retains zero async
mappings, so it now asserts the exact missing-async-mapping diagnostic. The
method kind itself became supported; its prior resource-feature expectation was
stale. No acceptance criterion, negative check, phase ordering or production code
is weakened or changed. The exact failed CI/source/tree remains a separate capture.

Relevant exact compiler/standalone-target/authority/WIT helper sources and raw
frozen command/log/input receipts are archived before edits. Zero components are
reported by this compile-phase matrix. This focused pass does not replace the
complete new-head workspace CI gate or certify the new incoming-borrow profile.
The separately completed native and generated Rust defaults retain their exact
production-source/artifact qualifications; they need no rerun for this unrelated
authority expectation repair.
