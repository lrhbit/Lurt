//! Ruffle: an unpacked WebView2 extension that emulates Flash, extracted to the
//! profile's `extensions` folder and side-loaded through WebView2's profile.
//!
//! WebView2 has no Flash plugin, so old `<embed>`/`<object>` SWF elements draw
//! the "unsupported plugin" placeholder. Ruffle is a WASM-based Flash emulator:
//! its core ships as an unpacked extension, which the browser injects into pages
//! before the site's own scripts run. The extension replaces the old Flash
//! embeds with its own player and renders the SWF on canvas/WebGL.

use std::fs;
use std::path::{Path, PathBuf};

const JS: &str = include_str!("../assets/ruffle/ruffle.js");
const WASM: &[u8] = include_bytes!("../assets/ruffle/ruffle_web_bg.wasm");
// Vanilla module: used when the runtime lacks the WASM extensions the standard
// build needs. Ruffle switches to it on its own; we ship it too.
const WASM_MVP: &[u8] = include_bytes!("../assets/ruffle/ruffle_web-wasm_mvp_bg.wasm");
const MANIFEST: &str = include_str!("../assets/ruffle/ext/manifest.json");
const LOADER: &str = include_str!("../assets/ruffle/ext/loader.js");
const SITE_4399: &str = include_str!("../assets/ruffle/ext/site4399.js");

/// Extension layout version. Bump it whenever the bundled core or scripts change
/// so an extracted copy from an older build is refreshed on the next launch.
const STAMP: &str = "ruffle-1.8.3";

/// Folder that holds one unpacked extension per subfolder (`extensions/ruffle`).
pub fn ext_parent(data_dir: &Path) -> PathBuf {
    data_dir.join("extensions")
}

/// Extract the bundled extension to `<data>/extensions/ruffle`. Runs once at
/// startup, before any webview is built. Returns the parent folder the builder
/// side-loads extensions from, or `None` if the files could not be written.
pub fn extract(data_dir: &Path) -> Option<PathBuf> {
    let parent = ext_parent(data_dir);
    let ext = parent.join("ruffle");
    let stamp = ext.join("stamp");
    if fs::read_to_string(&stamp).ok().as_deref() == Some(STAMP) {
        return Some(parent);
    }

    let dist = ext.join("dist");
    if fs::create_dir_all(&dist).is_err() {
        return None;
    }

    let files: Vec<(PathBuf, &[u8])> = vec![
        (ext.join("manifest.json"), MANIFEST.as_bytes()),
        (ext.join("loader.js"), LOADER.as_bytes()),
        (ext.join("site4399.js"), SITE_4399.as_bytes()),
        (dist.join("ruffle.js"), JS.as_bytes()),
        (dist.join("ruffle_web_bg.wasm"), WASM),
        (dist.join("ruffle_web-wasm_mvp_bg.wasm"), WASM_MVP),
    ];
    for (path, body) in &files {
        if fs::write(path, body).is_err() {
            return None;
        }
    }
    let _ = fs::write(stamp, STAMP);
    Some(parent)
}
