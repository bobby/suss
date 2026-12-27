use super::{Command, success};

#[test]
fn project_basis_contracts_only_checks_world_without_loading_provider() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(
        root.join("api.wit"),
        "package demo:app; world app { import answer: func() -> u32; }",
    )
    .unwrap();
    fs::write(
        root.join("deps.edn"),
        r#"
      {:suss/components {demo/native {:local/root "provider.wasm"}}
       :suss/builds {:app {:wit "api.wit" :providers {"answer" {:component demo/native}}}}}"#,
    )
    .unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_suss"))
            .current_dir(root.join("nested"))
            .arg("-Srepro")
            .args(args)
            .output()
            .unwrap()
    };
    let inspect = || {
        let result = cli(&["basis", "--contracts-only", "--format", "json"]);
        success(&result);
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let contracts = inspect();
    let report = &contracts["contracts"];
    assert_eq!(report["builds"][":app"]["world"], "app");
    assert_eq!(
        report["builds"][":app"]["providers"]["answer"]["component"],
        "demo/native"
    );
    assert!(report["components"].as_object().unwrap().is_empty());
    assert!(!cli(&["basis"]).status.success());
    fs::write(root.join("provider.wasm"), b"\0asm\x01\0\0\0").unwrap();
    assert_eq!(contracts, inspect());
    let check = cli(&["deps", "check"]);
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("bare core"));
    fs::write(
        root.join("api.wit"),
        "package demo:app; world app { import answer: func() -> u64; }",
    )
    .unwrap();
    assert_ne!(
        report["packages"][":app/wit"]["sha256"],
        inspect()["contracts"]["packages"][":app/wit"]["sha256"]
    );
}
