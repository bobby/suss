# Portable ExceptionInfo

[Compiled core source](../../crates/suss-compile/src/portable/stdlib/exceptions.sus)
defines the original Suss implementation of the exception API. Each compiler
phase instantiates its own core module against the shared ABI. Its start function
initializes the primitive bindings before evaluating the source. Native sessions
and standalone fragments use the same initializer.

`ex-info` accepts a string or nil message, a map or nil data, and an
optional cause. The cause must be nil, an ExceptionInfo or a runtime error.
Nil data becomes an empty map in shipped core. The minimal bootstrap without
collections retains nil until a map class exists. All arguments evaluate in
source order before validation. Invalid inputs raise a catchable language error.

The exception retains its data and cause across throws, garbage collection
and later fragments. The getters use nominal identity.
For runtime errors, `ex-message` reads the message and `ex-cause` returns
the wrapped exception or nil. Unrelated values return nil. Core links its own class and the three-argument implementation
directly. Replacing the public Var changes user references while existing core
functions still recognize the original class.

Use `(ExceptionInfo. message data cause)` for direct construction. Calling the
type as an ordinary function has the same falsey result as other source types.
An instance
prints as [`#error`](printing.md) and its [type name](type-names.md) is
`suss.core.ExceptionInfo`.

## Host calls

A private core function annotated with `:wasm-export` supplies a string export
name and a single fixed parameter vector. The compiler emits one nullable
Wasm eqref per argument and one eqref result. The host can retrieve the class
with `core-exception-info-class` or invoke `core-exception-info` with a message
and data. The latter constructs native async failures using the same source
type as ordinary core code. Runtime instantiation requires no core imports.

The pinned ClojureScript source hashes and license references remain in
[the compatibility inventory](../compatibility/reviews.edn).
