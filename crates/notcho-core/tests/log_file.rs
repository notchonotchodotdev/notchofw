//! The rotating log file (spec §14.1): one line per record, rotated by size, kept across restarts.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use notcho_core::clock::{Clock, VirtualClock};
use notcho_core::log::{FileLogger, KEPT, Level, Logger, MAX_FILE_BYTES, PLUGIN_BUDGET, Record};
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
    // An empty file is never rotated, so no empty `notcho.2.log`.
    assert_eq!(files(dir.path()), ["notcho.1.log", "notcho.log"]);
    assert!(read(&dir.path().join("notcho.1.log")).ends_with("first\n"));
    assert!(read(&dir.path().join("notcho.log")).ends_with("second\n"));
}

#[test]
fn the_default_limit_is_a_megabyte() {
    assert_eq!(MAX_FILE_BYTES, 1024 * 1024);
}

#[test]
fn a_plugin_may_write_64_kb_a_minute() {
    assert_eq!(PLUGIN_BUDGET, 64 * 1024);
}

/// A 1,000-byte message from plugin `a` makes a 1,034-byte line: 63 fit in its budget.
const KB_LINE: usize = 1034;
const KB_LINES_KEPT: usize = PLUGIN_BUDGET as usize / KB_LINE;

fn kb(logger: &FileLogger, n: usize) {
    for _ in 0..n {
        log(logger, Level::Info, Some("a"), &"x".repeat(1000));
    }
}

fn lines_of(text: &str, source: &str) -> usize {
    text.lines()
        .filter(|l| l[31..].starts_with(&format!("{source} ")))
        .count()
}

#[test]
fn a_chatty_plugin_is_cut_off_at_its_budget_and_told_once_the_minute_ends() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    kb(&logger, 200);
    let text = read(&dir.path().join("notcho.log"));
    assert_eq!(KB_LINES_KEPT, 63);
    assert_eq!(text.len(), KB_LINES_KEPT * KB_LINE);
    clock.advance(Duration::from_secs(60));
    log(&logger, Level::Info, None, "next");
    let text = read(&dir.path().join("notcho.log"));
    let tail: Vec<&str> = text.lines().skip(KB_LINES_KEPT).collect();
    assert_eq!(
        tail,
        [
            "1970-01-01T00:01:00.000Z WARN  a wrote 137 lines too many to the log; dropped",
            "1970-01-01T00:01:00.000Z INFO  core next",
        ]
    );
}

#[test]
fn lines_that_fill_the_budget_exactly_are_all_kept() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Debug, clock(0));
    // 1,024-byte lines: 64 make the budget.
    for _ in 0..65 {
        log(&logger, Level::Info, Some("a"), &"x".repeat(990));
    }
    assert_eq!(
        read(&dir.path().join("notcho.log")).len() as u64,
        PLUGIN_BUDGET
    );
}

#[test]
fn the_core_and_other_plugins_keep_every_line_while_one_is_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Debug, clock(0));
    for n in 0..200 {
        kb(&logger, 1);
        log(&logger, Level::Info, None, &format!("core {n}"));
        log(&logger, Level::Info, Some("b"), &format!("b {n}"));
    }
    let text = read(&dir.path().join("notcho.log"));
    assert_eq!(lines_of(&text, "a"), KB_LINES_KEPT);
    assert_eq!(lines_of(&text, "core"), 200);
    assert_eq!(lines_of(&text, "b"), 200);
}

#[test]
fn the_budget_comes_back_a_minute_after_the_plugins_first_line() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    kb(&logger, KB_LINES_KEPT);
    clock.advance(Duration::from_millis(59_999));
    kb(&logger, 1);
    clock.advance(Duration::from_millis(1));
    kb(&logger, KB_LINES_KEPT + 1);
    let text = read(&dir.path().join("notcho.log"));
    // The second minute's drop is told when that minute ends.
    assert_eq!(lines_of(&text, "a"), 2 * KB_LINES_KEPT + 1);
    assert_eq!(
        text.lines().nth(KB_LINES_KEPT).unwrap(),
        "1970-01-01T00:01:00.000Z WARN  a wrote 1 lines too many to the log; dropped"
    );
}

#[test]
fn a_minute_without_drops_writes_no_summary() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    log(&logger, Level::Info, Some("a"), "one");
    clock.advance(Duration::from_secs(60));
    log(&logger, Level::Info, Some("a"), "two");
    let text = read(&dir.path().join("notcho.log"));
    assert_eq!(text.lines().count(), 2);
}

#[test]
fn however_much_is_dropped_the_summary_is_one_short_line_a_minute() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    kb(&logger, KB_LINES_KEPT + 100_000);
    clock.advance(Duration::from_secs(60));
    log(&logger, Level::Info, None, "next");
    log(&logger, Level::Info, None, "and next");
    let text = read(&dir.path().join("notcho.log"));
    let summaries: Vec<&str> = text.lines().filter(|l| l.contains("too many")).collect();
    assert_eq!(
        summaries,
        ["1970-01-01T00:01:00.000Z WARN  a wrote 100000 lines too many to the log; dropped"]
    );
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

