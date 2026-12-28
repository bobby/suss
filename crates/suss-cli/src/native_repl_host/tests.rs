use super::*;

fn host() -> NativeReplHost<Vec<u8>, Vec<u8>> {
    let input = File::open("/dev/null").unwrap();
    NativeReplHost::new(
        Session::new_repl().unwrap(),
        CompiledMacros::new().unwrap(),
        std::os::fd::AsFd::as_fd(&input),
        Vec::new(),
        Vec::new(),
    )
    .unwrap()
}

#[test]
fn failed_first_native_inspection_retains_the_entire_drained_batch_for_retry() {
    let mut host = host();
    drop(host.submit("(def first-read (suss.io/read-byte \"/dev/null\")) (def second-read (suss.io/read-byte \"/dev/null\"))").unwrap());
    assert_eq!(host.requests.pending(), 2);
    host.session.set_operation_fuel(1);
    let error = host.poll_completions().unwrap_err();
    assert!(
        !host.observation_interrupted(&error),
        "fuel failure is not a deferred signal"
    );
    assert_eq!(host.requests.pending(), 0);
    assert_eq!(
        host.endpoints.len(),
        2,
        "both producer requests remain owned"
    );
    assert_eq!(host.session.stats().pending_host_requests, 2);
    assert!(host
        .endpoints
        .iter()
        .all(|endpoint| endpoint.file.is_none()));
    host.session.set_operation_fuel(1_000_000);
    host.poll_completions().unwrap();
    assert!(host.endpoints.is_empty());
    assert_eq!(host.session.stats().pending_host_requests, 0);
    // /dev/null aliases this host's input. Both reads must receive genuine
    // language failures, not disappear or publish fabricated successful EOF.
    for source in ["first-read", "second-read"] {
        let future = host.session.eval(source).unwrap();
        assert!(matches!(
            host.session.future_state(&future).unwrap(),
            Some(FutureState::Failed(_))
        ));
    }
}

