# Interrupted duplicate of an already passing NUL control

A redundant run was started after an incorrect relative-path preparation command failed. Cargo was deliberately interrupted with SIGINT after17.451seconds; actual exit-2, no passing test result claimed. All11,213 inputs and HEAD remained unchanged; five actual artifacts and the partial raw log are retained.

The initial premise for a new label edit was mistaken: independent inspection of frozen Rust source code points (one backslash then zero) and the Native debug result establishes that the successful driver-yield capture ALREADY contained an actual NUL. A subsequent attempted edit correctly found no double-backslash literal and asserted without changing file bytes. No production or test repair was needed. The successful driver-yield run certifies shared Ready/multi-await with Unicode/NUL; this interrupted duplicate adds no acceptance evidence.
