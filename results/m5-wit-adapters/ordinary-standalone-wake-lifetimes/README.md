# Native lifetime fixture build failure

The actual command exits 101 after 128.100s with 4,300 unchanged inputs. The
compiler production library builds, but the native fixture omits Wasmtime's
AsContextMut trait import. No tests or components execute. No runtime success is
claimed. The complete executed source, helper, command and compiler error remain
retained. The next run corrects only that test import.