#[test]
fn invalid_callable_path_is_rejected_without_executing_source_effects() {
    let mut host = host();
    drop(host.submit("(def path-effects 0) (def invalid-read (suss.io/read-byte (fn [] (def path-effects (+ path-effects 1)) \"unused\")))").unwrap());
    host.poll_completions().unwrap();
    let effects = host.session.eval("path-effects").unwrap();
    assert_eq!(
        host.display.display(&mut host.session, &effects).unwrap(),
        "0"
    );
    let future = host.session.eval("invalid-read").unwrap();
    let Some(FutureState::Failed(payload)) = host.session.future_state(&future).unwrap() else {
        panic!("invalid source argument must reject its completion");
    };
    let ex_message = host.session.eval("suss.core/ex-message").unwrap();
    let message = host.session.invoke(&ex_message, &[&payload]).unwrap();
    assert_eq!(
        host.display.display(&mut host.session, &message).unwrap(),
        "\"suss.io/read-byte expects one string path\""
    );
}
#[test]
fn failed_task_report_is_queued_once_without_writing_over_input() {
    let mut host = host();
    drop(
        host.submit("(suss.async/future* (throw (ex-info \"background\" {})))")
            .unwrap(),
    );
    assert!(host.pump_one().unwrap());
    assert!(host.output.is_empty());
    assert!(host.errors.is_empty());
    let reports = host.take_async_reports();
    assert_eq!(reports.len(), 1);
    assert!(matches!(
        &reports[0],
        HostReport::Error(SessionError::Language(_))
    ));
    assert!(host.take_async_reports().is_empty());
    assert!(!host.pump_one().unwrap());
    assert!(host.take_async_reports().is_empty());
}
#[test]
fn recovered_fuel_trap_reports_original_once_and_keeps_source_prompt_usable() {
    let mut host = host();
    drop(host.submit("(def trap-effects 0) (def trap-gate (suss.internal.async/pending)) (suss.async/future* (def trap-effects (+ trap-effects 1)) (suss.async/await* trap-gate) ((fn [] (loop [] (recur)))))").unwrap());
    // Prove the source effect committed before the trapped turn. The gate
    // separates that proof from fuel consumed by activation/publication.
    host.session.set_operation_fuel(1_000_000);
    assert!(host.pump_one().unwrap());
    assert!(!host.pump_one().unwrap());
    let effect = host.session.eval("trap-effects").unwrap();
    assert_eq!(
        host.display.display(&mut host.session, &effect).unwrap(),
        "1",
        "effect must really commit before we induce the trap"
    );
    let gate = host.session.eval("trap-gate").unwrap();
    let nil = host.scalar(&Literal::Nil).unwrap();
    assert!(host.session.resolve_future(&gate, &nil).unwrap());
    // An invoked ordinary function does not acquire cooperative future-loop
    // yielding: this is an actual fuel trap after resuming the source task.
    host.session.set_operation_fuel(1_000_000);
    let error = host.pump_one().unwrap_err();
    assert!(matches!(&error, SessionError::Trap(error)
        if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)));
    assert_eq!(
        host.async_error_disposition(&error),
        AsyncErrorDisposition::Recovered
    );
    host.report(HostReport::Error(error));
    host.session.set_operation_fuel(1_000_000);
    assert!(!host.pump_one().unwrap());
    assert!(
        host.take_async_reports().is_empty(),
        "consumed marker cannot duplicate original trap"
    );
    assert!(host.reported_trap_owners.is_empty());
    let Submission::Value(value) = host.submit("trap-effects").unwrap() else {
        panic!("complete input");
    };
    let text = portable_repl::display_compiled_value(
        &mut host.session,
        &mut host.macros,
        &value,
        &mut host.display,
    )
    .unwrap();
    assert_eq!(text, "1", "failed source effect is never replayed");
    assert!(!host.errors.is_empty(), "original failure was reported");
    // An unrelated ordinary source failure remains visible after recovery.
    drop(
        host.submit("(suss.async/future* (throw (ex-info \"unrelated\" {})))")
            .unwrap(),
    );
    assert!(host.pump_one().unwrap());
    let reports = host.take_async_reports();
    assert_eq!(reports.len(), 1);
    assert!(matches!(
        &reports[0],
        HostReport::Error(SessionError::Language(_))
    ));
}
#[test]
fn interrupted_endpoint_getter_retains_entire_batch_before_cancellation() {
    let mut host = host();
    drop(host.submit("(def first-read (suss.io/read-byte \"/dev/null\")) (def second-read (suss.io/read-byte \"/dev/null\"))").unwrap());
    host.injected_observation_interrupt = Some(("endpoint-status", 0));
    let error = host.poll_completions().unwrap_err();
    assert!(error.is_interrupt());
    assert!(host.observation_interrupted(&error));
    assert_eq!(host.endpoints.len(), 2);
    assert_eq!(host.requests.pending(), 0);
    assert_eq!(host.session.stats().pending_host_requests, 2);
    assert!(host
        .endpoints
        .iter()
        .all(|endpoint| endpoint.file.is_none() && endpoint.payload.is_none()));
    for index in 0..host.endpoints.len() {
        assert_eq!(
            host.session
                .future_status(&host.endpoints[index].request.future)
                .unwrap(),
            Some(FutureStatus::Pending)
        );
    }
    host.report(HostReport::Interrupted);
    host.request_cancel_pending().unwrap();
    for _ in 0..64 {
        host.poll_completions().unwrap();
        host.pump_one().unwrap();
        if host.retired().unwrap() {
            break;
        }
    }
    assert!(host.retired().unwrap());
    assert!(host.endpoints.is_empty());
    assert_eq!(host.session.stats().pending_host_requests, 0);
    assert_eq!(
        String::from_utf8_lossy(&host.output).matches("^C").count(),
        1
    );
}

