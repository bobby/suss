# Extra-export diagnostic CI regression

Actual child #578 CI run 46563515646, job 142356685849, fails one of 16 complete export-group tests: the extra unknown export path correctly rejects before Macro expansion with the specific path diagnostic, while its inherited assertion expects the aggregate count diagnostic. The validator and test are inherited from #576. Raw failed CI log and exact parent source snapshots are retained; this is not a local before-fix execution.

The test now expects the specific path diagnostic for the unknown extra path and separately adds an excess duplicate selected-path case that must still reach the aggregate count guard. Both invalid cases retain the mandatory pre-Macro rejection check and valid selections retain two effectful Macro witnesses. Production behavior is unchanged. Focused passing evidence and complete CI remain separate captures.
