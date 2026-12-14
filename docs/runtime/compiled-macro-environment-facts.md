# Compiler facts for compiled macro environments

This is partial progress toward issue #14 and design section 7. Compiled source
macros still do not receive rich `&env`; the Rust expansion-host regressions below
inspect actual compiler facts and execute their resulting artifacts in both Stores.
They do not establish source-level `&env` compatibility or bootstrap acceptance.

Lexical analysis retains declarations with spans and reader metadata, actual
analyzed initializers, binding roles and shared lexical shadow chains. Lowering
remaps parameter IDs without manufacturing new source declarations. Initializers
are never executed again to obtain environment facts.

Immutable source origins retain original UTF-8 text and canonical module paths.
Inline input has text but no invented filename; forms-only APIs have no origin.
Positions use one-based UTF-16 columns and recognize LF, CRLF and standalone CR.
Invalid offsets remain unknown. A symbol position excludes metadata prefixes only
after validating the actual source syntax and symbol spelling. Generated forms
without matching source syntax do not acquire fabricated declaration locations.

Namespace facts retain phase-specific aliases, refers, exclusions and declarations:
metadata, docstrings, `defonce` role and analyzed initializer. Compiler declarations
are distinct from initialized binding values. Failed compilation does not publish
partial declarations. A failed runtime initializer preserves the old live binding;
its new compiler declaration still describes the actual attempted initializer AST.