#[test]
fn partial_interrupted_tracking_preserves_existing_and_new_roots() {
    let mut host = host();
    drop(host.submit("(def retained (suss.async/future* (suss.async/await* (suss.internal.async/pending))))").unwrap());
    assert_eq!(host.tasks.len(), 1);
    let retained = host.session.eval("retained").unwrap();
    drop(host.session.eval("(def added (suss.async/future* (suss.async/await* (suss.internal.async/pending)))) (def later (suss.async/future* (suss.async/await* (suss.internal.async/pending))))").unwrap());
    // The first new owner is appended before the next comparison fails.
    host.injected_observation_interrupt = Some(("identity", 2));
    let error = host.pump_one().unwrap_err();
    assert!(host.observation_interrupted(&error));
    assert_eq!(host.tasks.len(), 2);
    assert!(host
        .session
        .values_identical(&host.tasks[0], &retained)
        .unwrap());
    assert_eq!(host.session.async_task_counts().unwrap(), (3, 3, 0));
    host.track_tasks().unwrap();
    assert_eq!(host.tasks.len(), 3);
    host.session.collect().unwrap();
    assert_eq!(
        host.session.future_status(&retained).unwrap(),
        Some(FutureStatus::Pending)
    );
}

struct InterruptInput {
    events: std::collections::VecDeque<super::super::terminal_input::InputEvent>,
}
impl super::super::session_event_loop::FrontendInput for InterruptInput {
    fn poll(
        &mut self,
        _: std::time::Duration,
    ) -> io::Result<Option<super::super::terminal_input::InputEvent>> {
        Ok(self.events.pop_front())
    }
    fn prompt(&mut self, _: &str) -> io::Result<()> {
        Ok(())
    }
    fn redraw(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn interrupted_zero_counts_keep_real_nil_root_and_report_input_once() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    let nil = host.session.eval("nil").unwrap();
    assert_eq!(host.session.async_task_counts().unwrap(), (0, 0, 0));
    host.injected_observation_interrupt = Some(("counts", 0));
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([InputEvent::Interrupt, InputEvent::Eof]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    assert!(host.injected_observation_interrupt.is_none());
    assert_eq!(
        host.display.display(&mut host.session, &nil).unwrap(),
        "nil"
    );
    assert_eq!(
        String::from_utf8_lossy(&host.output).matches("^C").count(),
        1
    );
    assert!(host.errors.is_empty());
}

#[test]
fn interrupted_retirement_getter_holds_cleanup_until_real_input() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    drop(host.submit("(def cleanup-effects 0) (suss.async/future* (try (suss.async/await* (suss.internal.async/pending)) (finally (def cleanup-effects (+ cleanup-effects 1)))))").unwrap());
    assert!(host.pump_one().unwrap());
    host.report(HostReport::Interrupted);
    host.request_cancel_pending().unwrap();
    host.injected_observation_interrupt = Some(("counts", 0));
    let error = host.retired().unwrap_err();
    assert!(host.observation_interrupted(&error));
    assert!(
        !host.tasks.is_empty(),
        "unknown retirement must retain pending cleanup roots"
    );
    assert!(host.session.async_task_counts().unwrap().0 > 0);
    // Continue through the real loop with one additional input signal; the
    // explicit first cancellation has not been mislabeled completion/reset.
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([InputEvent::Interrupt, InputEvent::Eof]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    let effects = host.session.eval("cleanup-effects").unwrap();
    assert_eq!(
        host.display.display(&mut host.session, &effects).unwrap(),
        "1"
    );
    assert_eq!(host.session.async_task_counts().unwrap(), (0, 0, 0));
    assert_eq!(
        String::from_utf8_lossy(&host.output).matches("^C").count(),
        2
    );
    assert!(host.errors.is_empty());
}
#[test]
fn interrupted_submission_tracking_retains_result_without_replaying_effect() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    drop(host.submit("(def once-effects 0)").unwrap());
    host.injected_observation_interrupt = Some(("submission-tracking", 0));
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Line("(do (def once-effects (+ once-effects 1)) 47191)".into()),
            InputEvent::Interrupt,
            InputEvent::Eof,
        ]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    assert!(host.completed_submission.is_none());
    assert!(host.injected_observation_interrupt.is_none());
    let effects = host.session.eval("once-effects").unwrap();
    assert_eq!(
        host.display.display(&mut host.session, &effects).unwrap(),
        "1"
    );
    let output = String::from_utf8_lossy(&host.output);
    assert_eq!(
        output.matches("47191").count(),
        1,
        "completed value reported exactly once"
    );
    assert_eq!(output.matches("^C").count(), 1);
    assert!(output.find("^C").unwrap() < output.find("47191").unwrap());
    assert!(host.errors.is_empty());
}

