//! User scripts: Tampermonkey/ ScriptCat-style `*.user.js` files in `mods/scripts`,
//! run on the pages their `@match` and `@include` lines name.
//!
//! There is no extension sandbox to hide behind, so a script is run inside a
//! wrapper function whose parameters are exactly the names it asked `@grant` for.
//! That is what a manager's sandbox amounts to: the script sees `GM_setValue` and
//! nothing it did not ask for, and two scripts on one page cannot see each other's
//! storage. Its values are kept in `mods/scripts/values.json`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use base64::Engine as _;
use serde_json::{Value, json};

/// One script file, and everything its metadata block said.
pub struct Script {
    /// The file name without `.user.js`: the script's id everywhere.
    pub id: String,
    /// Where its values live: `@storageName`, or the id.
    pub storage: String,
    pub name: String,
    pub namespace: String,
    pub version: String,
    pub desc: String,
    pub author: String,
    pub icon: String,
    pub homepage: String,
    /// `@match` lines: match patterns, `scheme://host/path`.
    pub matches: Vec<String>,
    /// `@include` lines: globs, which may be a bare host.
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    /// "start" | "end" | "idle"
    pub run_at: String,
    /// `@run-at document-body`: start, but not before there is a body.
    pub body_wait: bool,
    /// Libraries to have loaded before the script runs, cached in `.requires`.
    pub requires: Vec<String>,
    /// `@require-css`: stylesheets, injected as a style element.
    pub requires_css: Vec<String>,
    /// `@resource NAME URL`, fetched into the same cache.
    pub resources: Vec<(String, String)>,
    /// What `@grant` asked for, in the manager's own spelling.
    pub grant: Vec<String>,
    /// `@grant none`: the script wants the page and no API at all.
    pub grant_none: bool,
    /// `@connect` hosts: where the script says it will talk to.
    pub connect: Vec<String>,
    /// Set by `@noframes`: the script wants the top page only.
    pub noframes: bool,
    /// The metadata block as written, which `GM_info.scriptMetaStr` hands back.
    pub meta_str: String,
    pub code: String,
}

/// One script, parsed from its source: what an install just wrote.
pub fn one(id: &str, src: &str) -> Script {
    parse(id, src)
}

/// Read the metadata block. A file without one still loads, and runs nowhere.
fn parse(id: &str, src: &str) -> Script {
    let mut sc = Script {
        id: id.to_string(),
        storage: id.to_string(),
        name: id.to_string(),
        namespace: String::new(),
        version: String::new(),
        desc: String::new(),
        author: String::new(),
        icon: String::new(),
        homepage: String::new(),
        matches: Vec::new(),
        includes: Vec::new(),
        excludes: Vec::new(),
        run_at: "end".to_string(),
        body_wait: false,
        requires: Vec::new(),
        requires_css: Vec::new(),
        resources: Vec::new(),
        grant: Vec::new(),
        grant_none: false,
        connect: Vec::new(),
        noframes: false,
        meta_str: String::new(),
        code: src.to_string(),
    };
    let mut block: Vec<&str> = Vec::new();
    let mut inside = false;
    for (n, line) in src.lines().enumerate() {
        let l = line.trim();
        if !inside {
            if l.starts_with("// ==UserScript==") {
                inside = true;
                block.push(l);
            } else if n > 60 {
                break;
            }
            continue;
        }
        if l.starts_with("// ==/UserScript==") {
            block.push(l);
            break;
        }
        block.push(l);
        let Some(rest) = l.strip_prefix("//") else { continue };
        let rest = rest.trim().trim_end_matches(';').trim_end();
        if rest.is_empty() {
            continue;
        }
        // `@noframes` stands alone on its line, so there is no value to split off.
        let (key, value) = match rest.split_once(char::is_whitespace) {
            Some((k, v)) => (k, v.trim()),
            None => (rest, ""),
        };
        let k = key.to_ascii_lowercase();
        match k.as_str() {
            // The first @name wins: the rest are per-language variants.
            "@name" if sc.name == id && !value.is_empty() => sc.name = value.to_string(),
            "@version" if !value.is_empty() => sc.version = value.to_string(),
            "@namespace" if !value.is_empty() => sc.namespace = value.to_string(),
            "@description" if sc.desc.is_empty() && !value.is_empty() => sc.desc = value.to_string(),
            "@author" if sc.author.is_empty() && !value.is_empty() => sc.author = value.to_string(),
            "@icon" | "@iconurl" | "@defaulticon" if sc.icon.is_empty() && !value.is_empty() => {
                sc.icon = value.to_string()
            }
            "@homepage" | "@homepageurl" | "@website" if sc.homepage.is_empty() && !value.is_empty() => {
                sc.homepage = value.to_string()
            }
            "@match" if !value.is_empty() => sc.matches.push(value.to_string()),
            "@include" if !value.is_empty() => sc.includes.push(value.to_string()),
            "@exclude" | "@exclude-match" if !value.is_empty() => sc.excludes.push(value.to_string()),
            "@require" if !value.is_empty() => sc.requires.push(strip_hash(value).to_string()),
            "@require-css" if !value.is_empty() => sc.requires_css.push(strip_hash(value).to_string()),
            "@resource" => {
                if let Some((name, url)) = value.split_once(char::is_whitespace) {
                    let url = strip_hash(url.trim());
                    if !name.trim().is_empty() && !url.is_empty() {
                        sc.resources.push((name.trim().to_string(), url.to_string()));
                    }
                }
            }
            "@run-at" => {
                sc.run_at = match value {
                    "document-start" => "start",
                    "document-body" => {
                        sc.body_wait = true;
                        "start"
                    }
                    "document-idle" => "idle",
                    _ => "end",
                }
                .to_string()
            }
            "@grant" => {
                if value.eq_ignore_ascii_case("none") {
                    sc.grant_none = true;
                } else if !value.is_empty() {
                    sc.grant.push(value.to_string());
                }
            }
            "@connect" if !value.is_empty() => sc.connect.push(value.to_string()),
            "@storagename" if !value.is_empty() => sc.storage = value.to_string(),
            "@noframes" => sc.noframes = true,
            _ => {}
        }
    }
    sc.meta_str = block.join("\n");
    sc
}

