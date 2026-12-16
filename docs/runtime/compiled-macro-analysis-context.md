# Compiler context and field facts

This is partial issue #14 work toward rich compiled macro `&env`. Source macros
still do not receive that environment. Rust expansion-host fixtures inspect actual
compiler facts and execute resulting artifacts in both Runtime and Macro Stores.

`AnalysisContext` distinguishes statement, expression and return contexts. It is
independent of recur legality: a return context does not grant a tail position or
an enclosing loop target. Operands and initializers use expression context; body
forms follow the pinned analyzer's return/statement rules. A bare `try` preserves
its caller context; handlers or cleanup introduce return context where appropriate.

Pinned `try` analysis expands finally, catches and then the body. That ordering is
observable through compile-phase macro effects, so Suss now matches it. Generated
runtime regions remain body, handler and cleanup; runtime evaluation, exception
selection and cleanup order are unchanged. A before-fix executing regression shows
both the previous traversal order and the incorrect bare-try context.

Field records retain real declaration syntax/metadata, source origin, field index,
mutability and lowered access expression. Inspecting a record does not read the
field. Parameters retain the actual field they shadow; lexical lookup still prefers
the parameter. Method scope restoration keeps the original field declaration and
access. Focused field execution and existing nominal/exception/hash regressions
exercise these facts and their unchanged runtime behavior.
