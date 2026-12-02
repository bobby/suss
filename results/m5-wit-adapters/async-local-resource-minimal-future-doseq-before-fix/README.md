# Actual minimal ordinary Source-future loop failure

Public file-AOT with ZERO resource declarations or handles, only a synchronous read-probe import, async run()->u32 and sync tick()->u32. Source run returns (future (doseq [value [11 22]] (host/read-probe value)) 7).

Actual command FAILS in23.421seconds/5,266unchangedinputs/HEAD9c2d0512 plus recorded new test inputs, compilera46. Both native iterations11and22 execute, but the result7 never returns within256driver turns. The whole Store is consumed before Native-only trace/error formatting. One validated/instantiated actual component is retained,0pass/1fail/3other tests filtered. No local-resource identity/lifetime inference follows from this ordinary regression. This is a real public-AOT runtime baseline before any production repair; scheduler/continuation root cause remains to be established.
