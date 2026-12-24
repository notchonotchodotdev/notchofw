//! The rotating log file (spec §14.1): one line per record, rotated by size, kept across restarts.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use notcho_core::clock::VirtualClock;
use notcho_core::log::{FileLogger, KEPT, Level, Logger, MAX_FILE_BYTES, Record};
use notcho_core::sandbox::MAX_TEXT;

fn clock(secs: u64) -> Arc<VirtualClock> {
    Arc::new(VirtualClock::new(UNIX_EPOCH + Duration::from_secs(secs)))
}

fn log(logger: &FileLogger, level: Level, plugin: Option<&str>, message: &str) {
    logger.log(&Record {
        level,
        plugin,
        message,
        fields: &[],
    });
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_record_is_one_line_with_its_time_level_and_source() {
    let dir = tempfile::tempdir().unwrap();
    // 2026-12-24T10:20:30.045Z
    let clock = clock(1_798_107_630);
    clock.advance(Duration::from_millis(45));
    let logger = FileLogger::new(dir.path(), Level::Debug, clock);
    log(&logger, Level::Info, None, "core started");
    logger.log(&Record {
        level: Level::Error,
        plugin: Some("com.example.a"),
        message: "crashed",
        fields: &[("at", "load")],
    });
    log(&logger, Level::Debug, Some("com.example.a"), "d");
    log(&logger, Level::Warn, Some("com.example.a"), "w");
    assert_eq!(
        read(&dir.path().join("notcho.log")),
        "2026-12-24T10:20:30.045Z INFO  core core started\n\
         2026-12-24T10:20:30.045Z ERROR com.example.a crashed at=load\n\
         2026-12-24T10:20:30.045Z DEBUG com.example.a d\n\
         2026-12-24T10:20:30.045Z WARN  com.example.a w\n"
    );
}

#[test]
fn times_are_utc_dates_across_months_leap_days_and_centuries() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    for wall in [
        0,
        951_782_400,
        1_709_251_199,
        1_798_761_599,
        4_107_542_399,
        4_107_542_400,
    ] {
        clock.set_wall(UNIX_EPOCH + Duration::from_secs(wall));
        log(&logger, Level::Info, None, "t");
    }
    let times: Vec<String> = read(&dir.path().join("notcho.log"))
        .lines()
        .map(|l| l[..24].to_owned())
        .collect();
    assert_eq!(
        times,
        [
            "1970-01-01T00:00:00.000Z",
            "2000-02-29T00:00:00.000Z",
            "2024-02-29T23:59:59.000Z",
            "2026-12-31T23:59:59.000Z",
            // 2100 is no leap year.
            "2100-02-28T23:59:59.000Z",
            "2100-03-01T00:00:00.000Z",
        ]
    );
}

#[test]
fn a_wall_clock_before_1970_logs_as_1970() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    clock.set_wall(UNIX_EPOCH - Duration::from_secs(10));
    let logger = FileLogger::new(dir.path(), Level::Debug, clock);
    log(&logger, Level::Info, None, "t");
    assert!(read(&dir.path().join("notcho.log")).starts_with("1970-01-01T00:00:00.000Z"));
}

#[test]
fn records_below_the_minimum_level_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Info, clock(0));
    log(&logger, Level::Debug, None, "hidden");
    log(&logger, Level::Info, None, "shown");
    assert_eq!(
        read(&dir.path().join("notcho.log")),
        "1970-01-01T00:00:00.000Z INFO  core shown\n"
    );
}

#[test]
fn a_multi_line_message_stays_on_one_line_so_it_cant_forge_records() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Debug, clock(0));
    log(&logger, Level::Info, Some("p"), "a\nINFO  core forged\r\\n");
    assert_eq!(
        read(&dir.path().join("notcho.log")),
        "1970-01-01T00:00:00.000Z INFO  p a\\nINFO  core forged\\r\\\\n\n"
    );
}

#[test]
fn a_very_long_message_is_cut_on_a_character_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Debug, clock(0));
    log(&logger, Level::Info, None, &"é".repeat(MAX_TEXT));
    let line = read(&dir.path().join("notcho.log"));
    assert!(line.len() < MAX_TEXT + 100, "{}", line.len());
    assert!(line.ends_with(&format!("é… ({} more bytes)\n", MAX_TEXT)));
}

#[test]
fn the_file_rotates_at_its_size_and_keeps_the_newest_files() {
    let dir = tempfile::tempdir().unwrap();
    // Each line is 24 + 1 + 5 + 1 + 4 + 1 + 3 + 1 = 40 bytes.
    let logger = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock(0), 80);
    for n in 100..110 {
        log(&logger, Level::Info, None, &n.to_string());
    }
    assert_eq!(KEPT, 2);
    assert_eq!(
        files(dir.path()),
        ["notcho.1.log", "notcho.2.log", "notcho.log"]
    );
    let numbers = |name: &str| -> Vec<String> {
        read(&dir.path().join(name))
            .lines()
            .map(|l| l[36..].to_owned())
            .collect()
    };
    // Two lines fill 80 bytes exactly; the oldest files are gone.
    assert_eq!(numbers("notcho.2.log"), ["104", "105"]);
    assert_eq!(numbers("notcho.1.log"), ["106", "107"]);
    assert_eq!(numbers("notcho.log"), ["108", "109"]);
}