/// A `@require` / `@resource` line may carry `#md5-…,sha256-…` to check the file
/// against. The cache is keyed by the URL, so the whole URL is the key.
fn strip_hash(u: &str) -> &str {
    match u.split_once('#') {
        Some((head, frag)) => {
            let f = frag.to_ascii_lowercase();
            let check = ["md5-", "sha1-", "sha256-", "sha384-", "sha512-"]
                .iter()
                .any(|p| f.starts_with(p));
            if check { head } else { u }
        }
        None => u,
    }
}

/// Every script in the folder, by file name.
pub fn load(dir: &Path) -> Vec<Script> {
    let mut out: Vec<Script> = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else { return out };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    paths.sort();
    for p in paths {
        let Some(file) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if !file.ends_with(".user.js") {
            continue;
        }
        let Ok(src) = fs::read_to_string(&p) else { continue };
        if src.len() > 4 * 1024 * 1024 {
            continue;
        }
        let id = file.trim_end_matches(".user.js");
        out.push(parse(id, &src));
    }
    out
}

/// Whether an address (or a download's file name) is a user script rather than a page.
pub fn looks_like_script(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    path.ends_with(".user.js")
}

/// Install a script file under `dir`, returning the file name used.
pub fn install(dir: &Path, name: &str, source: &str) -> Result<String, String> {
    let _ = fs::create_dir_all(dir);
    let stem = name.trim_end_matches(".user.js").trim_end_matches(".js").trim();
    let stem = if stem.is_empty() { "script" } else { stem };
    // Keep it a plain file name: metadata names can be anything.
    let safe: String = stem
        .chars()
        .map(|c| if c.is_control() || "<>:/\\|?*".contains(c) { '-' } else { c })
        .take(80)
        .collect();
    let file = format!("{}.user.js", safe.trim());
    if source.len() > 4 * 1024 * 1024 {
        return Err("That script is too big".into());
    }
    if !source.contains("==UserScript==") {
        return Err("That file has no ==UserScript== block".into());
    }
    fs::write(dir.join(&file), source).map_err(|e| format!("Couldn't save the script: {e}"))?;
    Ok(file)
}

