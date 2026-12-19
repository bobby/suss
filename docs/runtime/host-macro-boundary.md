# Native host/Macro boundary and Var publication

This contract specifies the core boundary used by native compiled sessions and
isolated source macros. Its implementation and execution gates are tracked in
[#519](https://github.com/bobby/suss/issues/519) and
[#520](https://github.com/bobby/suss/issues/520). It does not certify those gates.
Public language `eval` is a consumer tracked in #515/#516; numeric categories,
arithmetic and literal Object behavior remain #338/#339 and #518.

## Ownership decision and alternatives

Retain the accepted design's separate persistent Runtime and Macro Stores.
Each phase owns its runtime, cells, namespaces and scheduler. A live value keeps
its owning Store; crossing a boundary does not move the value into another heap.
A synchronous callback borrows the actual Wasmtime Caller context or selects a
uniquely suspended ancestor. The Rust type/lifetime boundary, rather than a copied
Session or pointer, limits that authority.

A single shared Store would reduce cross-heap forwarding but would require a new
phase-isolation, nested-execution and reset contract. That is not selected by this
extraction. Serializing all values loses live cells, captures and identity;
replaying source duplicates effects and cannot reconstruct arbitrary state.
Neither is a valid substitute for live references. See [compiler memory admission](compiler-memory.md) for process isolation,
allocation limits and the conditions under which a session can recover.

The cost of retaining separate Stores is an explicit, tested live-value boundary.
New value categories must declare their representation and lifetime here rather
than adding implicit name-based or UID-based authority.

## Entry, borrowing and retirement

1. An owned Session owns one Store. A borrowed SessionHost uses the current
   StoreContextMut and shared compiler metadata, never an owning Session reference.
2. A host lending its Store while another Store executes is registered only for
   that synchronous scope. Selecting it removes it from the registry until the
   callback returns; only its new Caller may lend it again. Any unselected ancestor
   remains available, including a non-immediate ancestor.
3. Registry and compiler locks protect short metadata operations. Drop them before
   instantiating Wasm, invoking a guest, or entering another service. A service
   lease is returned on success, language failure, interruption and unwind.
4. Native roots/capabilities are owner-qualified. Retirement/reset invalidates old
   authority before touching its GC roots. Root reachability does not authorize
   a retired owner, and matching names or numeric UIDs never revive it.
5. Do not replay source or initializer bodies to recover a session or service.

## Boundary values

| Representation | Values and obligations |
| --- | --- |
| Plain data | nil, booleans, scalar numeric ABI values and UTF-16 strings. Preserve category, floating bits and every UTF-16 unit. Charge traversal work. |
| Authenticated live capability | Functions, classes, Vars, Namespaces, Unbound objects and mutable state arrays. Retain the actual owner root and route supported operations there; destination proxies are not replacement cells. |
| Scoped immutable graph | Supported immutable metadata/collection graphs may contain live capabilities. Preserve repeated roots, metadata sharing and callbacks; releasing the bundle releases its temporary endpoints. |
| Rejection | Wrong owners/descriptors, forged tokens, retired owners and unsupported opaque values fail explicitly. Display/syntax readers do not acquire private native admission. |

Indices and UIDs narrow candidate searches only. Authenticate exact roots and
private capabilities after selecting candidates. Returning a live object to its
source must unwrap the original root. Strings are actual i16 arrays, not lossy
UTF-8 conversions. Numeric semantics themselves are defined by ADR-0003.

The evaluation capability returns a general value. Its compiler result type
cannot promise a number: an evaluated string, boolean or collection must retain
its actual category, including when unary arithmetic checks the returned value.

## Following a value between Stores

1. [Transfer](../../crates/suss-compile/src/portable/session/evaluation/native_values/transfer.rs)
   selects a scalar, materialized immutable graph or live source reference.
   Nested constants follow the same path.
2. [Identity](../../crates/suss-compile/src/portable/session/evaluation/native_values.rs)
   compares rooted references within a UID bucket. The export index holds weak
   references. A live endpoint owns the actual source root.
3. [Import](../../crates/suss-compile/src/portable/session/evaluation/native_values/capability.rs)
   checks retirement before accessing the source, reuses a scoped destination
   alias when possible and otherwise constructs a wrapper. Unwrapping a
   capability requires the host's actual endpoint.
4. [Invocation](../../crates/suss-compile/src/portable/session/evaluation/native_values/callback.rs)
   borrows the active owner or leases its service. The callback passes along
   cancellation and settles the nested fuel charge on return.
5. Dropping the outermost `ValuesScope` releases temporary import roots.
   Reachable destination wrappers keep their source endpoints alive. The
   [lifetime tests](../../crates/suss-compile/src/portable/session/evaluation/native_values/tests.rs)
   exercise aliasing, collisions, GC, forged capabilities and retired owners.

## Context, errors and resources

The executing owner supplies namespace state and cells. Borrowed execution uses
its real dynamic frames; foreign execution inherits only explicitly forwarded
context and restores it on exit. Pending language exceptions, cause/data objects
and cancellation categories must survive forwarding. Cleanup may restore finite
runtime frame/cell state; it cannot execute arbitrary source while bypassing
cancellation.

Each nested operation debits existing compilation, expansion, runtime and host
traversal scopes. A callback cannot refill its parent's remaining fuel. Host
loops must charge work and observe interruption. Private scalar transport may
avoid unnecessary guest classifiers, but never skip owner/capability checks on
live objects. The original pinned case200M/map300M guards remain unchanged.
Fuel and host process limits do not establish a complete memory admission policy.

Pure components receive no hidden compiler/namespace service. Calling an
uninstalled capability reports the explicit language error; producing a valid
component does not imply it has dynamic compilation authority.

## Var definition and effect transitions

A Var is one nominal object over the canonical phase/namespace/name binding cell.
The cell stores its physical root, flags and genuine Unbound root. A captured
function remains the old function after redefinition; dereferencing a retained
Var reads the current root or applicable dynamic binding. Canonical core aliases
share a cell, while unrelated phase namespaces do not share by spelling.

| Transition | Required observable state |
| --- | --- |
| Analyze a declaration | Intern the genuine Var where required. Analysis alone does not publish the proposed initializer value or execute an untaken/uncalled definition. |
| Initializer returns | Publish that returned root and evaluated declaration metadata on the existing Var at the definition's execution boundary. |
| Initializer throws | Retain the prior root and declaration metadata; preserve effects already executed by the initializer. |
| Metadata throws after initialization | Retain the new root and prior metadata. Metadata observes the new root; initializer effects precede metadata effects. |
| Ordinary root write/redefinition | Change the actual root; preserve identity. Ordinary binding clears macro status according to the language contract. |
| Dynamic binding/assignment | Change the selected dynamic frame, independently of the physical root. Restore the frame on exit, including supported interruption. |
| alter-var-root | Apply to the physical root and write only after successful return. Preserve macro status and already executed callback effects. |
| Stage source macro | Record compiler-owned declarations separately from executed language writes. Publish the actual isolated transformer after the source completion/link boundary. |
| Reject staged input | Undo only still-current compiler-owned staging writes. Preserve completed imports, identical user root writes and later metadata effects. |
| Language metadata write | Clear metadata staging ownership even when the same map object is written. Preserve the actual map identity. Root and metadata write ownership are independent. |
| Import/reload completes | Advance active declaration journals so rejecting later caller source cannot restore a superseded root. Retained Vars see replacement roots; retained old functions remain callable. |

A genuine Unbound object belongs to its Var, retains identity across GC and root
replacement/restoration, is callable with the language's unbound-function error,
and has no Fn marker. Namespace catalogs validate the registered Namespace and
return actual user/core/source-macro Vars. The documented symbol-valued ns-refers
platform contract remains separate. Validators, watches and STM are not implied.

Declaration metadata expressions execute exactly once in the live user/lexical
environment. Unbound metadata symbols are errors; fixture symbol data needs an
explicit binding or quote. Literal and quoted compiler data use original core
constructors even after user replacements. User calls inside metadata still see
live replacement bindings. Preserve raw declaration ASTs and primary projections;
correct fixture setup without changing expected observations.

The converted source declaration classifies only its final metadata publication
as a staging write. Normalization and user metadata expressions finish first;
their completed writes become the journal baseline before that publication.
Ordinary helper writes remain language writes, including during a later staged
declaration. Rollback consults both the actual metadata root and its independent
ownership marker; root equality alone cannot identify the last writer.

Declaration execution records actual staged metadata on both success and failure,
before propagating the execution result. Publication can precede a later fuel
trap. The reserved native journal reads also run with exhausted guest fuel and
execute no guest code; the original execution failure keeps its category.

A fresh converted macro declaration completes preparation before admitting its
canonical unbound Var for a missing metadata checkpoint. This occurs before
declaration execution: metadata can retain the Var in a completed effect even
when later source staging fails. Rejection restores initial metadata without
discarding the retained identity or that effect; a later successful link reuses
the Var and publishes normally. Invalid names/signatures must still fail before
admission, and existing root-write ownership ordering remains unchanged.

Compiler publication derives macro status from raw declaration metadata. A
statically absent literal `:macro` key yields false without per-definition core
lookup calls; dynamic keys and `:macro` values retain the original core lookup
path. All metadata expressions and normalization still execute normally.

Normalization and publication reuse one canonical Var object loaded after
interning. Its getter still observes live root writes; this avoids a repeated
hidden-cell lookup while preserving actual identity across helper execution.

The proven macro flag is an immediate operand of the private publication primitive;
the runtime storage ABI is unchanged. Ordinary, non-resumable eval emission drops
only an unread publication return after executing the write. References in all
instruction operands, captures and terminators retain their result locals;
resumable frame layouts are unchanged.

The native storage hook accepts only the original Var descriptor and the actual
Var rooted in the compiler's registered hidden cell, with its actual logical
binding cell. Symbol text selects candidates; exact rooted references authenticate
them. A lookalike class or Var-class clone carrying the same getter cannot change
the canonical Var's journal. A Var may hold another Var's genuine Unbound root;
that mutable root's back-reference cannot authenticate canonical Var identity.
The hook performs the physical metadata write and ownership update
together after fallible work, using the actual Caller. Pure components retain
their ordinary storage path without installing a host callback. This does not
expand source access to built-in internals or add a public reset-meta! API.

## Implementation and executing controls

| Responsibility | Entry points and controls |
| --- | --- |
| Actual Store authority | portable_session/store_access.rs, reentry.rs; borrowed_session_reuses_data_and_invocation_without_refilling_or_retiring_owner |
| Suspended ancestor selection | portable_session/suspended.rs; suspended_ancestors_reenter_three_actual_stores_and_charge_guest_work_once; suspended_selection_retires_on_panic_and_preserves_roots_and_reset_identity |
| Shared compiler publication | compiler_state.rs, installation.rs; portable/resolve/publication.rs and native_effects.rs |
| Live capabilities and scoped graphs | evaluation/native_values.rs and its submodules; native_transport_uid_collisions_preserve_distinct_functions_and_repeated_aliases; native_function_capability_rejects_a_retired_source_before_touching_its_gc_root |
| Nested cancellation | suspended_parent_interrupt_stops_a_foreign_guest_and_retires_both_budgets; suspended_parent_interrupt_is_also_observed_by_foreign_host_work |
| Genuine Vars/metadata/source catalogs | portable/hir/vars.rs; CLI native_host_boundary target; runtime_evaluation capability target |
| Metadata write ownership and identity | staged_source_metadata_ownership_preserves_identical_and_superseded_user_writes; metadata_normalization_and_language_writes_preserve_the_primary_map_identity; native_metadata_hook_changes_only_the_actual_canonical_var |
| Fresh escaped Var rejection | review_regression_fresh_staged_var_metadata_restores_escaped_identity; later successful publication reuses the retained Var |
| Compiler-owned data under replacement | native_host_boundary metadata controls; portable_aot_options::option_schema_survives_core_function_and_constructor_redefinition |
| Original transport budgets | clojure_test_suite pinned_case_body_matches_all_primary_assertions and pinned_map_declaration_executes_without_transport_loss |

The extraction retains original primary source and expected observations. Existing
public-eval-dependent controls remain on #516, with exact test-body conservation
recorded separately. They do not count as independent foundation validation.
Historical receipts on #516 are historical; run this source's focused checks,
bootstrap and exact two-thread workspace baseline before claiming completion.
Independent review/fixes and final-head CI gate promotion.

Three unit controls also execute directly through the internal evaluate-form
capability, with a `_without_public_eval_binding` suffix. Their original public
wrapper variants and seven frontend consumer tests remain unchanged on #516.
Both variants retain the same effect, owner, budget and recovery assertions; the
core versions exercise the installed host capability without a public eval Var.

Var/Symbol integration controls also have direct-capability counterparts. They
execute every original row, including all40 identifier cases in both phases,
with unchanged expectations. Only the public eval call head routes directly to
the installed core capability; raw primary fixtures stay unchanged. The two
original wrapper controls remain on #516 alongside their original source.

## Independent core acceptance coverage

Selected source programs route direct compilation calls through the installed
capability; the raw primary fixtures, counts, expected observations and original
public-wrapper controls are retained. These tests do not install a public eval
binding. The `_through_core_capability` and `_core_authority_gate` counterparts
cover the following contracts independently of that consumer.

| Contract | Controls |
| --- | --- |
| Actual functions, Vars, Namespaces and immutable sharing | Isolated source value twenty-case corpus, nested immutable aliases, nested function metadata and retained metadata identity |
| Real source state and recovery | Typed callback cancellation, lazy realization/cache, genuine Unbound values and alter-var-root failure effects |
| Definition/publication transitions | Analysis interning, generated declaration metadata, staged redefinition, completed imports superseding rejection, identical root writes and later metadata effects |
| Import and reload | Actual source macro roots/namespaces, old retained functions, once-loading, completed prefixes and reload recovery |
| Authority and phase isolation | Source named core cannot acquire native flag authority; compiler helpers retain their original roots; source declarations retain the isolated Store; module context changes without changing namespace roots |
| Context, fuel and errors | Source fuel/cancellation after native entry, separate source/runtime allowances and exact exception data/causes/plain/nil messages |

Native library controls additionally cover collisions, forged descriptors/tokens,
wrong owners, source retirement, temporary root lifetimes, non-immediate ancestor
reentry, panic cleanup and cumulative context costs. The raw suite comparison
retains all unrelated failures and guest judgments. Public eval's own arity,
argument behavior and complete eval body remain on #516.
