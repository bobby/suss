# String conversion and printing

`str` converts its arguments in source order and joins their UTF-16 strings.
The printer uses `StringBufferWriter` with `BootstrapPrinterStringBuffer`,
which collects chunks and joins them in order on `toString`. Both paths
use GC-owned storage.

The Closure source, adapter, Apache license and witnesses in this directory
document the earlier implementation. The core import recipe does not load
that adapter. See `tests/oracle/string-field-cases.json` for the JVM string
and field cases and `compiled_printing.rs` for the writer tests.