/// A script id that can only ever name a file inside the folder.
fn clean_id(id: &str) -> Option<String> {
    let id = id.trim().trim_end_matches(".user.js");
    let ok = !id.is_empty()
        && id.len() <= 100
        && !id.starts_with('.')
        && !id.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !id.chars().any(char::is_control);
    ok.then(|| id.to_string())
}

/// The text of a script, for the editor.
pub fn source(dir: &Path, id: &str) -> Result<String, String> {
    let id = clean_id(id).ok_or("That is not a script name")?;
    let p = dir.join(format!("{id}.user.js"));
    fs::read_to_string(&p).map_err(|e| format!("Couldn't read {id}: {e}"))
}

/// Write an edited script back, and hand back what it now says.
pub fn save(dir: &Path, id: &str, src: &str) -> Result<Script, String> {
    let id = clean_id(id).ok_or("That is not a script name")?;
    if src.len() > 4 * 1024 * 1024 {
        return Err("That script is too big".into());
    }
    if !src.contains("==UserScript==") {
        return Err("It has no ==UserScript== block, so it was not saved".into());
    }
    let _ = fs::create_dir_all(dir);
    let p = dir.join(format!("{id}.user.js"));
    // Keep the version that worked, then check the new one landed whole: a long
    // file that arrives cut short would leave a script that parses and does nothing.
    let bak = dir.join(format!("{id}.user.js.bak"));
    if p.exists() {
        let _ = fs::copy(&p, &bak);
    }
    fs::write(&p, src).map_err(|e| format!("Couldn't save {id}: {e}"))?;
    match fs::read_to_string(&p) {
        Ok(back) if back == src => Ok(one(&id, src)),
        _ => {
            let _ = fs::copy(&bak, &p);
            Err("The file would not read back as written, so nothing was saved".into())
        }
    }
}

/// A new, empty script, named so it does not land on an existing one.
pub fn create(dir: &Path) -> Result<(String, String), String> {
    let _ = fs::create_dir_all(dir);
    let tpl = "// ==UserScript==\n\
// @name        My script\n\
// @namespace   https://lurt.local/\n\
// @version     1.0\n\
// @description What it does\n\
// @match       *://*/*\n\
// @run-at      document-idle\n\
// @grant       GM_getValue\n\
// @grant       GM_setValue\n\
// @grant       GM_xmlhttpRequest\n\
// @connect     *\n\
// ==/UserScript==\n\
\n\
(function () {\n\
    'use strict';\n\
    \n\
})();\n";
    for n in 1..500 {
        let id = if n == 1 { "my-script".to_string() } else { format!("my-script-{n}") };
        let p = dir.join(format!("{id}.user.js"));
        if p.exists() {
            continue;
        }
        fs::write(&p, tpl).map_err(|e| format!("Couldn't create a script: {e}"))?;
        return Ok((id, tpl.to_string()));
    }
    Err("Too many my-script files".into())
}

/// Delete a script file. Its cached libraries stay: another script may want them.
pub fn remove(dir: &Path, id: &str) -> Result<(), String> {
    let id = clean_id(id).ok_or("That is not a script name")?;
    fs::remove_file(dir.join(format!("{id}.user.js"))).map_err(|e| format!("Couldn't delete {id}: {e}"))
}

/// A stable name for a URL, so the cache survives restarts and edits.
fn key_of(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    format!("{h:016x}")
}

fn cache_dir(dir: &Path) -> PathBuf {
    dir.join(".requires")
}

fn ext_of(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    if path.ends_with(".css") {
        ".css"
    } else if path.ends_with(".json") {
        ".json"
    } else {
        ".js"
    }
}

/// The type a `@resource` is worth announcing as, for `GM_getResourceURL`.
fn mime_of(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    let ext = path.rsplit('.').next().unwrap_or("");
    match ext {
        "css" => "text/css",
        "json" => "application/json",
        "txt" => "text/plain",
        "html" | "htm" => "text/html",
        "xml" => "text/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "js" => "text/javascript",
        _ => "application/octet-stream",
    }
}

/// Where a `@require` / `@resource` URL is kept once fetched.
fn cache_path(dir: &Path, url: &str) -> PathBuf {
    cache_dir(dir).join(format!("{}{}", key_of(url), ext_of(url)))
}

