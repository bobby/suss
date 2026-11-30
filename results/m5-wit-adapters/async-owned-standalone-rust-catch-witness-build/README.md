# Build the observable source-catch fixture

The actual locked rebuild and two validated componentizations pass in0.675s,
all4,380 inputs/HEAD/prerequisites unchanged at base0565bafe. The added source
catch counter is exposed by the API and checked independently by the Rust caller
before/after nested calls. Provider bytes remain identical because its selected
storage/statistics world is unchanged; caller core264,024B/component266,604B.
All nine current source/workflow snapshots, both actual cores/components and
manifest hashes are retained. Runtime catch-side-effect and ownership checks
are a separate execution gate, not established by componentization alone.