#[test]
fn interrupted_reset_second_preflight_preserves_reset_intent() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    let old_nil = host.session.eval("nil").unwrap();
    host.injected_observation_interrupt = Some(("reset-counts", 0));
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Line(":reset".into()),
            InputEvent::Interrupt,
            InputEvent::Line("(+ 47200 2)".into()),
            InputEvent::Eof,
        ]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    assert!(host.injected_observation_interrupt.is_none());
    assert!(
        matches!(
            host.session.future_status(&old_nil),
            Err(SessionError::ForeignValue)
        ),
        "reset actually replaced the old Session"
    );
    let output = String::from_utf8_lossy(&host.output);
    assert_eq!(output.matches("^C").count(), 1);
    assert_eq!(output.matches("47202").count(), 1);
    assert!(
        host.errors.is_empty(),
        "preflight interrupt is acknowledged through input, not reported as reset failure"
    );
}
#[test]
fn noninterrupt_postsubmission_tracking_failure_terminates_before_next_source() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    drop(host.submit("(def once-effects 0)").unwrap());
    host.injected_submission_tracking_failure = true;
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Line("(do (def once-effects (+ once-effects 1)) 47192)".into()),
            InputEvent::Line("(def once-effects 999)".into()),
        ]),
    };
    let error = match session_event_loop::run(&mut host, &mut input) {
        Err(session_event_loop::LoopError::Host(error)) => error,
        other => panic!("expected conservative termination, got {other:?}"),
    };
    assert!(!error.is_interrupt());
    assert!(host.submission_error_requires_quarantine(&error));
    // A stale async recovery receipt cannot authorize this submission.
    host.last_pump_recovered = true;
    assert!(host.submission_error_requires_quarantine(&error));
    assert!(
        host.completed_submission.is_some(),
        "committed result stays rooted for teardown"
    );
    assert_eq!(input.events.len(), 1, "next source is never consumed");
    let effects = host.session.eval("once-effects").unwrap();
    assert_eq!(
        host.display.display(&mut host.session, &effects).unwrap(),
        "1"
    );
    assert!(
        host.output.is_empty(),
        "no apparently successful report or continuing prompt"
    );
    assert!(
        host.errors.is_empty(),
        "return the original error to the frontend owner"
    );
}

