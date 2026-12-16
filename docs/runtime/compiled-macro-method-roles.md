# Compiler method binding roles

This is partial issue #14 preparation for rich compiled macro `&env`. The native
expansion host still inspects compiler facts; source macros do not yet receive the
rich environment. Physical argument slots and lowered binding IDs are retained.
A separate `SourceRole` records method adaptations without replacing those IDs.

Pinned Object methods exclude their implicit receiver when numbering user
arguments. Protocol methods include their explicit receiver at argument zero.
Both adapters expose the receiver through `this-as`, a source local binding.
Protocol receiver bindings shadow their visible original argument. Object receivers
have no implicit source argument, but can shadow an actual same-named user argument.
Repeated formal names are legal in the pin; the final this-as receiver role must
remain a source local even when a user argument repeats its name. Nested parameters can shadow that receiver and method exit
restores the enclosing bindings. Parameter/field shadows retain actual field
metadata and access records.

The role record retains the original target type declaration and actual lowered
receiver access and the actual first source receiver declaration, independently
of the last repeated physical formal. Inspecting access does not read the receiver or fields. It does
not invent a separate lowered ID, evaluate an initializer or claim that a lowered
access expression is the pinned JavaScript initializer AST. Canonical rich
transport and remaining source AST/inference facts still need implementation.

The compiler and fixture additions are original. No upstream core source import,
license count or shipped Java/JavaScript dependency changes. The pinned adapters
in core.cljc1498–1521 and compiler binding shapes inform these facts; no source
algorithm is copied. Independent review, full baseline and exact-head CI remain
required.
