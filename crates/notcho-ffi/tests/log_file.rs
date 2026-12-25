//! The log file the host writes beside the system log (spec §14.1).

#![cfg(not(loom))]

use std::fs;

use notcho_ffi::{LogFile, LogLevel};

#[test]
fn the_host_logs_from_info_up_to_the_file_in_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Logs").join("notcho");
    let file = LogFile::new(folder.to_string_lossy().into_owned());
    file.log(LogLevel::Debug, None, "dropped".to_owned());
    file.log(LogLevel::Info, None, "core".to_owned());
    file.log(
        LogLevel::Warn,
        Some("com.example.a".to_owned()),
        "warned".to_owned(),
    );
    file.log(
        LogLevel::Error,
        Some("com.example.a".to_owned()),
        "failed".to_owned(),
    );
    let text = fs::read_to_string(folder.join("notcho.log")).unwrap();
    let lines: Vec<&str> = text.lines().map(|l| &l[25..]).collect();
    assert_eq!(
        lines,
        [
            "INFO  core core",
            "WARN  com.example.a warned",
            "ERROR com.example.a failed"
        ]
    );
}

#[test]
fn a_folder_that_cant_be_written_logs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, "").unwrap();
    let file = LogFile::new(blocked.join("logs").to_string_lossy().into_owned());
    file.log(LogLevel::Error, None, "dropped".to_owned());
    assert_eq!(fs::read_to_string(&blocked).unwrap(), "");
}

#[test]
fn a_notice_reaches_the_file_after_its_plugin_used_up_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let file = LogFile::new(dir.path().to_string_lossy().into_owned());
    // 1,024-byte lines fill the plugin's 64 KB to the byte.
    for _ in 0..64 {
        file.log(LogLevel::Info, Some("a".to_owned()), "x".repeat(990));
    }
    file.notice(LogLevel::Error, Some("a".to_owned()), "crashed".to_owned());
    file.notice(LogLevel::Debug, None, "too fine".to_owned());
    let text = fs::read_to_string(dir.path().join("notcho.log")).unwrap();
    assert_eq!(&text.lines().last().unwrap()[25..], "ERROR a crashed");
}

#[test]
fn flushing_writes_the_summaries_still_waiting_while_the_file_stays_open() {
    let dir = tempfile::tempdir().unwrap();
    let file = LogFile::new(dir.path().to_string_lossy().into_owned());
    for _ in 0..65 {
        file.log(LogLevel::Info, Some("a".to_owned()), "x".repeat(990));
    }
    file.flush();
    let text = fs::read_to_string(dir.path().join("notcho.log")).unwrap();
    assert_eq!(
        &text.lines().last().unwrap()[25..],
        "WARN  a wrote 1 lines too many to the log; dropped"
    );
}