#[test]
fn ordinary_submission_compile_and_language_errors_keep_prompt_usable() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Line("(unresolved-test-function)".into()),
            InputEvent::Line("(throw 88)".into()),
            InputEvent::Line("(+ 47300 3)".into()),
            InputEvent::Eof,
        ]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    assert!(host.completed_submission.is_none());
    assert!(!host.submission_quarantined);
    assert_eq!(
        String::from_utf8_lossy(&host.output)
            .matches("47303")
            .count(),
        1
    );
    assert!(!host.errors.is_empty());
}
#[test]
fn cancellation_preflight_interrupt_preserves_intent_and_buffered_source() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    for site in ["cancel-tracking", "cancel-retiring-count"] {
        for intent in ["interrupt", "reset", "exit", "eof"] {
            let mut host = host();
            drop(host.submit("(def cancel-effects 0) (def cancelling-owner (suss.async/future* (try (suss.async/await* (suss.internal.async/pending)) (finally (suss.async/await* (suss.async/future* (def cancel-effects (+ cancel-effects 1))))))))").unwrap());
            assert!(host.pump_one().unwrap());
            assert_eq!(host.session.async_task_counts().unwrap(), (1, 0, 0));
            let old_nil = host.session.eval("nil").unwrap();
            let owner = host.session.eval("cancelling-owner").unwrap();
            host.injected_observation_interrupt = Some((site, 0));
            host.repeat_observation_interrupt = true;
            let initial = match intent {
                "interrupt" => InputEvent::Interrupt,
                "reset" => InputEvent::Line(":reset".into()),
                "exit" => InputEvent::Line(":quit".into()),
                _ => InputEvent::Eof,
            };
            let buffered = if intent == "interrupt" {
                "(+ 48600 cancel-effects)"
            } else {
                "(+ 48600 1)"
            };
            let mut input = InterruptInput {
                events: std::collections::VecDeque::from([
                    initial,
                    InputEvent::Line(buffered.into()),
                    InputEvent::Interrupt,
                    InputEvent::Interrupt,
                    InputEvent::Eof,
                ]),
            };
            session_event_loop::run(&mut host, &mut input).unwrap();
            assert!(
                host.injected_observation_interrupt.is_none(),
                "{site}/{intent}"
            );
            assert_eq!(host.session.async_task_counts().unwrap(), (0, 0, 0));
            let output = String::from_utf8_lossy(&host.output);
            assert_eq!(
                output.matches("^C").count(),
                if intent == "interrupt" { 3 } else { 2 },
                "one acknowledgment per actual input signal: {site}/{intent}"
            );
            if matches!(intent, "exit" | "eof") {
                assert!(!output.contains("48601"), "exit intent survives preflight");
                let effects = host.session.eval("cancel-effects").unwrap();
                assert_eq!(
                    host.display.display(&mut host.session, &effects).unwrap(),
                    "1",
                    "awaited cleanup runs once"
                );
            } else {
                assert_eq!(
                    output.matches("48601").count(),
                    1,
                    "buffered source executes once after retirement: {site}/{intent}"
                );
            }
            if intent == "reset" {
                assert!(
                    matches!(
                        host.session.future_status(&old_nil),
                        Err(SessionError::ForeignValue)
                    ),
                    "reset intent survives preflight"
                );
            } else {
                assert_eq!(
                    host.session.future_status(&owner).unwrap(),
                    Some(FutureStatus::Cancelled)
                );
            }
            assert!(host.errors.is_empty(), "{site}/{intent}: {:?}", host.errors);
        }
    }
}

#[test]
fn cancellation_mutation_interrupt_clears_stale_observation_and_stops_input() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    drop(
        host.submit("(suss.async/future* (suss.async/await* (suss.internal.async/pending)))")
            .unwrap(),
    );
    assert!(host.pump_one().unwrap());
    host.deferred_observation_interrupt = true;
    host.last_pump_recovered = true;
    host.injected_cancel_mutation_interrupt = true;
    // This call mutates real task cancellation state, then models a trap
    // without a proven recovery receipt. It must never be observer-retried.
    let error = host.request_cancel_pending().unwrap_err();
    assert!(error.is_interrupt());
    assert!(!host.observation_interrupted(&error));
    assert!(
        !host.tasks.is_empty(),
        "retain owners for conservative teardown"
    );
    // Exercise the loop caller too, after a fresh Session and stale flags.
    let mut host = self::host();
    drop(
        host.submit("(suss.async/future* (suss.async/await* (suss.internal.async/pending)))")
            .unwrap(),
    );
    assert!(host.pump_one().unwrap());
    host.deferred_observation_interrupt = true;
    host.last_pump_recovered = true;
    host.injected_cancel_mutation_interrupt = true;
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Interrupt,
            InputEvent::Line("(must-not-run)".into()),
            InputEvent::Interrupt,
        ]),
    };
    let error = match session_event_loop::run(&mut host, &mut input) {
        Err(session_event_loop::LoopError::Host(error)) => error,
        other => panic!("mutation interruption must terminate: {other:?}"),
    };
    assert!(error.is_interrupt());
    assert!(!host.observation_interrupted(&error));
    assert_eq!(
        input.events.len(),
        2,
        "no input or source retry after mutation trap"
    );
    assert_eq!(
        String::from_utf8_lossy(&host.output).matches("^C").count(),
        1
    );
    assert!(!host.tasks.is_empty());
}

