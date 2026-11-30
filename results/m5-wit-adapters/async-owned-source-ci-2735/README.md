# Failed complete owned-transport CI at 2735

Run `46412105744` executes all **408 unique integration targets**, matching the
locked complete, disjoint metadata plans. Actual results: **2,597 passed, one
failed, fourteen existing ignores, zero filtered**. Seven integration partitions
and foundation succeed; partition one and the final gate fail. This is not
passing complete workspace verification.

The sole failure is the old expected diagnostic in
`unsupported_resource_export_domains_reject_before_source_macros`: the compiler
reports the qualified standalone-owned-adapter rejection before the effectful
Macro, while the test expects the older broad resource-export message. The
positive companion executes successfully. The assertion is corrected separately
and the whole two-test target rerun. That does not change this recorded failure.

All five old owned tests pass. Their successful stdout is captured, so these
CI logs do not independently record exact iteration counts. This source does
not include the later canonical event6 fixes or sixth test. All ten raw job logs,
complete source-tree identity, actual metadata/harness coverage and log hashes
are retained. Actual checkout `c284adc27cd05d53079c81e6d828d223f8063e7d` has the
exact complete published head tree `14df7f6cafdad04c1901d3e2b102e0929cc121a7`.
Individual executing artifact bytes are not captured by these CI logs; local
artifact records retain separate source qualifications.
