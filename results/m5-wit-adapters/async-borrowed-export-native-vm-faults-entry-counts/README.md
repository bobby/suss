# Incoming borrowed scopes: native and real VM failures

The actual test passes in 214.808 seconds with 7,748 unchanged inputs/HEAD019ecc51
at compiler 379cf2c: one pass, 57 other tests filtered. Four healthy controls and
ten fatal cases execute in original/observed variants. Both selected async exports
have actual incoming borrowed first parameters; complete selected mappings and
upstream kinds verify before public file AOT. Production source is unchanged.

A real native caller owns two Counter boxes. Suss receives borrowed views and
forwards each into a genuinely Pending mixed-own/borrow import with a separate
Source-owned donor. The provider independently checks physical type/id/address,
wide values and Unicode/NUL labels. Both calls are Pending and survive checked
GC before the target is released; the unrelated sibling is NEVER released.

Healthy normal and catchable Source-error controls pass. Source catch is observable
through a separate native constructor marker; the caller's physical resource stays
usable and only the caller explicitly disposes it. Healthy driver/canonical/
journal/result observations return to asserted bounds.

The fatal matrix covers native operation failure, native destructor failure of a
SEPARATE Source-owned cleanup fixture, and real VM traps after result WRITE,
import-result READ and returned recursive FREE. Every failed command path consumes
the ENTIRE Store before any native-only error formatting or trace inspection.
There is no guest diagnostic, recovery, GC or replay after failure. Native entry
counters require exactly one entry for each target/sibling and no recovery marker.

Across ten failed Stores, 42 physical backings and 20 I/O futures dispose. All 20
caller backings dispose through Store teardown, with no callee canonical owner
destructor for either caller. The only recorded canonical destructor attempts are
cleanup resource5 in the two native-cleanup cases; that resource is not a caller
backing and its failing destructor does not remove its native table entry. A
successful target native operation can dispose its moved donor before the later
VM failure; the raw order distinguishes that from Store teardown. Four healthy
controls separately dispose ten backings/two I/O futures. Failed Stores do not
provide healthy counter or canonical-disposal acceptance.

Thirteen actual artifacts, six exact observer prefixes and three independent
one-byte VM patch proofs verify. Each VM variant changes one core code body by
one inserted unreachable, retaining every original instruction and all other
functions/modules/sections. Native failure selectors use the unchanged production
component. Raw complete commands/logs, frozen executing Source/native/helper inputs,
exact artifact bytes and standalone verifiers are retained. The earlier 217.774-
second passing command lacks the explicit native-entry snapshot/guard; it remains
separate. The offline verifier's initial manifest-name shadowing was corrected;
no runtime command/input/result was altered by that verifier correction.

This is a fixed native incoming-scope fault matrix, not default stress, independent
Rust failure coverage, broader typed endpoints or complete workspace/issue/review
acceptance. Run python3 verify-faults.py for actual outcomes, entries/disposals,
source/artifact hashes, exact prefixes and independent VM delta reconstruction.
