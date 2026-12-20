//! The start page's background picture.
//!
//! Three sources: none, Bing's daily photo, or a picture of your own — an image address, an
//! image API that answers with JSON naming a picture, or a file on this PC. Everything is
//! resolved here in Rust and handed to the UI as a plain URL or a `data:` URL, so the page
//! never has to deal with cross-origin rules.

use std::{fs, path::Path, time::Duration};

use base64::Engine as _;
use serde_json::Value;

/// Pictures bigger than this are refused: they would cost more memory than they are worth.
const MAX_FILE: u64 = 24 * 1024 * 1024;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(12))).build().into()
}

/// What the start page should paint, for the current settings. Nothing is written to disk:
/// Lurt keeps the answer for the session, which is all a tab needs.
pub fn picture(mode: &str, own: &str) -> Option<String> {
    match mode {
        "bing" => bing(),
        "url" => own_picture(own),
        _ => None,
    }
}

/// Bing's picture of the day, downloaded and handed over as a `data:` URL. Downloading it
/// rather than passing the link on means a new tab paints it from memory instead of waiting
/// for the network every time.
fn bing() -> Option<String> {
    let url = bing_url()?;
    let bytes = download(&url)?;
    as_data_url(&bytes, mime_of(&url))
}

/// The picture's address from Bing's index.
fn bing_url() -> Option<String> {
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
    Some(if url.starts_with("http") { url.to_string() } else { format!("https://www.bing.com{url}") })
}

fn download(url: &str) -> Option<Vec<u8>> {
    let bytes = agent().get(url).call().ok()?.body_mut().with_config().limit(MAX_FILE as usize).read_to_vec().ok()?;
    // A truncated or HTML answer is not a picture: JPEG, PNG, WebP or GIF have their own start.
    let head = bytes.get(..4)?;
    let ok = head.starts_with(&[0xFF, 0xD8])
        || head.starts_with(&[0x89, b'P', b'N', b'G'])
        || head.starts_with(b"RIFF")
        || head.starts_with(b"GIF8");
    if ok { Some(bytes) } else { None }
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
    as_data_url(&bytes, mime_of(own))
}

/// The picture type, from the end of a path or a link.
fn mime_of(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    let low = low.split(['?', '#']).next().unwrap_or(low.as_str());
    if low.ends_with(".png") {
        "image/png"
    } else if low.ends_with(".gif") {
        "image/gif"
    } else if low.ends_with(".webp") {
        "image/webp"
    } else if low.ends_with(".avif") {
        "image/avif"
    } else if low.ends_with(".bmp") {
        "image/bmp"
    } else {
        "image/jpeg"
    }
}

fn as_data_url(bytes: &[u8], mime: &str) -> Option<String> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_FILE {
        return None;
    }
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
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