#[test]
fn pending_fifo_idle_proof_skips_dispatch_and_defers_signal_until_cleanup() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pending");
    let cpath = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
    // Keep a writer open with no bytes, so the actual reader stays Pending.
    let _writer = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .unwrap();
    let mut host = host();
    let path = serde_json::to_string(path.to_str().unwrap()).unwrap();
    drop(host.submit(&format!("(def idle-effects 0) (def idle-owner (suss.async/future* (try (suss.async/await* (suss.io/read-byte {path})) (finally (def idle-effects (+ idle-effects 1))))))")).unwrap());
    assert!(host.pump_one().unwrap());
    host.poll_completions().unwrap();
    assert_eq!(host.endpoints.len(), 1);
    let slot = host.endpoints[0].file.as_ref().unwrap().clone();
    assert!(slot.lock().unwrap().is_some());
    let dispatched = host.dispatched_turns;
    for _ in 0..16 {
        assert!(!host.pump_one().unwrap());
    }
    assert_eq!(host.dispatched_turns, dispatched, "pending is not runnable");
    assert_eq!(host.session.async_task_counts().unwrap(), (1, 0, 0));
    host.injected_observation_interrupt = Some(("dispatch-needed", 0));
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Line("(+ 48000 idle-effects)".into()),
            InputEvent::Interrupt,
            InputEvent::Eof,
        ]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    assert!(host.injected_observation_interrupt.is_none());
    assert!(
        slot.lock().unwrap().is_none(),
        "native read fd closes despite retained controller root"
    );
    assert_eq!(host.session.async_task_counts().unwrap(), (0, 0, 0));
    assert_eq!(host.session.stats().pending_host_requests, 0);
    let output = String::from_utf8_lossy(&host.output);
    assert_eq!(output.matches("^C").count(), 1);
    assert_eq!(
        output.matches("48001").count(),
        1,
        "awaited cancellation cleanup precedes buffered source"
    );
    assert!(host.errors.is_empty());
}

