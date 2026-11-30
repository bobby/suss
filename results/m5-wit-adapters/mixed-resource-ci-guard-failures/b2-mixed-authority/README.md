# Actual b2 source CI mixed-authority failure

CI46387346542 at b2b562c732f22f54acbda3b8962a18ecd32546f4,
integration partition5, genuinely fails its complete mixed-import target:
13tests pass and1fails. The old negative treats an unused type-only resource
as unsupported; the supported declaration correctly reaches the throwing Macro.
The full actual raw job log and exact job/head/log hash receipt are retained.
No success or complete-workspace baseline is inferred from this failed run.

The test is corrected separately with a positive Macro witness for the valid
type-only declaration and a real unsupported async borrow parameter negative.
That focused correction must execute before a later CI command can certify it.
