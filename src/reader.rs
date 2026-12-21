//! The simplified view: one page's article, or one of its videos, in a document of
//! Lurt's own.
//!
//! It is a page on its own address (`lurt-reader.localhost`), not the site with a
//! stylesheet laid over it: the original document is gone by the time it shows, so its
//! scripts, its styles, its layout work and its pictures in memory go with it. What is
//! kept is text, pictures by address, and - for a video - the site's own player in a frame.
//!
//! Each tab's page waits in memory under its tab id, never on disk.

use std::{borrow::Cow, cell::RefCell, collections::HashMap};

use wry::http::{Request, Response};

pub const SCHEME: &str = "lurt-reader";
/// The address every simplified page lives at.
const ORIGIN: &str = "https://lurt-reader.localhost";
/// The largest page kept for one tab.
const LIMIT: usize = 12 * 1024 * 1024;

const SHELL: &str = include_str!("reader_page.html");

type Reply = Response<Cow<'static, [u8]>>;

thread_local! {
    /// The finished page waiting under each tab id.
    static PAGES: RefCell<HashMap<u32, Vec<u8>>> = RefCell::new(HashMap::new());
}

/// The address that shows this tab's simplified page; `nonce` keeps the engine from
/// handing back a page it showed before.
pub fn url(tab: u32, nonce: u64) -> String {
    format!("{ORIGIN}/?t={tab}&n={nonce}")
}

/// Keep this tab's page. False when there is nothing to keep, or it is too big.
pub fn put(tab: u32, html: String) -> bool {
    let bytes = html.into_bytes();
    if bytes.is_empty() || bytes.len() > LIMIT {
        return false;
    }
    PAGES.with(|p| p.borrow_mut().insert(tab, bytes));
    true
}

pub fn forget(tab: u32) {
    PAGES.with(|p| p.borrow_mut().remove(&tab));
}

/// Answer a request from a tab's view: the page it built, or nothing.
pub fn serve(tab: u32, request: &Request<Vec<u8>>) -> Reply {
    let path = request.uri().path();
    if matches!(path, "/" | "") {
        if let Some(body) = PAGES.with(|p| p.borrow().get(&tab).cloned()) {
            return reply("text/html; charset=utf-8", body);
        }
    }
    reply("text/plain; charset=utf-8", b"Nothing here".to_vec())
}

fn reply(kind: &'static str, body: Vec<u8>) -> Reply {
    Response::builder()
        .status(200)
        .header("Content-Type", kind)
        .body(Cow::Owned(body))
        .unwrap_or_default()
}

/// Whether an address belongs to the simplified view.
pub fn is_own(address: &str) -> bool {
    address.starts_with(ORIGIN)
}

// ---- the page ---------------------------------------------------------------------

/// Everything one simplified page shows.
pub struct Doc<'a> {
    pub title: &'a str,
    pub site: &'a str,
    pub url: &'a str,
    /// The article as HTML, or a player. Already cleaned by the page's own script.
    pub body: &'a str,
    /// A line under the title: what was left behind, or where the player comes from.
    pub note: &'a str,
}