/// Past the second the logger waits between checks that `notcho.log` is still its file.
fn a_second_later(clock: &VirtualClock) {
    clock.advance(Duration::from_secs(1));
}

#[test]
fn a_file_still_in_place_a_second_later_is_appended_to() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    log(&logger, Level::Info, None, "first");
    a_second_later(&clock);
    log(&logger, Level::Info, None, "second");
    assert_eq!(
        read(&dir.path().join("notcho.log")),
        "1970-01-01T00:00:00.000Z INFO  core first\n\
         1970-01-01T00:00:01.000Z INFO  core second\n"
    );
}

#[test]
fn a_deleted_file_is_made_again_a_second_later() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    log(&logger, Level::Info, None, "first");
    fs::remove_file(dir.path().join("notcho.log")).unwrap();
    // Checked at most once a second, so this line still goes to the deleted file.
    log(&logger, Level::Info, None, "unseen");
    assert!(!dir.path().join("notcho.log").exists());
    a_second_later(&clock);
    log(&logger, Level::Info, None, "second");
    assert_eq!(
        read(&dir.path().join("notcho.log")),
        "1970-01-01T00:00:01.000Z INFO  core second\n"
    );
    // The next check is a second after that one.
    fs::remove_file(dir.path().join("notcho.log")).unwrap();
    clock.advance(Duration::from_millis(999));
    log(&logger, Level::Info, None, "unseen too");
    assert!(!dir.path().join("notcho.log").exists());
}

#[test]
fn a_moved_file_keeps_what_it_had_and_a_new_one_takes_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    log(&logger, Level::Info, None, "first");
    fs::rename(dir.path().join("notcho.log"), dir.path().join("moved.log")).unwrap();
    a_second_later(&clock);
    log(&logger, Level::Info, None, "second");
    assert!(read(&dir.path().join("moved.log")).ends_with("first\n"));
    assert!(read(&dir.path().join("notcho.log")).ends_with("second\n"));
}

#[test]
fn a_deleted_folder_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("logs");
    let clock = clock(0);
    let logger = FileLogger::new(&folder, Level::Debug, clock.clone());
    log(&logger, Level::Info, None, "first");
    fs::remove_dir_all(&folder).unwrap();
    a_second_later(&clock);
    log(&logger, Level::Info, None, "second");
    assert!(read(&folder.join("notcho.log")).ends_with("core second\n"));
}

#[test]
fn a_file_that_couldnt_be_opened_is_tried_again_a_second_later() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, "").unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(blocked.join("logs"), Level::Debug, clock.clone());
    log(&logger, Level::Info, None, "dropped");
    fs::remove_file(&blocked).unwrap();
    log(&logger, Level::Info, None, "dropped too");
    assert!(!blocked.exists());
    a_second_later(&clock);
    log(&logger, Level::Info, None, "kept");
    assert_eq!(
        read(&blocked.join("logs").join("notcho.log")),
        "1970-01-01T00:00:01.000Z INFO  core kept\n"
    );
}

#[test]
fn a_reopened_file_counts_what_it_holds_towards_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    // 40-byte lines, two to a file.
    let logger = FileLogger::with_max_bytes(dir.path(), Level::Debug, clock.clone(), 80);
    log(&logger, Level::Info, None, "100");
    fs::remove_file(dir.path().join("notcho.log")).unwrap();
    a_second_later(&clock);
    log(&logger, Level::Info, None, "101");
    log(&logger, Level::Info, None, "102");
    log(&logger, Level::Info, None, "103");
    assert!(
        read(&dir.path().join("notcho.1.log"))
            .ends_with("101\n1970-01-01T00:00:01.000Z INFO  core 102\n")
    );
    assert!(read(&dir.path().join("notcho.log")).ends_with("103\n"));
}

// Elsewhere only a missing file is noticed: std has no stable file identity on Windows.
#[cfg(unix)]
#[test]
fn a_file_put_in_its_place_is_appended_to() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    log(&logger, Level::Info, None, "first");
    fs::rename(dir.path().join("notcho.log"), dir.path().join("moved.log")).unwrap();
    fs::write(dir.path().join("notcho.log"), "other\n").unwrap();
    a_second_later(&clock);
    log(&logger, Level::Info, None, "second");
    assert!(read(&dir.path().join("moved.log")).ends_with("first\n"));
    assert_eq!(
        read(&dir.path().join("notcho.log")),
        "other\n1970-01-01T00:00:01.000Z INFO  core second\n"
    );
}

