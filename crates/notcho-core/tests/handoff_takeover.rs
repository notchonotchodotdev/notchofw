//! The election's lock outlives no host (ADR 0030): the kernel drops it when the host is killed.
//! A test binary of its own: a child forked while another test holds a lock would keep that lock
//! until it execs.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use notcho_core::handoff::HandoffFolder;

#[test]
fn a_host_that_is_killed_leaves_the_lock_to_the_next_app() {
    let dir = tempfile::tempdir().unwrap();
    let folder = HandoffFolder::new(dir.path().to_owned());
    drop(folder.try_lock().unwrap());
    // Another process holds the lock with flock(2), as an app's host does, until it is killed.
    let mut host = Command::new("perl")
        .args(["-e", r#"use Fcntl ":flock"; open F, ">>", $ARGV[0] or die; flock F, LOCK_EX or die; $| = 1; print "locked\n"; sleep 60"#])
        .arg(dir.path().join("host.lock"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(host.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "locked\n");
    assert!(folder.try_lock().unwrap().is_none());
    host.kill().unwrap();
    host.wait().unwrap();
    assert!(folder.try_lock().unwrap().is_some());
}