#[test]
fn a_line_longer_than_the_limit_still_goes_in_a_file_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock(0), 10);
    log(&logger, Level::Info, None, "first");
    log(&logger, Level::Info, None, "second");
    assert!(read(&dir.path().join("notcho.1.log")).ends_with("first\n"));
    assert!(read(&dir.path().join("notcho.log")).ends_with("second\n"));
}

#[test]
fn the_default_limit_is_a_megabyte() {
    assert_eq!(MAX_FILE_BYTES, 1024 * 1024);
}

#[test]
fn a_restart_appends_and_counts_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let first = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock(0), 100);
    log(&first, Level::Info, None, "100");
    log(&first, Level::Info, None, "101");
    drop(first);
    let second = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock(0), 100);
    log(&second, Level::Info, None, "102");
    assert!(
        read(&dir.path().join("notcho.1.log"))
            .ends_with("100\n1970-01-01T00:00:00.000Z INFO  core 101\n")
    );
    assert!(read(&dir.path().join("notcho.log")).ends_with("102\n"));
}

#[test]
fn a_missing_folder_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Logs with spaces").join("notcho");
    let logger = FileLogger::new(&folder, Level::Debug, clock(0));
    log(&logger, Level::Info, None, "x");
    assert!(read(&folder.join("notcho.log")).ends_with("x\n"));
    assert_eq!(logger.folder(), folder);
}

#[test]
fn a_folder_that_cant_be_made_logs_nothing_and_never_panics() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the folder should be: unwritable on every OS, even as root.
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, "").unwrap();
    let logger = FileLogger::new(blocked.join("logs"), Level::Debug, clock(0));
    log(&logger, Level::Info, None, "dropped");
    assert_eq!(read(&blocked), "");
}

#[test]
fn a_rotation_that_cant_rename_keeps_appending_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    // Non-empty folders where the rotated files go: no OS renames anything over them.
    block_rotation(dir.path());
    let logger = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock(0), 10);
    log(&logger, Level::Info, None, "first");
    log(&logger, Level::Info, None, "second");
    let current = read(&dir.path().join("notcho.log"));
    assert!(current.contains("first\n") && current.ends_with("second\n"));
}

#[test]
fn a_rotation_whose_new_file_cant_be_opened_logs_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    block_rotation(dir.path());
    let logger = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock(0), 10);
    log(&logger, Level::Info, None, "first");
    // Once the current file has been moved aside, a folder takes its name.
    fs::rename(dir.path().join("notcho.log"), dir.path().join("moved.log")).unwrap();
    fs::create_dir_all(dir.path().join("notcho.log").join("x")).unwrap();
    log(&logger, Level::Info, None, "second");
    log(&logger, Level::Info, None, "third");
    assert!(read(&dir.path().join("moved.log")).ends_with("first\n"));
    assert!(dir.path().join("notcho.log").is_dir());
}

fn block_rotation(dir: &Path) {
    for n in 1..=KEPT {
        fs::create_dir_all(dir.join(format!("notcho.{n}.log")).join("x")).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Debug, clock(0));
    log(&logger, Level::Info, None, "x");
    let mode = fs::metadata(dir.path().join("notcho.log"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn concurrent_writers_never_interleave_or_lose_lines() {
    let dir = tempfile::tempdir().unwrap();
    let logger = Arc::new(FileLogger::with_max_bytes(
        dir.path(),
        Level::Debug,
        clock(0),
        1_000_000,
    ));
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let logger = logger.clone();
            thread::spawn(move || {
                for n in 0..200 {
                    log(
                        &logger,
                        Level::Info,
                        Some(&format!("p{t}")),
                        &format!("line {n}"),
                    );
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let text = read(&dir.path().join("notcho.log"));
    assert_eq!(text.lines().count(), 1600);
    assert!(
        text.lines()
            .all(|l| l.starts_with("1970-01-01T00:00:00.000Z INFO  p"))
    );
}

#[test]
fn concurrent_writers_rotate_without_losing_lines() {
    let dir = tempfile::tempdir().unwrap();
    // 40-byte lines, 100 per file: each file has one writer's worth of lines, and all fit.
    let logger = Arc::new(FileLogger::with_max_bytes(
        dir.path(),
        Level::Debug,
        clock(0),
        4_000,
    ));
    let threads: Vec<_> = (0..3)
        .map(|_| {
            let logger = logger.clone();
            thread::spawn(move || {
                for n in 100..200 {
                    log(&logger, Level::Info, None, &n.to_string());
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let lines: usize = files(dir.path())
        .iter()
        .map(|name| read(&dir.path().join(name)).lines().count())
        .sum();
    assert_eq!(lines, 300);
}
