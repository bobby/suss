# Native rejection trace: unmatched observation overhead

The actual command exits 101 in 79.117 seconds with 8,133 unchanged initial inputs
and HEAD at `2d956c1b` plus captured test edits, compiler `a46ca886`. Both AOT roles
and an exact two-Source composition validate. Original row 0/control passes with
canonical delta 34 and two frames. Row0/invalid executes its actual rejection/order
witness and valid target call, but exact canonical allocation comparison fails:
only that path has the newly added Native observation call. Its two-target-frame
assertion still passes. Four artifacts are retained; no complete or observed
matrix success is inferred.

The entire failed Store is consumed before Native-only diagnostics. Actual Source
destructor callbacks remain distinct from physical Store teardown. A follow-up
adds the same scalar observation to the matching valid control, retaining exact
canonical delta equality and independently selected Native argument-order checks.
The preceding full unwitnessed matrix passes; no production repair is made.
