# Control source AST evidence

## Source facts

| Operation | Declared children | Retained analysis |
| --- | --- | --- |
| `:do` | `[:statements :ret]` | Ordered expressions, including an analyzed implicit nil result |
| `:if` | `[:test :then :else]` | Original condition and both alternatives, including implicit nil |
| `:let`, `:loop` | `[:bindings :body]` | Real declarations and once-analyzed initializers; synthetic analyzed `do` body |
| `:recur` | `[:exprs]` | Original replacement operands before edge assignment |
| `:fn` | `[:methods]` | Original methods before physical duplicate-arity elimination |
| `:fn-method` | `[:params :body]` | Real parameter records and analyzed synthetic `do` body |
| `:throw` | `[:exception]` | Original exception operand |
| `:try` | `[:body :catch]`, with optional `:finally` | Analyzed body, generated handler syntax and optional cleanup |

The bounded bootstrap actually expands simple `let`/`loop` forms into
`let*`/`loop*` before source facts are captured. Bare `let*` is a primitive special
form; a same-named lexical value does not replace it. Initializers run once in
textual order. Unsupported destructuring remains a located error.

Function method records retain exact explicit method forms, reader metadata,
parameter declaration identities and variadic syntax before runtime normalization.
The actual source body is captured before its compiler-owned recurrence wrapper;
it is not recovered from that wrapper. Source methods include duplicate arities
before runtime elimination. Metadata keeps separate wrapper and inner function
edges. The follow-up evidence below covers selected method entry-environment fields,
body markers and accepted recurrence facts. Method type annotations, complete
environment schemas and broader inference policy remain open.

`loop`/`recur` execution continues to use IR jumps and Wasm branches, without
recursive stack growth. Tail position and arity are checked; all replacements
are evaluated before assignment. These new records expose that source analysis
without changing it into general automatic tail-call optimization.

Try analysis visits finally, catches, then body, matching pinned analysis-time
macro visitation. Runtime still executes body, selected handler, then cleanup.
Generated handler syntax is analyzed before closure packaging. A typed catch
uses canonical `cljs.core/instance?`, independently of a lexical same-named value.
The catch alias retains its actual private-local initializer and distinct source
declaration identity while sharing the physical payload ID. Ordinary nested
bindings retain separate IDs. A bare try retains the analyzed synthetic
`(throw nil)` source fallback; an absent runtime handler remains absent.
Initialized binding records retain present nullable tags; unknown use-site local
tags remain absent.

Compiler-generated body/primitive rewrite frames use the existing native stack
growth guard. They do not charge an extra source nesting level. Source and
arbitrary macro expansion retain their unchanged 64-frame bounds.

## Provenance

The original implementation is informed by pinned `cljs/analyzer.cljc`:
`parse-try`/`parse-throw` at 1890–1984, function methods at 2208–2352, and binding
analysis at 2483–2594; primitive binding expansion follows `cljs/core.cljc`
772–813. No upstream forms are newly copied. Existing adapted parameter policy
keeps its EPL notice and pinned provenance.

## Method entry environment and recurrence facts

Method records now capture their actual entry environment before allocating
parameters: enclosing locals, fields, namespace/catalog, function scopes and
analysis context. The body retains its own return context and parameter identities.
A shadowing parameter does not replace the enclosing local in the method entry
snapshot. Multiple methods retain expression context even when the enclosing
function is analyzed as a statement. These are captured facts, not environments
reconstructed from body locals.

The actual analyzed synthetic body is marked with present true `:body?`;
ordinary operands and generated handler roots keep that field absent. The existing
body-analysis helper marks function, binding, try and finally regions before
physical closure/control lowering. Compiler regressions distinguish these roles.

A method's present nullable `:recurs` records accepted recurrence to its own
analysis target. An inner loop or inner function does not mark the enclosing
method. Unselected branches still contribute analysis facts. Arity and tail
position errors remain errors; this record changes no runtime control flow.
