# Declaration tags in compiled source environments

Source macros inspecting analyzed variable references and invocations previously
received declaration hints instead of the actual pinned analyzer's completed
record policy. False scalar hints suppressed computed tags, dynamic functions
acquired a scalar `any` tag, and present nil function tags disappeared. Invokes
also inferred from provisional function bodies and missed raw return metadata.

Compiler source facts now separate raw tag presence from inferred type values.
Completed scalar records use a truthy hint, dynamic fallback or actual initializer
inference before retaining otherwise unmodified raw metadata. Function references
retain their raw/top-fn-overlaid tag, including present false and nil, independently
of return inference. Provisional records expose raw metadata. Invocation inference
requires the published fn-var policy and uses completed return information or raw
return metadata. Local and parameter false hints stay intact. A nil AST tag remains
present without becoming a non-nil inferred type. Execution and storage are unchanged.

Policy follows pinned ClojureScript
`c4295f303100bbf5afac449242d30bca1126f1a1`, analyzer.cljc1529–1658,
2092–2175 and2484–2529, SHA-256 `297802c627474434f1ef868e31f5f9913c290a4e80c509a40c704dced95bbf47`.
This is original Rust analysis code. The development source retains upstream EPL-1.0
license/notices in the pinned submodule; no Java dependency is added to shipped code.
