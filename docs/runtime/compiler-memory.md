# Native compiler and session memory

Compiler admission, guest heap growth and execution fuel protect different
resources. A successful check establishes that the **tracked** work fits
the selected byte allowances. It cannot predict peak process RSS.

| Setting | Default | What it governs |
| --- | ---: | --- |
| `SUSS_COMPILER_MIB` | 512 | Cumulative logical bytes in a preparation scope, including charged nested work |
| `SUSS_RESIDENT_MIB` | 512 | Input Wasm bytes of modules resident in each compiler or Runtime session, including its core |
| `SUSS_GC_INITIAL_MIB` | 64 | Initial guest heap capacity per Store |
| `SUSS_GC_MAX_MIB` | 1024 | Reservation for the guest heap with a fixed base address, per Store |

Set these process settings before creating a session or engine. Use positive
whole MiB for limits. The initial heap must fit the maximum. The copying
collector is the default. The null collector has no reclamation and is useful
only for short-lived experiments. A reservation is a virtual address range.
It does not allocate the entire range as resident pages up front.

On a 64-bit host each Store also reserves 4 GiB of inaccessible address space
on each side of its guest heap. An out-of-range heap reference then faults
instead of needing a compiled bounds check before every object access. This
guard is never resident and does not raise `SUSS_GC_MAX_MIB`.

A Linux process with a limit on its address space (`ulimit -v`) reserves only
Wasmtime's default guard and keeps the bounds checks, so it starts within the
same limit as before and runs heap-heavy code more slowly.

```sh
SUSS_COMPILER_MIB=128 suss check --config deps.sus
SUSS_COMPILER_MIB=64 SUSS_GC_MAX_MIB=256 suss repl
```

## What the compiler counts

- Reading an input file checks each chunk before growing its byte buffer.
  The reader charges a UTF-8 snapshot and up to two bytes per source byte
  for UTF-16 payloads. Each physical form, including metadata, is charged
  at the target's Rust `size_of::<Form>()` before parsing its contents.
- Macro analysis charges recipe slots and pending work records. Transport
  charges form storage at collection and value decoding steps and checks
  the byte length of UTF-16 buffers before reserving them. These are
  logical charges. They do not measure map node overhead, capacity slack,
  all temporary copies, string interning or every Rust allocation.
- Fragment emission charges artifact length, including on byte-cache reuse.
  Installation separately checks the sum of resident bytes and the entire
  proposed batch before compiling or publishing it. A session retains code
  for old functions and closures. Collection does not unload that code.
  `:reset` starts a fresh session and discards its previous values.
- The guest collector owns values and cycles in each Store. Session statistics
  expose heap capacity, handle counts, resident code and numeric scratch
  capacity separately. Post-collection live bytes are available to the
  [test probe](../../crates/suss-compile/tests/session_live_heap.rs). A handle
  count or the size of a reservation cannot measure object liveness.
  [Canonical WIT transfers](wit-resources.md) use separate linear memory.

A read, preparation request and AOT batch can have separate scopes. An
outer `suss_compile::portable::memory::Policy::measure` groups nested calls on
the same thread and returns the result and byte counters, including when
the operation returns an error. Every nested policy must fit all enclosing
policies. Component execution, native stack, JIT code, process caches and
host libraries are outside this accounting. Explicit memory policies bypass
whole-build reuse so that admission still runs.

## Choosing a limit

Use `Policy::measure` with representative inputs. Leave room for variation
in dependency graphs and for larger expansions. For scale, on x86-64 the
[lexical macro case](../../crates/suss-cli/tests/compiled_macro_cumulative_fuel.rs)
uses about 21 KiB of tracked work. Its session retains about 3.2 MB of
module inputs plus the base runtime. In the live-heap fixture the copying
collector reports about 0.8–0.9 MB live in each warmed Store. Keeping a
graph of 300 vectors and atoms adds about 70 KB. The 64 MiB initial heap
allows temporary allocation between collections. The higher default limits
leave room for larger files, macro-generated code and interactive use.

The [full compiler catalog case](../../crates/suss-cli/tests/compiled_record_protocol_projection.rs)
is much larger. Calling a script-defined macro that requests the complete
catalog uses about 401 MiB of cumulative tracked work on x86-64, including
346 MiB for transport and 56 MiB for the analysis graph. The 512 MiB
default leaves room for that expansion. Macros needing only the record
binding index can request `:suss/compiler-catalog :record-bindings`.
A cumulative charge includes temporary work even after its storage is
released. Measure a representative expansion before lowering the limit.

## Recovery and isolation

A denied preparation returns a diagnostic. Staged declarations are discarded,
the previous output remains available and the next operation starts a new
allowance. Already executed effects persist. A rejected installation leaves
the existing instances and cells in place. After reaching the resident limit,
an operation that needs more code requires more headroom or a reset.

Use in-process compilation for trusted local work and persistent sessions.
Keep untrusted compiler jobs in separate OS processes with independent
memory and time limits. The native CLI can be that worker for an AOT job.
There is no automatic worker restart or recovery of a lost Store. An
allocator abort, stack overflow, fatal engine error or OS kill can terminate
the process. Panic handling cannot recover that state. Replaying source
would repeat effects and would lose live values.
