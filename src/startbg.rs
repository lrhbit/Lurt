//! The start page's background picture.
//!
//! Three sources: none, Bing's daily photo, or a picture of your own — an image address, an
//! image API that answers with JSON naming a picture, or a file on this PC. Everything is
//! resolved here in Rust and handed to the UI as a plain URL or a `data:` URL, so the page
//! never has to deal with cross-origin rules.

use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::Engine as _;
use serde_json::{Value, json};

/// Pictures bigger than this are refused: they would cost more memory than they are worth.
const MAX_FILE: u64 = 24 * 1024 * 1024;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(12))).build().into()
}

/// What the start page should paint, for the current settings.
pub fn picture(mode: &str, own: &str, dir: &Path) -> Option<String> {
    match mode {
        "bing" => bing(dir),
        "url" => own_picture(own),
        _ => None,
    }
}

/// Bing's picture of the day, remembered per day so a new tab costs nothing.
fn bing(dir: &Path) -> Option<String> {
    let cache = dir.join("start-photo.json");
    let day = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() / 86_400;
    let saved = fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Some(v) = &saved {
        if v["day"].as_u64() == Some(day) {
            if let Some(url) = v["url"].as_str() {
                return Some(url.to_string());
            }
        }
    }
    let fetched = (|| {
        let text = agent()
            .get("https://www.bing.com/HPImageArchive.aspx?format=js&idx=0&n=1&mkt=zh-CN")
            .call()
            .ok()?
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        let url = v["images"][0]["url"].as_str()?;
        let full = if url.starts_with("http") { url.to_string() } else { format!("https://www.bing.com{url}") };
        let _ = fs::write(&cache, json!({ "day": day, "url": full }).to_string());
        Some(full)
    })();
    // The picture from yesterday beats a blank page when the request fails.
    fetched.or_else(|| saved.and_then(|v| v["url"].as_str().map(str::to_string)))
}

fn own_picture(own: &str) -> Option<String> {
    let own = own.trim();
    if own.is_empty() {
        return None;
    }
    if own.starts_with("http://") || own.starts_with("https://") {
        return Some(if names_a_picture(own) { own.to_string() } else { probe(own).unwrap_or_else(|| own.to_string()) });
    }
    // A file on this PC: `C:\pics\a.jpg`, `C:/pics/a.jpg` or `file:///C:/pics/a.jpg`.
    let path = own.strip_prefix("file:///").unwrap_or(own);
    let path = Path::new(path);
    let size = fs::metadata(path).ok()?.len();
    if size == 0 || size > MAX_FILE {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => "image/jpeg",
    };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)))
}

/// A link that already ends in a picture: hand it straight to the page.
fn names_a_picture(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif", ".bmp"].iter().any(|e| path.ends_with(e))
}

/// An image API answers with JSON naming a picture, not with the picture itself. Ask it once
/// and take the first picture address it mentions.
fn probe(url: &str) -> Option<String> {
    let text = agent()
        .get(url)
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_to_string()
        .ok()?;
    let low = text.to_ascii_lowercase();
    for (at, _) in low.match_indices("http") {
        let rest = &text[at..];
        let end = rest.find(['"', '\'', ' ', '\\', ')', ',', '}', '\n', '\r']).unwrap_or(rest.len());
        let candidate = &rest[..end];
        if names_a_picture(candidate) {
            return Some(candidate.replace("\\/", "/"));
        }
    }
    None
}
