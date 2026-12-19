//! Opening things: a file with its own program, and a folder in Rust Explorer
//! (`rust-explorer`, the file manager from WinRust) when it's installed, in Windows
//! Explorer otherwise.

use std::{env, path::{Path, PathBuf}, process::Command};

use windows::{Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL, core::PCWSTR};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Open a file (or anything else) with whatever Windows has registered for it.
pub fn open_file(path: &str) -> bool {
    let f = wide(path);
    unsafe {
        let h = windows::Win32::UI::Shell::ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(f.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        h.0 as usize > 32
    }
}

/// Where WinRust puts its file manager, in the order worth trying.
fn find_rust_explorer() -> Option<PathBuf> {
    // Where WinRust's installer puts it.
    let usual = PathBuf::from(r"C:\Program Files\rust-explorer\rust-explorer.exe");
    if usual.is_file() {
        return Some(usual);
    }
    let mut dirs = Vec::new();
    for var in ["LOCALAPPDATA", "PROGRAMFILES", "ProgramFiles"] {
        if let Ok(base) = env::var(var) {
            let base = PathBuf::from(base);
            dirs.push(base.join("Programs").join("WinRust"));
            dirs.push(base.join("WinRust"));
            dirs.push(base.join("Programs").join("rust-explorer"));
            dirs.push(base.join("rust-explorer"));
        }
    }
    for d in dirs {
        for name in ["rust-explorer.exe", "Rust Explorer.exe", "rust_explorer.exe"] {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    // Last: somewhere on PATH.
    if let Ok(path) = env::var("PATH") {
        for dir in env::split_paths(&path) {
            let p = dir.join("rust-explorer.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// The program to open folders with, if it isn't Windows Explorer.
fn chooser(setting: &str, exe: &str) -> Option<PathBuf> {
    match setting {
        "system" => None,
        "custom" => {
            let p = PathBuf::from(exe.trim().trim_matches('"'));
            p.is_file().then_some(p)
        }
        _ => find_rust_explorer(),
    }
}

/// Open `path` in the chosen file manager; Explorer only as the fallback.
pub fn open_folder(setting: &str, exe: &str, path: &Path) {
    match chooser(setting, exe) {
        Some(app) => {
            if Command::new(&app).arg(path).spawn().is_err() {
                let _ = Command::new("explorer").arg(path).spawn();
            }
        }
        None => {
            let _ = Command::new("explorer").arg(path).spawn();
        }
    }
}

/// Show a file in its folder.
pub fn show_in_folder(setting: &str, exe: &str, file: &Path) {
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    open_folder(setting, exe, &dir);
}