/// Put the pieces into the shell.
pub fn page(doc: &Doc<'_>) -> String {
    let title = if doc.title.trim().is_empty() { doc.site } else { doc.title };
    SHELL
        .replace("{{TITLE}}", &escape(title))
        .replace("{{SITE}}", &escape(doc.site))
        .replace("{{URL}}", &escape(doc.url))
        .replace("{{NOTE}}", &escape(doc.note))
        .replace("{{BODY}}", doc.body)
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

// ---- players ----------------------------------------------------------------------
//
// A page that feeds its player with media fragments (blob: addresses from Media Source
// Extensions) hands out no address that another document could open, so the only player
// that can be carried over is the site's own embeddable one.

/// The site's embeddable player for this page, if it has one.
pub fn player(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?.trim_start_matches("www.").to_ascii_lowercase();
    let path = u.path().to_string();
    let query = u.query().unwrap_or("");
    let param = |k: &str| {
        query.split('&').find_map(|p| {
            let (name, value) = p.split_once('=')?;
            (name == k && !value.is_empty()).then(|| value.to_string())
        })
    };
    let last = || path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();

    match host.as_str() {
        "youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            let id = param("v").or_else(|| path.strip_prefix("/shorts/").map(|s| s.trim_end_matches('/').to_string()))?;
            (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .then(|| format!("https://www.youtube.com/embed/{id}?rel=0"))
        }
        "youtu.be" => {
            let id = last();
            (id.len() == 11).then(|| format!("https://www.youtube.com/embed/{id}?rel=0"))
        }
        "bilibili.com" | "m.bilibili.com" => {
            let id = path.strip_prefix("/video/")?.trim_end_matches('/').to_string();
            id.starts_with("BV").then(|| format!("https://player.bilibili.com/player.html?bvid={id}&autoplay=0"))
        }
        "twitch.tv" | "m.twitch.tv" => {
            if let Some(id) = path.strip_prefix("/videos/") {
                let id = id.trim_end_matches('/');
                id.chars().all(|c| c.is_ascii_digit()).then(|| format!("https://player.twitch.tv/?video={id}&parent=lurt-reader.localhost"))
            } else {
                let channel = path.trim_start_matches('/').split('/').next().unwrap_or("");
                (!channel.is_empty() && channel != "directory")
                    .then(|| format!("https://player.twitch.tv/?channel={channel}&parent=lurt-reader.localhost"))
            }
        }
        "vimeo.com" => {
            let id: String = path.trim_start_matches('/').chars().take_while(char::is_ascii_digit).collect();
            (!id.is_empty()).then(|| format!("https://player.vimeo.com/video/{id}"))
        }
        // 腾讯视频: /x/cover/xxx/VID.html, /x/page/VID.html
        "v.qq.com" => {
            let id = last();
            let id = id.strip_suffix(".html").unwrap_or(id.as_str());
            (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
                .then(|| format!("https://v.qq.com/txp/iframe/player.html?vid={id}"))
        }
        // 优酷: /v_show/id_XXXX.html
        "youku.com" | "m.youku.com" => {
            let id = last();
            let id = id.strip_suffix(".html").unwrap_or(id.as_str());
            let id = id.strip_prefix("id_").unwrap_or(id);
            (!id.is_empty()).then(|| format!("https://player.youku.com/embed/{id}"))
        }
        _ => None,
    }
}

/// The markup for a player in the page.
pub fn frame(src: &str) -> String {
    format!(
        "<div class=\"frame\"><iframe src=\"{}\" allow=\"autoplay; fullscreen; encrypted-media; picture-in-picture\" \
         allowfullscreen referrerpolicy=\"no-referrer\"></iframe></div>",
        escape(src)
    )
}

/// The markup for a video the page serves by address.
pub fn video(src: &str) -> String {
    format!("<div class=\"frame\"><video src=\"{}\" controls preload=\"metadata\"></video></div>", escape(src))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players() {
        assert_eq!(
            player("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=3"),
            Some("https://www.youtube.com/embed/dQw4w9WgXcQ?rel=0".into())
        );
        assert_eq!(player("https://youtu.be/dQw4w9WgXcQ"), Some("https://www.youtube.com/embed/dQw4w9WgXcQ?rel=0".into()));
        assert_eq!(
            player("https://www.bilibili.com/video/BV1GJ411x7h7/?spm_id_from=333"),
            Some("https://player.bilibili.com/player.html?bvid=BV1GJ411x7h7&autoplay=0".into())
        );
        assert_eq!(player("https://vimeo.com/76979871"), Some("https://player.vimeo.com/video/76979871".into()));
        assert_eq!(player("https://example.com/watch?v=1"), None);
        assert_eq!(player("https://www.youtube.com/watch?v=short"), None);
    }

    #[test]
    fn escaping() {
        assert_eq!(escape("a<b&c\"d"), "a&lt;b&amp;c&quot;d");
    }

    #[test]
    fn our_own_address() {
        assert!(is_own("https://lurt-reader.localhost/?t=1&n=2"));
        assert!(!is_own("https://example.com/"));
    }
}
