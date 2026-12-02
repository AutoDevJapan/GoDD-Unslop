#![cfg(feature = "mcp")]

use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const ORIGINAL: &str = "確認を行いました。\r\n";
const FORMATTED: &str = "確認しました。\r\n";
const DISPLAY_ERROR: &str = "GoDD Unslopで返信を補正できませんでした。";
const ID: &str = "51dcb560-a731-4e06-b4f7-1cba4607907b";

fn display(profile: Option<&Path>, index: u32, final_batch: bool, delta: &str) -> String {
    display_for(ID, profile, index, final_batch, delta)
}

fn display_for(
    id: &str,
    profile: Option<&Path>,
    index: u32,
    final_batch: bool,
    delta: &str,
) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_godd-unslop"));
    command
        .arg("claude-display")
        .env_remove("LOCALAPPDATA")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = profile {
        command
            .env("LOCALAPPDATA", path)
            .env("XDG_RUNTIME_DIR", path);
    }
    let mut child = command.spawn().unwrap();
    serde_json::to_writer(
        child.stdin.as_mut().unwrap(),
        &json!({
            "hook_event_name": "MessageDisplay",
            "message_id": id,
            "index": index,
            "final": final_batch,
            "delta": delta,
        }),
    )
    .unwrap();
    child.stdin.take().unwrap().flush().unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let message: Value = serde_json::from_slice(&output.stdout).unwrap();
    message["hookSpecificOutput"]["displayContent"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn single_batch_formats_without_a_cache_location() {
    assert_eq!(display(None, 0, true, ORIGINAL), FORMATTED);
}

#[test]
fn split_batches_require_a_cache_location() {
    assert_eq!(display(None, 0, false, ORIGINAL), "");
    assert_eq!(display(None, 1, true, "完了。"), DISPLAY_ERROR);
}

#[test]
fn configured_profile_keeps_single_batch_receipts() {
    let profile = tempfile::tempdir().unwrap();
    assert_eq!(display(Some(profile.path()), 0, true, ORIGINAL), FORMATTED);
    assert_eq!(display(Some(profile.path()), 0, true, ORIGINAL), "");
    assert_eq!(
        display(Some(profile.path()), 0, true, "矛盾した本文"),
        DISPLAY_ERROR
    );
    let cache = profile.path().join("GoDD-Unslop").join("claude-display");
    assert!(cache.join(format!("{ID}.closed")).is_file());
    assert!(!cache.join(format!("{ID}.pending")).exists());
}

#[test]
fn an_unusable_configured_profile_does_not_skip_the_receipt() {
    let profile = tempfile::tempdir().unwrap();
    let file = profile.path().join("not-a-directory");
    std::fs::write(&file, b"fixture").unwrap();
    assert_eq!(display(Some(&file), 0, true, ORIGINAL), DISPLAY_ERROR);
    assert_eq!(std::fs::read(file).unwrap(), b"fixture");
}

#[test]
fn single_batch_does_not_wait_for_another_messages_cache_lock() {
    use std::fs::{self, OpenOptions};

    const OTHER_ID: &str = "38356652-27a2-4ab2-a92e-24adea328870";
    let profile = tempfile::tempdir().unwrap();
    let dir = profile.path();
    assert_eq!(display_for(OTHER_ID, Some(dir), 0, false, ORIGINAL), "");
    let cache = dir.join("GoDD-Unslop").join("claude-display");
    let pending = cache.join(format!("{OTHER_ID}.pending"));
    let original_bytes = fs::read(&pending).unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(cache.join(".lock"))
        .unwrap();
    lock.lock().unwrap();

    assert_eq!(display(Some(dir), 0, true, ORIGINAL), FORMATTED);
    assert_eq!(display(Some(dir), 0, true, ORIGINAL), "");
    assert_eq!(display(Some(dir), 0, true, "矛盾した本文"), DISPLAY_ERROR);
    assert_eq!(fs::read(&pending).unwrap(), original_bytes);
    assert!(cache.join(format!("{ID}.closed")).is_file());

    drop(lock);
    assert_eq!(
        display_for(OTHER_ID, Some(dir), 1, true, "完了。"),
        "確認しました。\r\n完了。"
    );
}
