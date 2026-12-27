//! Write logs to an attached console and optionally to bluekvm.log in the platform state directory.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::Mutex;

use log::{Level, LevelFilter, Log, Metadata, Record};

const LOG_BYTES: u64 = 5_000_000;

struct Logger {
    file: Option<Mutex<File>>,
}

/// Local date and time with millisecond precision.
#[cfg(windows)]
pub fn local_time() -> ((i32, i32, i32, u32), String) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (
        (t.wHour as i32, t.wMinute as i32, t.wSecond as i32, t.wMilliseconds as u32),
        format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay),
    )
}

/// Local date and time with millisecond precision.
#[cfg(target_os = "linux")]
pub fn local_time() -> ((i32, i32, i32, u32), String) {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::clock_gettime(libc::CLOCK_REALTIME, &mut ts);
        libc::localtime_r(&ts.tv_sec, &mut tm);
    }
    (
        (tm.tm_hour, tm.tm_min, tm.tm_sec, (ts.tv_nsec / 1_000_000) as u32),
        format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday),
    )
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level() && metadata.target().starts_with("bluekvm")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let ((h, m, s, ms), _) = local_time();
        let target = record.target().replace("::", ".");
        let line = format!("{h:02}:{m:02}:{s:02}.{ms:03} {target}: {}\n", record.args());
        let _ = std::io::stderr().write_all(line.as_bytes());
        if let Some(file) = &self.file
            && let Ok(mut f) = file.lock()
        {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

/// Initialize logging with optional file output.
pub fn init(verbose: bool, to_file: bool) {
    let file = to_file.then(open_file).flatten().map(Mutex::new);
    let _ = log::set_boxed_logger(Box::new(Logger { file }));
    set_verbose(verbose);
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("?");
        log::error!("panic in thread {name}: {info}\n{}", std::backtrace::Backtrace::force_capture());
    }));
}

pub fn set_verbose(verbose: bool) {
    log::set_max_level(if verbose { LevelFilter::Debug } else { LevelFilter::Info });
}

pub fn is_verbose() -> bool {
    log::max_level() >= Level::Debug
}

/// Read only the tail of the log for a diagnostic report.
pub fn tail(lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    const END: u64 = 256 * 1024;
    let Ok(mut file) = File::open(crate::config::log_path()) else { return String::new() };
    let start = file.metadata().map_or(0, |m| m.len().saturating_sub(END));
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    // Discard the incomplete first line when reading from the middle of the file.
    let text = if start > 0 { text.split_once('\n').map_or("", |(_, rest)| rest) } else { &text };
    let all: Vec<&str> = text.lines().collect();
    let mut tail = all[all.len().saturating_sub(lines)..].join("\n");
    tail.push('\n');
    tail
}

fn open_file() -> Option<File> {
    let path = crate::config::log_path();
    std::fs::create_dir_all(path.parent()?).ok()?;
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("1.log"));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}
