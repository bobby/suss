# Actual complete b2 source CI (failed)

Run46387346542 at b2b562c732f22f54acbda3b8962a18ecd32546f4 executes
all407unique integration targets from the locked metadata plans. Actual results:
2590passed,1failed,14existing ignores,0filtered. The complete11test mixed-resource
target passes. Foundation/static/bootstrap succeeds, as do seven partitions;
partition5 and the final gate fail because the obsolete type-only-resource
negative reaches the throwing user Macro in the complete mixed-import target
(13passed,1failed). This is NOT a passing complete workspace baseline.

All ten actual job logs, actual checkout/evidence-only tree delta, metadata-plan/
actual-harness coverage and source/job/log hashes are retained. Individual
artifact bytes are not captured by these CI logs; local executing feature
artifacts retain their own separate source/input/prefix qualifications.

The sole failing test is corrected separately with a supported type-only-resource
Macro witness and a genuine unsupported async borrow negative. That focused
command's result does not change this CI failure into success; a new exact-head
complete CI run is still required before promotion.
