# Resource-export guard expectation in final-head CI

Actual failed CI run46702461570, integration3 at head a315cfe1/compiler379cf2c.
The complete resource-export target reports one pass/one failure, zero ignored
or filtered. The native synchronous imported-resource implementation passes;
the phase guard fails its first old diagnostic expectation. A local async
member, with no selected async import, reaches the unsupported ordinary resource
function adapter instead of the earlier call-scope gate. Its following incoming
async borrowed root is now supported; it must be preserved as a deliberate
positive Macro witness, rather than treated as an unsupported resource shape.
That second row is unreached here. The future corrected command is separate.

Raw failed job log, run/job state, exact actual checkout/full-head tree and
relevant frozen sources are retained before repair. Other jobs can still run;
this is not successful workspace evidence. No production/runtime failure or
new unsupported local-resource behavior is inferred from the assertion mismatch.
