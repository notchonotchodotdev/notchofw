//! The rotating log file (spec §14.1): every record at or above a level, one line each, in
//! `notcho.log`, moved aside to `notcho.1.log` … `notcho.<KEPT>.log` when the next line would
//! take it past its size. A host writes it alongside the system log, so a folder that can't be
//! written only loses the file: nothing panics and the system log still has every line.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Level, Logger, Record};
use crate::clock::Clock;
use crate::sandbox::cut;

/// The size a file is rotated at, unless a line alone is larger.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// How many rotated files are kept besides the current one; older ones are overwritten.
pub const KEPT: usize = 2;

pub struct FileLogger {
    folder: PathBuf,
    min: Level,
    clock: Arc<dyn Clock>,
    max_bytes: u64,
    /// The open file and its size, or `None` once it can't be opened.
    file: Mutex<Option<(File, u64)>>,
}

impl FileLogger {
    /// Logs to `folder`, created as needed, appending to the file a previous run left.
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>, min: Level, clock: Arc<dyn Clock>) -> Self {
        Self::with_max_bytes(folder, min, clock, MAX_FILE_BYTES)
    }

    #[must_use]
    pub fn with_max_bytes(
        folder: impl Into<PathBuf>,
        min: Level,
        clock: Arc<dyn Clock>,
        max_bytes: u64,
    ) -> Self {
        let folder = folder.into();
        let file = Mutex::new(open(&folder));
        Self {
            folder,
            min,
            clock,
            max_bytes,
            file,
        }
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// `notcho.log`, then each rotated file one older; an error (a file not there yet) is skipped.
    fn rotate(&self) {
        for n in (0..KEPT).rev() {
            let _ = fs::rename(path(&self.folder, n), path(&self.folder, n + 1));
        }
    }
}

fn path(folder: &Path, n: usize) -> PathBuf {
    folder.join(if n == 0 {
        "notcho.log".to_owned()
    } else {
        format!("notcho.{n}.log")
    })
}

fn open(folder: &Path) -> Option<(File, u64)> {
    fs::create_dir_all(folder).ok()?;
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path(folder, 0)).ok()?;
    let size = file.metadata().ok()?.len();
    Some((file, size))
}

impl Logger for FileLogger {
    fn log(&self, r: &Record<'_>) {
        if r.level < self.min {
            return;
        }
        let line = line(self.clock.wall(), r);
        let len = line.len() as u64;
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if file
            .as_ref()
            .is_some_and(|&(_, size)| size > 0 && size + len > self.max_bytes)
        {
            // Closed first: Windows can't rename an open file.
            *file = None;
            self.rotate();
            *file = open(&self.folder);
        }
        if let Some((file, size)) = file.as_mut() {
            // A line the disk refuses is lost from the file only; the system log has it.
            let _ = file.write_all(line.as_bytes());
            *size += len;
        }
    }
}

/// `<UTC time> <LEVEL> <plugin id or core> <message>`, the message cut as plugins' text is and
/// its line breaks escaped, so one record is one line and a message can't forge another.
fn line(wall: SystemTime, r: &Record<'_>) -> String {
    let mut message = r.message.to_owned();
    for (key, value) in r.fields {
        message.push_str(&format!(" {key}={value}"));
    }
    let message = cut(&message)
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    let level = match r.level {
        Level::Debug => "DEBUG",
        Level::Info => "INFO ",
        Level::Warn => "WARN ",
        Level::Error => "ERROR",
    };
    let source = r.plugin.unwrap_or("core");
    format!("{} {level} {source} {message}\n", timestamp(wall))
}

/// RFC 3339 in UTC to the millisecond; a clock set before 1970 reads as 1970.
fn timestamp(wall: SystemTime) -> String {
    let since = wall.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (year, month, day) = civil(secs / 86_400);
    let time = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        time / 3600,
        time / 60 % 60,
        time % 60,
        since.subsec_millis()
    )
}

/// The date `days` after 1970-01-01, by Howard Hinnant's `civil_from_days`.
const fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as u64;
    (year, month, day)
}