/// Fetch every library the scripts ask for that isn't cached yet. Meant for a
/// background thread: nothing here may block a page.
pub fn prefetch(dir: &Path) {
    let scripts = load(dir);
    let mut wanted: Vec<String> = Vec::new();
    for sc in &scripts {
        wanted.extend(sc.requires.iter().cloned());
        wanted.extend(sc.requires_css.iter().cloned());
        wanted.extend(sc.resources.iter().map(|(_, u)| u.clone()));
    }
    wanted.sort();
    wanted.dedup();
    let missing: Vec<String> = wanted.into_iter().filter(|u| !cache_path(dir, u).exists()).collect();
    if missing.is_empty() {
        return;
    }
    let _ = fs::create_dir_all(cache_dir(dir));
    let a: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(25)))
        .build()
        .into();
    for url in missing {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            continue;
        }
        let Ok(mut r) = a.get(&url).call() else { continue };
        let Ok(bytes) = r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_vec() else {
            continue;
        };
        let _ = fs::write(cache_path(dir, &url), bytes);
    }
}

/// `*` and `?`, the way a match pattern uses them.
fn glob(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// `host[:port][/path]` in, the host and path out.
fn split_host(s: &str) -> (&str, &str) {
    match s.find('/') {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, "/"),
    }
}

fn split_port(h: &str) -> (&str, Option<&str>) {
    match h.rfind(':') {
        Some(i) if i + 1 < h.len() && h[i + 1..].chars().all(|c| c.is_ascii_digit() || c == '*') => {
            (&h[..i], Some(&h[i + 1..]))
        }
        _ => (h, None),
    }
}

/// `*.example.com` is the domain and everything under it; `*` is any host;
/// `*.cn` is a whole top-level domain, the way ScriptCat reads it.
fn host_hits(pat: &str, host: &str) -> bool {
    let pat = pat.trim().to_ascii_lowercase();
    let host = host.trim().to_ascii_lowercase();
    if pat == "*" || pat.is_empty() {
        return true;
    }
    // `scriptcat.tld` is ScriptCat's way of saying "any top-level domain".
    if let Some(stem) = pat.strip_suffix(".tld") {
        return glob(&format!("{stem}.*"), &host);
    }
    if let Some(suf) = pat.strip_prefix("*.") {
        if suf.is_empty() {
            return true;
        }
        return host == suf || host.ends_with(&format!(".{suf}"));
    }
    if pat.contains('*') || pat.contains('?') {
        return glob(&pat, &host);
    }
    host == pat
}

/// One `@match` line against a full URL.
fn match_hits(pat: &str, url: &str) -> bool {
    let Some((scheme, tail)) = pat.split_once("://") else { return false };
    let Some((uscheme, rest)) = url.split_once("://") else { return false };
    let scheme = scheme.trim().to_ascii_lowercase();
    let uscheme = uscheme.trim().to_ascii_lowercase();
    let ok = if scheme == "*" {
        uscheme == "http" || uscheme == "https"
    } else if let Some(stem) = scheme.strip_suffix('*') {
        uscheme.starts_with(stem)
    } else {
        scheme == uscheme
    };
    if !ok {
        return false;
    }
    let rest = rest.split('#').next().unwrap_or(rest);
    let (ph, pp) = split_host(tail);
    let (uh, up) = split_host(rest);
    let (phost, pport) = split_port(ph);
    let (uhost, uport) = split_port(uh.split('@').next_back().unwrap_or(uh));
    if let Some(port) = pport {
        if port != "*" && Some(port) != uport {
            return false;
        }
    }
    if !host_hits(phost, uhost) {
        return false;
    }
    let pp = if pp.is_empty() { "/*" } else { pp };
    glob(pp, up)
}

/// One `@include` / `@exclude` line: a glob over the whole URL, or a bare host.
fn include_hits(pat: &str, url: &str) -> bool {
    let p = pat.trim();
    // `/…/` is a regular expression to a manager. There is no engine here, so it is
    // read as a glob, which lands on the same pages far more often than not.
    let p = if p.len() > 2 && p.starts_with('/') && p.ends_with('/') { &p[1..p.len() - 1] } else { p };
    if p.contains("://") || p.starts_with('*') || p.starts_with('?') {
        return glob(p, url) || glob(p, url.split('#').next().unwrap_or(url));
    }
    if p.contains('/') {
        return glob(p, url);
    }
    let Some((_, rest)) = url.split_once("://") else { return false };
    let (host, _) = split_host(rest);
    host_hits(p, host.split('@').next_back().unwrap_or(host))
}

