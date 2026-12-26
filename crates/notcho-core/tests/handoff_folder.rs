//! The handoff folder every notcho app shares (ADR 0030): the election's `host.lock`, which the
//! kernel drops when its holder exits or crashes, and the host's `host.json`.

use std::sync::{Arc, Barrier};
use std::thread;

use notcho_core::handoff::HandoffFolder;
use notcho_protocol::handoff::HostRecord;

fn record(port: u16) -> HostRecord {
    HostRecord {
        port,
        token: "ab".repeat(32),
        runtime: "1.0.0".into(),
        abi: 1,
        bundle_id: "com.example.weather".into(),
        pid: 42,
    }
}

#[test]
fn of_two_apps_starting_at_once_exactly_one_gets_the_lock() {
    for _ in 0..50 {
        let dir = tempfile::tempdir().unwrap();
        let folder = Arc::new(HandoffFolder::new(dir.path().join("handoff")));
        let start = Arc::new(Barrier::new(2));
        let racers: Vec<_> = (0..2)
            .map(|_| {
                let (folder, start) = (folder.clone(), start.clone());
                thread::spawn(move || {
                    start.wait();
                    folder.try_lock().unwrap()
                })
            })
            .collect();
        let locks: Vec<_> = racers
            .into_iter()
            .map(|racer| racer.join().unwrap())
            .collect();
        assert_eq!(locks.iter().filter(|lock| lock.is_some()).count(), 1);
    }
}

#[test]
fn the_lock_is_free_again_once_its_host_lets_go() {
    let dir = tempfile::tempdir().unwrap();
    let folder = HandoffFolder::new(dir.path().to_owned());
    let host = folder.try_lock().unwrap().expect("the first app hosts");
    assert!(folder.try_lock().unwrap().is_none());
    drop(host);
    assert!(folder.try_lock().unwrap().is_some());
}

#[test]
fn the_host_record_reads_back_and_is_replaced_whole() {
    let dir = tempfile::tempdir().unwrap();
    let folder = HandoffFolder::new(dir.path().join("handoff"));
    assert_eq!(folder.read_record().unwrap(), None);
    let lock = folder.try_lock().unwrap().unwrap();
    folder.write_record(&lock, &record(50123)).unwrap();
    folder.write_record(&lock, &record(50124)).unwrap();
    let read = folder.read_record().unwrap().unwrap();
    assert_eq!(HostRecord::parse(&read).unwrap(), record(50124));
    let mut names: Vec<_> = std::fs::read_dir(dir.path().join("handoff"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["host.json", "host.lock"],
        "no temporary file is left"
    );
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_host_record_and_its_token() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = HandoffFolder::new(dir.path().to_owned());
    let lock = folder.try_lock().unwrap().unwrap();
    folder.write_record(&lock, &record(50123)).unwrap();
    let mode = std::fs::metadata(dir.path().join("host.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_folder_that_cant_be_made_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let folder = HandoffFolder::new(file.join("handoff"));
    assert!(folder.try_lock().is_err());
}

#[test]
fn a_record_that_cant_be_read_is_an_error() {
    // A folder where host.json should be: a read error on every OS (a path under a file is only "not found" on Windows).
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("host.json")).unwrap();
    assert!(
        HandoffFolder::new(dir.path().to_path_buf())
            .read_record()
            .is_err()
    );
}

#[test]
fn the_shared_folder_is_in_the_home_it_is_given() {
    let folder = HandoffFolder::in_home(std::path::Path::new("/Users/someone"));
    let relative = HandoffFolder::in_home_on(std::env::consts::OS);
    assert_eq!(
        folder.dir(),
        std::path::Path::new("/Users/someone").join(relative)
    );
}

/// Every notcho app of the user's on an OS finds the same folder from the home folder (spec
/// §15.8): the per-user app data each OS has, writable by that user alone.
#[test]
fn each_os_keeps_the_shared_folder_in_its_per_user_app_data() {
    assert_eq!(
        HandoffFolder::in_home_on("macos"),
        "Library/Application Support/dev.notchonotcho.handoff"
    );
    assert_eq!(
        HandoffFolder::in_home_on("windows"),
        "AppData/Local/dev.notchonotcho.handoff"
    );
    assert_eq!(
        HandoffFolder::in_home_on("linux"),
        ".local/state/dev.notchonotcho.handoff"
    );
    assert_eq!(
        HandoffFolder::in_home_on("freebsd"),
        ".local/state/dev.notchonotcho.handoff",
        "any other Unix as Linux"
    );
}

#[test]
fn a_new_host_clears_the_last_hosts_record_and_a_missing_one_is_nothing_to_clear() {
    let dir = tempfile::tempdir().unwrap();
    let folder = HandoffFolder::new(dir.path().join("handoff"));
    let lock = folder.try_lock().unwrap().unwrap();
    folder.clear_record(&lock).unwrap();
    folder.write_record(&lock, &record(50123)).unwrap();
    folder.clear_record(&lock).unwrap();
    assert_eq!(folder.read_record().unwrap(), None);
}

#[test]
fn a_record_that_cant_be_cleared_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let folder = HandoffFolder::new(dir.path().join("handoff"));
    let lock = folder.try_lock().unwrap().unwrap();
    std::fs::create_dir(folder.dir().join("host.json")).unwrap();
    assert!(folder.clear_record(&lock).is_err());
}
