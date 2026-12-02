# First local async adapter: sixteen validated public-AOT artifacts

Actual PASS in 151.261 seconds with 4,672 unchanged inputs/HEAD ee6f4570,
compiler a46ca886. All sixteen public file-AOT profiles now produce validated
components: implicit borrowed async methods, explicit borrowed async statics,
freestanding borrowed/owning calls × named/canonical defining interfaces × with/
without selected pending imports. The one regression passes, with zero other
cases ignored or filtered. Exact Source/WIT inputs match the earlier failing
baseline and are reconstructed independently against printed hashes/mappings.

All sixteen actual components and frozen relevant sources are retained. These
are validation-only artifacts: no program runtime executes in this command.
The prepared runtime helper is unregistered and merely an initial source input
here. The prior 133.744-second command remains an actual sixteen-call refusal
before production changes. Run python3 verify-aot.py. Local lifetime/identity/
cleanup/cancellation/interop/default/full-workspace claims require their own
executing evidence; encoding/validation alone establishes none of them.