/// Either reading of one line: a script may put a glob in `@match` or a pattern in
/// `@include`, and both managers cope with that.
fn pattern_hits(pat: &str, url: &str) -> bool {
    match_hits(pat, url) || include_hits(pat, url)
}

/// Whether a script belongs on this page: some `@match`/`@include` says yes, and no
/// `@exclude` says no.
pub fn runs(sc: &Script, url: &str) -> bool {
    if sc.excludes.iter().any(|p| pattern_hits(p, url)) {
        return false;
    }
    if sc.matches.iter().any(|p| pattern_hits(p, url)) {
        return true;
    }
    sc.includes.iter().any(|p| pattern_hits(p, url))
}

// ---- values ----------------------------------------------------------------------

static VALUES: Mutex<()> = Mutex::new(());

fn values_path(dir: &Path) -> PathBuf {
    dir.join("values.json")
}

/// Every script's saved values: `{ "<storage>": { "key": value } }`.
pub fn read_values(dir: &Path) -> Value {
    fs::read_to_string(values_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_values(dir: &Path, all: &Value) {
    if let Ok(text) = serde_json::to_string_pretty(all) {
        let _ = fs::write(values_path(dir), text);
    }
}

pub fn set_value(dir: &Path, id: &str, key: &str, value: Value) {
    let _guard = VALUES.lock();
    let mut all = read_values(dir);
    all[id][key] = value;
    write_values(dir, &all);
}

pub fn del_value(dir: &Path, id: &str, key: &str) {
    let _guard = VALUES.lock();
    let mut all = read_values(dir);
    if let Some(vals) = all.get_mut(id).and_then(Value::as_object_mut) {
        vals.remove(key);
    }
    write_values(dir, &all);
}

// ---- injection -------------------------------------------------------------------

/// Every name a manager can hand a script. The wrapper a script runs in takes the
/// ones it granted as parameters, so a name it did not grant simply is not there.
const ALL_APIS: &[&str] = &[
    "GM_addElement",
    "GM_addStyle",
    "GM_addValueChangeListener",
    "GM_closeNotification",
    "GM_cookie",
    "GM_deleteValue",
    "GM_deleteValues",
    "GM_download",
    "GM_getResourceText",
    "GM_getResourceURL",
    "GM_getTab",
    "GM_getTabs",
    "GM_getValue",
    "GM_getValues",
    "GM_listValues",
    "GM_log",
    "GM_notification",
    "GM_openInTab",
    "GM_registerMenuCommand",
    "GM_removeValueChangeListener",
    "GM_saveTab",
    "GM_setClipboard",
    "GM_setValue",
    "GM_setValues",
    "GM_unregisterMenuCommand",
    "GM_updateNotification",
    "GM_xmlhttpRequest",
];

/// The wrapper's parameter list for one script: `GM_info`, `GM` and `unsafeWindow`
/// always, then whatever `@grant` asked for. A script that grants nothing at all
/// gets everything, which is what Tampermonkey does for old scripts that predate
/// `@grant`; `@grant none` gets nothing, which is what it asks for.
fn params(sc: &Script) -> Vec<String> {
    if sc.grant_none {
        return Vec::new();
    }
    let mut out: Vec<String> = vec!["GM_info".to_string(), "GM".to_string(), "unsafeWindow".to_string()];
    let names: Vec<String> = if sc.grant.is_empty() {
        ALL_APIS.iter().map(|s| (*s).to_string()).collect()
    } else {
        sc.grant
            .iter()
            .filter_map(|g| {
                let g = g.trim();
                let n = if let Some(rest) = g.strip_prefix("GM.") {
                    format!("GM_{rest}")
                } else if g.starts_with("GM_") {
                    g.to_string()
                } else {
                    return None;
                };
                ALL_APIS.contains(&n.as_str()).then_some(n)
            })
            .collect()
    };
    for n in names {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// The bridge, with this page's values, metadata and resources folded in.
fn bridge(dir: &Path, stack: &[Script]) -> String {
    let mut res = serde_json::Map::new();
    let mut meta = serde_json::Map::new();
    let mut values = serde_json::Map::new();
    let saved = read_values(dir);
    for sc in stack {
        let mut one = serde_json::Map::new();
        // Enough for a stylesheet and a couple of icons; a script asking for more
        // than this is not something a page should carry around.
        let mut budget: usize = 2 * 1024 * 1024;
        for (name, url) in &sc.resources {
            let Ok(bytes) = fs::read(cache_path(dir, url)) else { continue };
            if bytes.len() > budget {
                continue;
            }
            budget -= bytes.len();
            let mut m = serde_json::Map::new();
            match String::from_utf8(bytes.clone()) {
                // Text goes in as text: a page reads it with `GM_getResourceText`
                // and an image needs the bytes, so those go in as base64.
                Ok(text) if !text.contains('\u{0}') => {
                    m.insert("text".to_string(), Value::String(text));
                }
                _ => {
                    m.insert(
                        "b64".to_string(),
                        Value::String(base64::engine::general_purpose::STANDARD.encode(&bytes)),
                    );
                }
            }
            m.insert("mime".to_string(), Value::String(mime_of(url).to_string()));
            one.insert(name.clone(), Value::Object(m));
        }
        if !one.is_empty() {
            res.insert(sc.id.clone(), Value::Object(one));
        }
        // A script reads its own name, version and matches from GM_info, and some of
        // them refuse to start without a version.
        let mut m = serde_json::Map::new();
        m.insert("name".to_string(), json!(sc.name));
        m.insert("namespace".to_string(), json!(sc.namespace));
        m.insert("version".to_string(), json!(sc.version));
        m.insert("desc".to_string(), json!(sc.desc));
        m.insert("author".to_string(), json!(sc.author));
        m.insert("icon".to_string(), json!(sc.icon));
        m.insert("homepage".to_string(), json!(sc.homepage));
        m.insert("storage".to_string(), json!(sc.storage));
        m.insert(
            "runAt".to_string(),
            json!(match sc.run_at.as_str() {
                "start" => "document-start",
                "idle" => "document-idle",
                _ => "document-end",
            }),
        );
        m.insert("matches".to_string(), json!(sc.matches));
        m.insert("includes".to_string(), json!(sc.includes));
        m.insert("excludes".to_string(), json!(sc.excludes));
        m.insert("grant".to_string(), json!(sc.grant));
        m.insert("requires".to_string(), json!(sc.requires));
        m.insert(
            "resources".to_string(),
            json!(sc.resources.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()),
        );
        m.insert("metaStr".to_string(), json!(sc.meta_str));
        meta.insert(sc.id.clone(), Value::Object(m));
        // Only the values a script on this page can reach.
        let v = saved.get(&sc.storage).cloned().unwrap_or_else(|| json!({}));
        values.insert(sc.storage.clone(), v);
    }
    // The three blobs go in from the last one in the file backwards, so no value a
    // script saved can ever be mistaken for one of the placeholders.
    let js = include_str!("gm.js");
    let js = js.replacen("__LURT_RES_JSON__", &Value::Object(res).to_string(), 1);
    let js = js.replacen("__LURT_META_JSON__", &Value::Object(meta).to_string(), 1);
    js.replacen("__LURT_VALUES_JSON__", &Value::Object(values).to_string(), 1)
}

/// The scripts to run at `at` ("start" | "end" | "idle") on `url`, each wrapped so
/// one broken script cannot stop the rest. Empty when there are none.
pub fn injection(dir: &Path, off: &[String], url: &str, at: &str) -> String {
    let stack: Vec<Script> = load(dir)
        .into_iter()
        .filter(|s| s.run_at == at && !off.iter().any(|o| o == &s.id) && runs(s, url))
        .collect();
    if stack.is_empty() {
        return String::new();
    }
    // AddScriptToExecuteOnDocumentCreated runs before the parser has made a single
    // node, which is earlier than a manager's document-start: <html> may not exist
    // yet, and a script that touches document.body there dies on its first line.
    // Wait for the root, then run.
    let mut js = String::from("(()=>{\nconst __lurtRun=()=>{\n");
    js.push_str(&bridge(dir, &stack));
    js.push('\n');
    for sc in &stack {
        let idl = json!(sc.id).to_string();
        // `@require-css`: a stylesheet, not a library.
        for css in &sc.requires_css {
            if let Ok(text) = fs::read_to_string(cache_path(dir, css)) {
                js.push_str("try{const __c=document.createElement('style');__c.textContent=");
                js.push_str(&json!(text).to_string());
                js.push_str(";(document.head||document.documentElement).appendChild(__c);}catch(e){}\n");
            }
        }
        let mut libs = String::new();
        let mut missing: Vec<String> = Vec::new();
        for u in &sc.requires {
            match fs::read_to_string(cache_path(dir, u)) {
                Ok(text) => {
                    libs.push_str(&text);
                    libs.push('\n');
                }
                Err(_) => missing.push(u.clone()),
            }
        }
        // A missing library is worth saying out loud, but not worth stopping for:
        // most scripts only need it on a path they may never take.
        if !missing.is_empty() {
            js.push_str("console.warn(");
            js.push_str(&json!(format!("[lurt script {}] a @require library is missing: {}", sc.id, missing.join(", "))).to_string());
            js.push_str(");\n");
        }
        let ps = params(sc);
        // The wrapper: the granted names come in as parameters, so the script sees
        // only what it asked for, and its `var`s stay its own.
        let mut call = String::new();
        if ps.is_empty() {
            call.push_str("(function(){\n");
        } else {
            call.push_str("(function(");
            call.push_str(&ps.join(","));
            call.push_str("){\n");
        }
        call.push_str(&libs);
        call.push_str(&sc.code);
        call.push_str("\n}).call(window");
        for p in &ps {
            call.push_str(",__g[");
            call.push_str(&json!(p).to_string());
            call.push(']');
        }
        call.push_str(");\n");
        let run = if sc.body_wait {
            // `@run-at document-body`: the script wants a body, not just a root.
            let mut s = String::from("const __b=()=>{\n");
            s.push_str(&call);
            s.push_str("};\nif(document.body){__b();}else{const __mo=new MutationObserver(()=>{if(document.body){__mo.disconnect();__b();}});__mo.observe(document.documentElement,{childList:true,subtree:true});}\n");
            s
        } else {
            call
        };
        js.push_str("try{if(!window.__lurtRan)window.__lurtRan={};\nif(!window.__lurtRan[");
        js.push_str(&idl);
        js.push_str("]){window.__lurtRan[");
        js.push_str(&idl);
        js.push_str("]=1;\n");
        // `@noframes` is ours to honour: the initialisation script reaches every frame.
        if sc.noframes {
            js.push_str("if(window.top===window.self){\n");
        }
        if !sc.grant_none {
            js.push_str("const __g=window.__lurtGm.api(");
            js.push_str(&idl);
            js.push_str(");\n");
        }
        js.push_str(&run);
        if sc.noframes {
            js.push_str("}\n");
        }
        js.push_str("}\n}catch(e){window.__lurtGm.fail(");
        js.push_str(&idl);
        js.push_str(",e)}\n");
    }
    js.push_str("\n};\nif(document.documentElement){__lurtRun();return;}\n");
    js.push_str("let __n=0;const __w=setInterval(()=>{if(document.documentElement||++__n>2000){clearInterval(__w);__lurtRun();}},0);\n");
    js.push_str("})();");
    js
}

/// What an install prompt shows about a script file: its block, not its code.
pub fn meta(id: &str, src: &str) -> Value {
    let sc = parse(id, src);
    json!({
        "id": sc.id,
        "name": sc.name,
        "version": sc.version,
        "desc": sc.desc,
        "author": sc.author,
        "runAt": sc.run_at,
        "matches": sc.matches,
        "includes": sc.includes,
        "excludes": sc.excludes,
        "requires": sc.requires,
        "resources": sc.resources.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
        "grant": sc.grant,
        "connect": sc.connect,
        "bytes": sc.code.len(),
    })
}

/// What Settings lists: one row per script, with whether it is on.
pub fn listing(dir: &Path, off: &[String]) -> Vec<Value> {
    load(dir)
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "version": s.version,
                "desc": s.desc,
                "author": s.author,
                "runAt": s.run_at,
                "matches": s.matches.iter().take(4).cloned().collect::<Vec<_>>(),
                "on": !off.iter().any(|o| o == &s.id),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_what_tampermonkey_would() {
        assert!(match_hits("https://example.com/*", "https://example.com/a/b?c=1"));
        assert!(match_hits("*://*.example.com/*", "https://www.example.com/x"));
        assert!(match_hits("*://*.example.com/*", "https://example.com/x"));
        assert!(!match_hits("*://*.example.com/*", "https://notexample.com/x"));
        assert!(!match_hits("https://example.com/*", "http://example.com/x"));
        assert!(match_hits("https://example.com/path/*", "https://example.com/path/deep"));
        assert!(!match_hits("https://example.com/path/*", "https://example.com/other"));
        assert!(match_hits("http*://scriptcat.org/*", "https://scriptcat.org/doc/x"));
        assert!(match_hits("http*://scriptcat.tld/doc/*", "https://scriptcat.net.cn/doc/a"));
        assert!(include_hits("example.com", "https://example.com/x"));
        assert!(include_hits("https://*.example.com/*", "https://a.example.com/x"));
        assert!(include_hits("*://*/*foo*", "https://x.test/a/foo/b"));
    }

    #[test]
    fn reads_a_metadata_block() {
        let src = "// ==UserScript==\n\
// @name   Test\n\
// @version 1.2\n\
// @match *://*/*\n\
// @run-at document-start\n\
// ==/UserScript==\nconsole.log(1)\n";
        let s = parse("t", src);
        assert_eq!(s.name, "Test");
        assert_eq!(s.version, "1.2");
        assert_eq!(s.run_at, "start");
        assert!(runs(&s, "https://anything.test/"));
        assert!(!s.noframes);
        assert!(s.meta_str.starts_with("// ==UserScript=="));
    }

    #[test]
    fn keeps_the_grants_and_the_storage_name() {
        let src = "// ==UserScript==\n\
// @name G\n\
// @match *://*/*\n\
// @grant GM.getValue\n\
// @grant GM_xmlhttpRequest\n\
// @grant unsafeWindow\n\
// @storageName shared\n\
// @require https://cdn.test/lib.js#md5-abcd\n\
// @require-css https://cdn.test/lib.css\n\
// @resource icon https://cdn.test/i.png\n\
// ==/UserScript==\nvoid 0;\n";
        let s = parse("g", src);
        assert_eq!(s.storage, "shared");
        assert_eq!(s.requires, vec!["https://cdn.test/lib.js".to_string()]);
        assert_eq!(s.requires_css, vec!["https://cdn.test/lib.css".to_string()]);
        assert_eq!(s.resources[0].0, "icon");
        let ps = params(&s);
        assert!(ps.contains(&"GM_getValue".to_string()));
        assert!(ps.contains(&"GM_xmlhttpRequest".to_string()));
        assert!(!ps.contains(&"GM_cookie".to_string()));
    }

    #[test]
    fn grant_none_gets_no_api() {
        let src = "// ==UserScript==\n// @name N\n// @match *://*/*\n// @grant none\n// ==/UserScript==\nvoid 0;\n";
        assert!(params(&parse("n", src)).is_empty());
        let src = "// ==UserScript==\n// @name A\n// @match *://*/*\n// ==/UserScript==\nvoid 0;\n";
        assert!(params(&parse("a", src)).len() > 5);
    }

    #[test]
    fn noframes_is_kept_and_guarded() {
        let src = "// ==UserScript==\n// @name F\n// @match *://*/*\n// @noframes\n// @run-at document-start\n// ==/UserScript==\nvoid 0;\n";
        assert!(parse("f", src).noframes);
        let dir = std::env::temp_dir().join("lurt-noframes-test");
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("f.user.js"), src);
        let js = injection(&dir, &[], "https://x.test/", "start");
        assert!(js.contains("window.top===window.self"));
        assert!(js.contains("(function(GM_info,GM,unsafeWindow"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_top_level_return_still_compiles() {
        // The body sits inside a function, so `return` at the top of a script is
        // legal here, the way it is under a manager.
        let src = "// ==UserScript==\n// @name R\n// @match *://*/*\n// @run-at document-start\n// ==/UserScript==\nif (1) return;\n";
        let dir = std::env::temp_dir().join("lurt-return-test");
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("r.user.js"), src);
        let js = injection(&dir, &[], "https://x.test/", "start");
        assert!(js.contains("(function(GM_info,GM,unsafeWindow"));
        let _ = fs::remove_dir_all(&dir);
    }
}
