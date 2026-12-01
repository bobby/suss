# Independent zero-import Rust fixture build only

The actual locked SDK build and standard componentization pass in 0.557
seconds with 8,704 unchanged inputs at HEAD 6cb4a186. Both actual
packages compile. Provider and consumer components validate at
268,947 and 319,857 bytes.
Nine exact SDK source hashes, lock/licenses, both built core/component pairs and
raw command/log/receipt are retained. Components/manifests are copied into the
fixture only after the command finishes and archives. They are generated outputs,
not initial inputs or runtime acceptance. A separate public file-AOT/composition
command must actually execute this profile.
