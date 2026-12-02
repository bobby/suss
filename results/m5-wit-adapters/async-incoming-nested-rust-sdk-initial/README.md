# Independent recursive/member Rust fixture build only

Actual locked SDK build and standard componentization PASS in 1.677 seconds with
7,889 unchanged inputs/HEAD7863ffc1. Both new fixture packages actually compile;
the provider/consumer components validate at 268,947/313,197 bytes. Nine exact
SDK source hashes, lock/licenses, both built core/component pairs and raw command/
log/receipt are retained. Generated components/manifests are copied into the
fixture only AFTER the command finishes and archives. These attachments are
build results, not initial inputs or evidence of runtime behavior. The separate
public file-AOT/composition/runtime test must actually execute this profile.
