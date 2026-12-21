//! Boxed Suss scheduler functions linked by core_bindings at startup.
use super::{Binding, Environment, Global, Phase};

impl Environment {
    pub(super) fn bind_scheduler_adapters(&mut self) {
        let phase = Phase::Runtime;
        // Private callable adapters used by the bundled compiled async library.
        for (name, export) in [
            ("pending", "async-source-pending-function"),
            ("resolve!", "async-source-resolve!-function"),
            ("reject!", "async-source-reject!-function"),
            ("cancel!", "async-source-cancel!-function"),
            ("status", "async-source-status-function"),
            ("future?", "async-source-future?-function"),
            ("stream-kind", "async-source-stream-kind-function"),
            ("result", "async-source-result-function"),
            ("stream-pair", "async-source-stream-pair-function"),
            (
                "stream-pair-reader",
                "async-source-stream-pair-reader-function",
            ),
            (
                "stream-pair-writer",
                "async-source-stream-pair-writer-function",
            ),
            (
                "stream-read-limit",
                "async-source-stream-read-limit-function",
            ),
            (
                "stream-write-limit",
                "async-source-stream-write-limit-function",
            ),
            (
                "stream-begin-read",
                "async-source-stream-begin-read-function",
            ),
            (
                "stream-begin-write",
                "async-source-stream-begin-write-function",
            ),
            (
                "stream-operation-future",
                "async-source-stream-operation-future-function",
            ),
            (
                "stream-operation-retire",
                "async-source-stream-operation-retire-function",
            ),
            ("stream-chunk-new", "async-source-stream-chunk-new-function"),
            ("stream-chunk-set", "async-source-stream-chunk-set-function"),
            (
                "stream-chunk-count",
                "async-source-stream-chunk-count-function",
            ),
            ("stream-chunk-nth", "async-source-stream-chunk-nth-function"),
            ("stream-eof?", "async-source-stream-eof?-function"),
            ("stream-close!", "async-source-stream-close!-function"),
            ("stream-fail!", "async-source-stream-fail!-function"),
        ] {
            let global = Global {
                phase,
                namespace: "suss.internal.async".into(),
                name: name.into(),
            };
            self.bind(
                global.clone(),
                Binding::Core {
                    global,
                    export: Some(export),
                },
            );
        }
    }
}