#[test]
fn pending_stream_and_fifo_idle_proof_preserves_cancellation_cleanup() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pending");
    let cpath = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
    // Keep a writer open with no bytes, so the actual reader stays Pending.
    let _writer = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .unwrap();
    let mut host = host();
    let path = serde_json::to_string(path.to_str().unwrap()).unwrap();
    drop(host.submit(&format!("(def idle-effects 0) (def pair (suss.internal.async/stream-pair 1)) (def reader (suss.internal.async/stream-pair-reader pair)) (def idle-owner (suss.async/future* (try (suss.async/await* (suss.io/read-byte {path})) (finally (suss.async/await* (suss.async/future* (def idle-effects (+ idle-effects 1)))))))) (def reading (suss.async/future* (try (suss.async/await* (suss.internal.async/stream-operation-future (suss.internal.async/stream-begin-read reader 1))) (finally (def idle-effects (+ idle-effects 1))))))")).unwrap());
    assert!(host.pump_one().unwrap());
    assert!(host.pump_one().unwrap());
    host.poll_completions().unwrap();
    assert_eq!(host.endpoints.len(), 1);
    let slot = host.endpoints[0].file.as_ref().unwrap().clone();
    assert!(slot.lock().unwrap().is_some());
    assert_eq!(host.session.pending_stream_operation_count().unwrap(), 1);
    let dispatched = host.dispatched_turns;
    for _ in 0..16 {
        assert!(!host.pump_one().unwrap());
    }
    assert_eq!(host.dispatched_turns, dispatched, "pending is not runnable");
    assert_eq!(host.session.async_task_counts().unwrap(), (2, 0, 0));
    host.injected_observation_interrupt = Some(("dispatch-needed", 0));
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Line("(+ 48500 idle-effects)".into()),
            InputEvent::Interrupt,
            InputEvent::Eof,
        ]),
    };
    session_event_loop::run(&mut host, &mut input).unwrap();
    assert!(host.injected_observation_interrupt.is_none());
    assert!(
        slot.lock().unwrap().is_none(),
        "native read fd closes despite retained controller root"
    );
    assert_eq!(host.session.async_task_counts().unwrap(), (0, 0, 0));
    assert_eq!(host.session.stats().pending_host_requests, 0);
    assert_eq!(host.session.pending_stream_operation_count().unwrap(), 0);
    let output = String::from_utf8_lossy(&host.output);
    assert_eq!(output.matches("^C").count(), 1);
    assert_eq!(
        output.matches("48502").count(),
        1,
        "awaited cancellation cleanup precedes buffered source"
    );
    assert!(host.errors.is_empty());
}

#[test]
fn no_dispatch_idle_path_still_reports_completed_source_failures() {
    let mut host = host();
    drop(host.submit("(suss.async/future* (throw 48101))").unwrap());
    // Complete source directly, leaving its tracked owner for the host to
    // observe on an idle turn rather than in pump's post-dispatch branch.
    assert!(host.session.run_async_turn().unwrap());
    assert_eq!(
        host.session.observe_async_dispatch().unwrap(),
        AsyncDispatch::NoDispatchNeeded
    );
    assert!(!host.pump_one().unwrap());
    assert_eq!(host.dispatched_turns, 0);
    let reports = host.take_async_reports();
    assert_eq!(reports.len(), 1);
    assert!(matches!(
        &reports[0],
        HostReport::Error(SessionError::Language(_))
    ));
    assert!(!host.pump_one().unwrap());
    assert!(host.take_async_reports().is_empty());
}

#[test]
fn ownerless_mutation_interrupt_never_reuses_idle_or_recovery_proof() {
    use super::super::{session_event_loop, terminal_input::InputEvent};
    let mut host = host();
    assert!(!host.pump_one().unwrap()); // prior successful NoDispatchNeeded
    drop(
        host.submit("(suss.async/future* (suss.async/await* (suss.internal.async/pending)))")
            .unwrap(),
    );
    host.last_pump_recovered = true; // stale proof must clear at the new call
    host.injected_ownerless_mutation_interrupt = true;
    let mut input = InterruptInput {
        events: std::collections::VecDeque::from([
            InputEvent::Interrupt,
            InputEvent::Line("(must-not-run)".into()),
        ]),
    };
    let error = match session_event_loop::run(&mut host, &mut input) {
        Err(session_event_loop::LoopError::Host(error)) => error,
        other => panic!("uncertain mutation must quarantine: {other:?}"),
    };
    assert!(error.is_interrupt());
    assert!(!host.observation_interrupted(&error));
    assert_eq!(
        host.async_error_disposition(&error),
        AsyncErrorDisposition::Quarantine
    );
    assert!(host.session.last_async_turn_recovered_owner().is_none());
    assert_eq!(host.dispatched_turns, 1);
    assert!(!host.tasks.is_empty(), "uncertain producer remains rooted");
    assert_eq!(input.events.len(), 2);
    assert!(host.output.is_empty());
}
