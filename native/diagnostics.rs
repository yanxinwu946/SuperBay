//! Small file logger for a GUI-subsystem binary where stderr is invisible.
//!
//! Logs live beside the rest of the app data, rotate once at startup, and never
//! change behaviour: a failure to open the log is ignored.

use std::{
    fmt::Display,
    fs::{self, File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

static LOG: OnceLock<Mutex<File>> = OnceLock::new();
static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn init() {
    let path = log_path();
    if let Some(path) = &path {
        rotate(path);
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = LOG.set(Mutex::new(file));
        }
    }
    install_panic_hook();
}

pub fn info(message: impl Display) {
    write("INFO", &message.to_string());
}

pub fn warn(message: impl Display) {
    write("WARN", &message.to_string());
}

pub fn error(message: impl Display) {
    write("ERROR", &message.to_string());
}

pub fn path() -> Option<&'static PathBuf> {
    log_path().as_ref()
}

fn log_path() -> &'static Option<PathBuf> {
    LOG_PATH.get_or_init(|| {
        let root = crate::storage::data_root().ok()?;
        let logs = root.join("logs");
        fs::create_dir_all(&logs).ok()?;
        Some(logs.join("superbay.log"))
    })
}

fn rotate(path: &PathBuf) {
    let too_large = fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES);
    if !too_large {
        return;
    }
    let backup = path.with_extension("log.1");
    let _ = fs::remove_file(&backup);
    let _ = fs::rename(path, &backup);
}

fn write(level: &str, message: &str) {
    let Some(path) = log_path() else {
        return;
    };
    // One record per line keeps the log easy to scan and cheap to append.
    let message = message.replace(['\r', '\n'], " ");
    let line = format!(
        "{} - {level} - {message}\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f")
    );
    if let Some(log) = LOG.get() {
        let mut log = log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = log.write_all(line.as_bytes());
        let _ = log.flush();
        return;
    }
    let _ = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()));
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|location| format!("{}:{}", location.file(), location.line()))
            .unwrap_or_else(|| "未知位置".to_owned());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|payload| (*payload).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知错误".to_owned());
        write("ERROR", &format!("panic at {location} · {payload}"));
        write(
            "ERROR",
            &format!(
                "panic backtrace\n{}",
                std::backtrace::Backtrace::force_capture()
            ),
        );
        previous(info);
        // A GUI-subsystem process has no console; make the failure visible.
        if std::thread::current()
            .name()
            .is_none_or(|name| name == "main")
        {
            let hint = path()
                .map(|path| format!("\n\n日志：{}", path.display()))
                .unwrap_or_default();
            crate::view::report_startup_error(&format!(
                "SuperBay 遇到未处理的错误，已停止响应。{hint}\n\n{payload}"
            ));
        }
    }));
}
