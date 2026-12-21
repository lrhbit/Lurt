//! Small helpers: turning address-bar input into a URL, host extraction.

pub fn search_url(engine: &str, q: &str) -> String {
    let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
    let template = match engine {
        "duckduckgo" => "https://duckduckgo.com/?q=%s",
        "bing" => "https://www.bing.com/search?q=%s",
        "brave" => "https://search.brave.com/search?q=%s",
        "startpage" => "https://www.startpage.com/do/search?q=%s",
        "ecosia" => "https://www.ecosia.org/search?q=%s",
        custom if custom.contains("%s") && custom.starts_with("http") => custom,
        _ => "https://www.google.com/search?q=%s",
    };
    template.replace("%s", &enc)
}

/// A Windows path to a file (`C:\dir\file.pdf`, `\\server\share\x.png`, optionally in
/// quotes as Explorer's "Copy as path" gives it) as a `file:///` URL.
pub fn local_file_url(input: &str) -> Option<String> {
    let s = input.trim().trim_matches('"').trim();
    let b = s.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    let unc = s.starts_with(r"\\");
    if !drive && !unc {
        return None;
    }
    url::Url::from_file_path(s.replace('/', r"\")).ok().map(|u| u.to_string())
}

/// The web address saved in a shortcut file (`.url` from Windows, `.webloc` from a
/// Mac), given the file's `file:` URL. Only http and https addresses are followed.
fn shortcut_target(file: &str) -> Option<String> {
    use std::io::Read;
    let path = url::Url::parse(file).ok()?.to_file_path().ok()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext != "url" && ext != "webloc" {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_end(&mut bytes).ok()?;
    let found = if ext == "url" { url_file(&bytes) } else { webloc_file(&bytes) }?;
    let parsed = url::Url::parse(found.trim()).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.to_string())
}

/// `URL=` in the `[InternetShortcut]` section.
fn url_file(bytes: &[u8]) -> Option<String> {
    let text = if let Some(wide) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&wide.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_string()
    };
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[InternetShortcut]");
        } else if let Some((key, value)) = line.split_once('=').filter(|_| inside) {
            if key.trim().eq_ignore_ascii_case("URL") {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// The `URL` string of a property list, in either of its two forms: XML or binary.
fn webloc_file(bytes: &[u8]) -> Option<String> {
    if !bytes.starts_with(b"bplist00") {
        let text = String::from_utf8_lossy(bytes);
        let after = &text[text.find("<key>URL</key>")?..];
        let value = &after[after.find("<string>")? + "<string>".len()..];
        let value = &value[..value.find("</string>")?];
        return Some(value.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"));
    }
    // Binary: an ASCII string is a 0x5n marker (n = length, 15 meaning that the length
    // follows as a one or two byte integer) and then its characters.
    let at = bytes.windows(4).position(|w| w.eq_ignore_ascii_case(b"http"))?;
    let before = |n: usize| at.checked_sub(n).map(|i| bytes[i]);
    let len = if before(3) == Some(0x5F) && before(2) == Some(0x10) {
        usize::from(before(1)?)
    } else if before(4) == Some(0x5F) && before(3) == Some(0x11) {
        usize::from(u16::from_be_bytes([before(2)?, before(1)?]))
    } else {
        usize::from(before(1).filter(|m| m & 0xF0 == 0x50)? & 0x0F)
    };
    String::from_utf8(bytes.get(at..at + len)?.to_vec()).ok()
}

/// Decide whether what the user typed is an address or a search.
pub fn resolve_input(input: &str, engine: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return String::new();
    }
    // Local files: images, PDFs and HTML open right in the browser, and web
    // shortcut files open the address saved in them.
    if let Some(u) = local_file_url(s) {
        return shortcut_target(&u).unwrap_or(u);
    }
    let lower = s.to_ascii_lowercase();
    for scheme in ["http://", "https://", "file://", "about:", "edge://", "view-source:", "data:"] {
        if lower.starts_with(scheme) {
            return s.to_string();
        }
    }
    if s.contains(char::is_whitespace) {
        return search_url(engine, s);
    }
    // localhost, IPs and host:port go over plain http.
    let host = lower.split(['/', '?', '#']).next().unwrap_or("");
    let bare = host.split(':').next().unwrap_or("");
    let is_ip = bare.split('.').count() == 4 && bare.split('.').all(|p| p.parse::<u8>().is_ok());
    if bare == "localhost" || is_ip {
        return format!("http://{s}");
    }
    // something.tld (tld = 2+ letters) is treated as a domain.
    if let Some((name, tld)) = bare.rsplit_once('.') {
        if !name.is_empty()
            && tld.len() >= 2
            && tld.chars().all(|c| c.is_ascii_alphabetic())
            && bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return format!("https://{s}");
        }
    }
    search_url(engine, s)
}

/// Download a small image (a favicon) as a `data:` URL, or None.
pub fn fetch_image(url: &str) -> Option<String> {
    use base64::Engine;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(5))).build().into();
    // Some sites (behind Cloudflare and the like) refuse requests that don't look like a browser.
    let mut r = agent
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .header("Accept", "image/avif,image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5")
        .call()
        .ok()?;
    let mime = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let mime = match mime.as_str() {
        m if m.starts_with("image/") => mime.clone(),
        "" | "application/octet-stream" => "image/x-icon".to_string(),
        _ => return None,
    };
    let bytes = r.body_mut().with_config().limit(512 * 1024).read_to_vec().ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// The icon a site's homepage declares (`<link rel="icon" href=...>`), as an absolute URL.
pub fn find_icon(host: &str) -> Option<String> {
    let base = url::Url::parse(&format!("https://{host}/")).ok()?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(6))).build().into();
    let mut r = agent
        .get(base.as_str())
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .call()
        .ok()?;
    let html = r.body_mut().with_config().limit(1024 * 1024).read_to_string().ok()?;
    let lower = html.to_ascii_lowercase();
    let attr = |tag: &str, name: &str| -> Option<String> {
        let t = tag.to_ascii_lowercase();
        let i = t.find(&format!("{name}="))? + name.len() + 1;
        let rest = &tag[i..];
        let (q, rest) = match rest.chars().next()? {
            c @ ('"' | '\'') => (c, &rest[1..]),
            _ => (' ', rest),
        };
        let end = rest.find(|c: char| c == q || (q == ' ' && c == '>')).unwrap_or(rest.len());
        Some(rest[..end].replace("&amp;", "&"))
    };
    // Best first: a plain icon, then a shortcut icon, then the apple-touch one.
    let mut found: Vec<(u8, String)> = Vec::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<link") {
        let start = at + i;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        let tag = &html[start..end];
        at = end;
        let Some(rel) = attr(tag, "rel").map(|r| r.to_ascii_lowercase()) else { continue };
        let rank = match rel.as_str() {
            "icon" => 0,
            r if r.contains("icon") && !r.contains("mask") => if r.contains("apple") { 2 } else { 1 },
            _ => continue,
        };
        if let Some(href) = attr(tag, "href").filter(|h| !h.is_empty() && !h.starts_with("data:")) {
            found.push((rank, href));
        }
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().find_map(|(_, h)| base.join(&h).ok()).map(|u| u.to_string())
}

