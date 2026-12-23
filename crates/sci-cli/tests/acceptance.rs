use std::process::Command;

#[test]
fn cli_and_mcp_share_the_same_contract() {
    let output = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/m1_5/acceptance.py"
        ))
        .arg(env!("CARGO_BIN_EXE_sci"))
        .output()
        .expect("Python 3 is required for the CLI and MCP acceptance test");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
