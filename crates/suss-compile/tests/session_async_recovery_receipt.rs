//! A receipt suppresses only the exact task whose trap was already reported.
use suss_compile::portable_session::{FutureState, Session, SessionError, SessionOptions};

#[test]
fn recovered_receipt_identifies_only_trapped_owner_and_clears_on_next_turn() {
    let mut session = Session::with_options(SessionOptions {
        fuel_per_operation: 50_000,
        ..Default::default()
    })
    .unwrap();
    session.eval("(def unrelated (suss.async/future* (throw 7))) (def trapped (suss.async/future* ((fn [] (loop [] (recur))))))").unwrap();
    assert!(!session.last_async_turn_recovered());
    assert!(session.run_async_turn().unwrap());
    assert!(!session.last_async_turn_recovered());
    let error = session.run_async_turn().unwrap_err();
    assert!(matches!(error, SessionError::Trap(_)));
    assert!(session.last_async_turn_recovered());
    let receipt = session.last_async_turn_recovered_owner().unwrap();
    let trapped = session.eval("trapped").unwrap();
    let unrelated = session.eval("unrelated").unwrap();
    assert!(session.values_identical(&receipt, &trapped).unwrap());
    assert!(!session.values_identical(&receipt, &unrelated).unwrap());
    let Some(FutureState::Failed(payload)) = session.future_state(&trapped).unwrap() else {
        panic!("trapped owner not Failed")
    };
    assert!(session.is_async_runtime_trap(&payload).unwrap());
    let Some(FutureState::Failed(other_payload)) = session.future_state(&unrelated).unwrap() else {
        panic!("unrelated owner not Failed")
    };
    assert!(!session.is_async_runtime_trap(&other_payload).unwrap());
    let mut foreign = Session::new().unwrap();
    let foreign_nil = foreign.eval("nil").unwrap();
    assert!(matches!(
        session.is_async_runtime_trap(&foreign_nil),
        Err(SessionError::ForeignValue)
    ));
    session.collect().unwrap();
    assert!(session.last_async_turn_recovered());
    assert!(!session.run_async_turn().unwrap());
    assert!(!session.last_async_turn_recovered());
    assert!(session.last_async_turn_recovered_owner().is_none());
    session.reset().unwrap();
    assert!(!session.last_async_turn_recovered());
}

#[test]
fn preclaim_fuel_trap_does_not_forge_a_recovery_receipt() {
    // Zero-budget turn traps before an active resume can be claimed. Recovery
    // may prune idempotently, but it did not fail an owner and has no receipt.
    let mut session = Session::with_options(SessionOptions {
        fuel_per_operation: 0,
        ..Default::default()
    })
    .unwrap();
    assert!(session.run_async_turn().is_err());
    assert!(!session.last_async_turn_recovered());
    assert!(session.last_async_turn_recovered_owner().is_none());
}

#[test]
fn recovery_receipt_tracks_claim_until_terminal_publication_at_every_fuel_offset() {
    let mut session = Session::new().unwrap();
    let spawn = session.eval("(fn [] (suss.async/future* 42))").unwrap();
    let mut before_claim = 0;
    let mut recovered = 0;
    for budget in 0..=32768 {
        let owner = session.invoke(&spawn, &[]).unwrap();
        session.set_operation_fuel(budget);
        let turn = session.run_async_turn();
        session.set_operation_fuel(1_000_000);
        let receipt = session.last_async_turn_recovered_owner();
        assert_eq!(session.last_async_turn_recovered(), receipt.is_some());
        let state = session.future_state(&owner).unwrap().unwrap();
        if matches!(turn, Ok(true)) {
            assert!(matches!(state, FutureState::Ready(_)));
            assert!(receipt.is_none());
            assert!(before_claim > 0 && recovered > 0);
            return;
        }
        assert!(
            matches!(turn, Err(SessionError::Trap(ref error))
            if error.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel)),
            "unexpected turn at fuel {budget}: {turn:?}"
        );
        match state {
            FutureState::Pending => {
                before_claim += 1;
                assert!(receipt.is_none());
                assert!(session.run_async_turn().unwrap(), "lost owner at {budget}");
                assert!(matches!(
                    session.future_state(&owner).unwrap(),
                    Some(FutureState::Ready(_))
                ));
            }
            FutureState::Failed(payload) => {
                recovered += 1;
                assert!(session.is_async_runtime_trap(&payload).unwrap());
                assert!(session.values_identical(&receipt.unwrap(), &owner).unwrap());
            }
            FutureState::Ready(_) => assert!(receipt.is_none()),
            FutureState::Cancelled => panic!("unexpected cancellation at {budget}"),
        }
        assert!(
            !session.run_async_turn().unwrap(),
            "replayed owner at {budget}"
        );
        assert!(session.last_async_turn_recovered_owner().is_none());
    }
    panic!("no successful turn within sweep");
}
