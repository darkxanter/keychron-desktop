use std::process::Command;

#[test]
fn qt_offscreen() {
    let status = Command::new(env!("CARGO_BIN_EXE_keychron-desktop"))
        .arg("--smoke-test")
        .env("QT_QPA_PLATFORM", "offscreen")
        .env_remove("KEYCHRON_TEST_IMAGE")
        .status()
        .expect("start Qt");
    assert!(status.success());
}
