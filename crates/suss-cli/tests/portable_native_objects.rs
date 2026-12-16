use suss_cli::portable_session::{Session, SessionError};

#[test]
fn object_adapters_are_unavailable_in_both_phases() {
    for mut session in [Session::new_repl().unwrap(), Session::new_macro().unwrap()] {
        for call in [
            "(suss.bootstrap/object-factory)",
            "(suss.bootstrap/object-default-prototype)",
            "(suss.bootstrap/native-object? nil)",
            "(suss.bootstrap/object-get nil 0)",
            "(suss.bootstrap/object-set nil 0 1)",
            "(suss.bootstrap/object-set-strict nil 0 1)",
            "(undefined? nil)",
            "(exists? missing)",
            "(root-obj)",
        ] {
            assert!(matches!(session.eval(call), Err(SessionError::Compile(_))), "{call}");
        }
    }
}