#[test]
fn a_notice_about_a_plugin_is_never_dropped_by_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Info, clock(0));
    // 1,024-byte lines fill the budget to the byte, so not even a short line would fit.
    for _ in 0..64 {
        log(&logger, Level::Info, Some("a"), &"x".repeat(990));
    }
    logger.notice(&Record {
        level: Level::Error,
        plugin: Some("a"),
        message: "crashed",
        fields: &[],
    });
    logger.notice(&Record {
        level: Level::Debug,
        plugin: Some("a"),
        message: "below the minimum",
        fields: &[],
    });
    let text = read(&dir.path().join("notcho.log"));
    assert_eq!(lines_of(&text, "a"), 65);
    assert_eq!(
        text.lines().last().unwrap(),
        "1970-01-01T00:00:00.000Z ERROR a crashed"
    );
}

#[test]
fn dropping_the_logger_writes_the_summaries_still_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let logger = FileLogger::new(dir.path(), Level::Debug, clock(0));
    kb(&logger, 200);
    log(&logger, Level::Info, Some("b"), "quiet");
    drop(logger);
    let text = read(&dir.path().join("notcho.log"));
    let tail: Vec<&str> = text.lines().skip(KB_LINES_KEPT).collect();
    assert_eq!(
        tail,
        [
            "1970-01-01T00:00:00.000Z INFO  b quiet",
            "1970-01-01T00:00:00.000Z WARN  a wrote 137 lines too many to the log; dropped",
        ]
    );
}

#[test]
fn flushing_writes_the_summaries_still_waiting_once_and_logging_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let clock = clock(0);
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    kb(&logger, 200);
    logger.flush();
    logger.flush();
    log(&logger, Level::Info, None, "after");
    // The flushed minute is over for the plugin: its next line starts a fresh budget.
    kb(&logger, 1);
    drop(logger);
    let text = read(&dir.path().join("notcho.log"));
    let tail: Vec<&str> = text.lines().skip(KB_LINES_KEPT).take(2).collect();
    assert_eq!(
        tail,
        [
            "1970-01-01T00:00:00.000Z WARN  a wrote 137 lines too many to the log; dropped",
            "1970-01-01T00:00:00.000Z INFO  core after",
        ]
    );
    assert_eq!(lines_of(&text, "a"), KB_LINES_KEPT + 2);
}

/// A clock that counts reads of the wall time, which formatting a line takes.
struct Counting(VirtualClock, AtomicUsize);

impl Clock for Counting {
    fn monotonic(&self) -> Duration {
        self.0.monotonic()
    }

    fn wall(&self) -> SystemTime {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.wall()
    }
}

#[test]
fn a_plugin_past_its_budget_has_its_lines_counted_without_formatting_them() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(Counting(VirtualClock::new(UNIX_EPOCH), AtomicUsize::new(0)));
    let logger = FileLogger::new(dir.path(), Level::Debug, clock.clone());
    let formatted = || clock.1.load(Ordering::SeqCst);
    let a = Some("com.example.a");
    // 1,024-byte lines, then one that leaves 46 bytes: the shortest line of this plugin.
    for _ in 0..63 {
        log(&logger, Level::Info, a, &"x".repeat(978));
    }
    log(&logger, Level::Info, a, &"x".repeat(932));
    let before = formatted();
    log(&logger, Level::Info, a, "");
    assert_eq!(
        formatted(),
        before + 1,
        "a line that may still fit is formatted"
    );
    log(&logger, Level::Info, a, "");
    log(&logger, Level::Info, a, &"x".repeat(978));
    assert_eq!(formatted(), before + 1, "a spent budget's lines are not");
    let text = read(&dir.path().join("notcho.log"));
    assert_eq!(text.len() as u64, PLUGIN_BUDGET);
    assert_eq!(
        text.lines().last().unwrap(),
        "1970-01-01T00:00:00.000Z INFO  com.example.a "
    );
    clock.0.advance(Duration::from_secs(60));
    // The minute is over at 60 s exactly: the plugin writes again.
    log(&logger, Level::Info, a, "again");
    let text = read(&dir.path().join("notcho.log"));
    let tail: Vec<&str> = text.lines().skip(65).collect();
    assert_eq!(
        tail,
        [
            "1970-01-01T00:01:00.000Z WARN  com.example.a wrote 2 lines too many to the log; dropped",
            "1970-01-01T00:01:00.000Z INFO  com.example.a again",
        ]
    );
    // 51 bytes, then 1,024-byte lines and one that leaves 30: less than the shortest line.
    for _ in 0..63 {
        log(&logger, Level::Info, a, &"x".repeat(978));
    }
    log(&logger, Level::Info, a, &"x".repeat(897));
    let before = formatted();
    log(&logger, Level::Info, a, "");
    assert_eq!(
        formatted(),
        before,
        "nor a line shorter than any it could write"
    );
}
