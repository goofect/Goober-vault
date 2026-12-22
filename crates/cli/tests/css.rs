//! `notes css`: the way back when a stylesheet makes the app unusable (REQ-WRK-21).

use std::path::Path;
use std::process::{Command, Output};

use notes_core::VaultSession;
use notes_core::free_form::STYLESHEET_PATH;

fn css(action: &str, vault: &Path, data: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_notes"));
    command.args(["css", action]).arg(vault).arg("--json");
    if let Some(data) = data {
        command.arg("--data-dir").arg(data);
    }
    command.output().unwrap()
}

fn value(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn css_commands_switch_the_device_and_check_the_file() {
    let vault = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let sheet = vault.path().join(STYLESHEET_PATH);
    std::fs::create_dir_all(sheet.parent().unwrap()).unwrap();
    std::fs::write(&sheet, ".item { color: red; }").unwrap();

    // A folder the app never opened has no switch to change.
    assert_eq!(
        css("enable", vault.path(), Some(data.path())).status.code(),
        Some(1)
    );
    drop(VaultSession::open(vault.path(), data.path(), |_| {}).unwrap());

    let status = css("status", vault.path(), Some(data.path()));
    assert_eq!(status.status.code(), Some(0));
    assert_eq!(
        value(&status),
        serde_json::json!({ "enabled": false, "size": 21, "diagnostics": [] })
    );
    for (action, enabled) in [("enable", true), ("disable", false)] {
        assert_eq!(
            css(action, vault.path(), Some(data.path())).status.code(),
            Some(0)
        );
        let status = css("status", vault.path(), Some(data.path()));
        assert_eq!(value(&status)["enabled"], enabled);
    }
    // Another data folder is refused, not reported as done.
    let other = tempfile::tempdir().unwrap();
    assert_eq!(
        css("disable", vault.path(), Some(other.path()))
            .status
            .code(),
        Some(1)
    );

    assert_eq!(css("check", vault.path(), None).status.code(), Some(0));
    std::fs::write(&sheet, "@import \"other.css\";\n.item { color: red; }").unwrap();
    let check = css("check", vault.path(), None);
    assert_eq!(check.status.code(), Some(1));
    assert_eq!(
        value(&check)["diagnostics"][0]["code"],
        "css.blocked_at_rule"
    );
}
