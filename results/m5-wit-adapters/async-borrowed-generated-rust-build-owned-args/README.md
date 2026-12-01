# Generated Rust async borrowed-method fixtures: locked build

The corrected locked build and both standard componentizations pass in 1.109
seconds, with 4,974 unchanged inputs and HEAD. The earlier consumer compile
failure is preserved separately. Exact attempted source matches the frozen input
receipt. Both actual core modules and validated components are retained with
independent sizes/hashes in build-manifest.json; the output bytes are then copied
into the test fixture. This command executes no component runtime or Source AOT
case. Runtime composition and default stress require separate commands.
