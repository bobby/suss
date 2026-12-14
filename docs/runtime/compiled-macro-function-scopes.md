# Compiler function scope facts

This is partial issue #14 work toward genuine compiled macro `&env`. Source macros
receive rooted source graph records; the full portable schema remains incomplete.
The expansion host borrows actual
named function scopes, preserving declarations, source origins, phase namespace,
parent scopes and lexical/field shadows.

An explicit self name retains its real compiler local binding. A definition name
hint names the scope without adding a local or inventing a binding ID. Explicit
names override hints. Anonymous nested functions inherit the enclosing named
scope; sibling or subsequent forms do not inherit a completed function scope.
Name hints follow macro expansion, but are not propagated into arbitrary operands
or bodies. Parent records share immutable references without cycles.

Function ASTs now retain the genuine name scope before function analysis restores
its enclosing scope. Anonymous functions expose present `:name nil`, omit
`:local`, and declare `[:methods]` children. Named functions and definition hints
share one binding AST between `:name` and `:local`, with `[:local :methods]`
children. This record is also shared with the method-entry function scope.
An anonymous nested function retains its enclosing environment without acquiring
its parent's name AST.

The binding AST carries actual `:op :binding`, source `:form`/`:name`, `:local :fn`
and declaration environment. Its `:info` records `:fn-self-name`, namespace,
parent scopes and present nullable shadow. `:ret-tag` preserves raw non-nil name
metadata, including false; nil does not create this key. Definition hints keep
actual declarations and scopes without inventing lexical binding IDs.