pub fn host_of(u: &str) -> String {
    url::Url::parse(u)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_default()
}

/// Pages that should not land in history.
pub fn is_internal(u: &str) -> bool {
    u.is_empty()
        || u.starts_with("about:")
        || u.starts_with("data:")
        || u.starts_with("edge:")
        // The simplified view's own address: not a place you visited.
        || crate::reader::is_own(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_files() {
        let dir = std::env::temp_dir().join(format!("lurt-shortcuts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            resolve_input(path.to_str().unwrap(), "google")
        };
        let ini = b"[{000214A0}]\r\nURL=https://no.example/\r\n[InternetShortcut]\r\nURL=https://a.example/?x=1&y=2\r\n";
        assert_eq!(open("my site.url", ini), "https://a.example/?x=1&y=2");
        let xml = b"<plist><dict><key>URL</key>\n<string>https://b.example/?x=1&amp;y=2</string></dict></plist>";
        assert_eq!(open("b.webloc", xml), "https://b.example/?x=1&y=2");
        // Binary property lists: a short string, and one with its length spelled out.
        let short = b"bplist00\xd1\x01\x02SURL\x5ehttps://c.test\x08";
        assert_eq!(open("c.webloc", short), "https://c.test/");
        let long = b"bplist00\xd1\x01\x02SURL\x5f\x10\x18https://d.example/a/page\x08\x0b";
        assert_eq!(open("d.webloc", long), "https://d.example/a/page");
        // Anything but a web address is left alone: the file itself is shown.
        assert!(open("e.url", b"[InternetShortcut]\nURL=file:///C:/Windows/win.ini\n").ends_with("/e.url"));
        assert!(open("f.webloc", b"bplist00").ends_with("/f.webloc"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn input_resolution() {
        assert_eq!(resolve_input("github.com", "google"), "https://github.com");
        assert_eq!(resolve_input("localhost:3000", "google"), "http://localhost:3000");
        assert_eq!(resolve_input("192.168.1.1", "google"), "http://192.168.1.1");
        assert_eq!(
            resolve_input("rust lang", "google"),
            "https://www.google.com/search?q=rust+lang"
        );
        assert_eq!(resolve_input("hello", "duckduckgo"), "https://duckduckgo.com/?q=hello");
        assert_eq!(resolve_input("https://a.b/c d", "google"), "https://a.b/c d");
        assert_eq!(resolve_input("v1.2", "google"), "https://www.google.com/search?q=v1.2");
        assert_eq!(resolve_input(r"C:\Users\me\My Docs\a.pdf", "google"), "file:///C:/Users/me/My%20Docs/a.pdf");
        assert_eq!(resolve_input(r#""D:\pics\cat.png""#, "google"), "file:///D:/pics/cat.png");
        assert_eq!(resolve_input("C:/site/index.html", "google"), "file:///C:/site/index.html");
        assert_eq!(resolve_input(r"\\nas\share\x.jpg", "google"), "file://nas/share/x.jpg");
        assert_eq!(resolve_input("file:///C:/a.html", "google"), "file:///C:/a.html");
    }
}
