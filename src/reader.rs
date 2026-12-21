//! The simplified view: one page's article in a document of Lurt's own.
//!
//! It is a page on its own address (`lurt-reader.localhost`), not the site with a
//! stylesheet laid over it: the original document is gone by the time it shows, so its
//! scripts, its styles, its layout work and its pictures in memory go with it. What is
//! kept is text and pictures by address. Articles only: a page with no article has
//! nothing to put in the template, and is told so.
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

#[cfg(test)]
mod tests {
    use super::*;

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
