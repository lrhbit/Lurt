//! User scripts: Tampermonkey-style `*.user.js` files in `mods/scripts`, run on the
//! pages their `@match` and `@include` lines name.
//!
//! There is no sandbox: a script shares the page's world, gets the `GM_*` functions on
//! `window`, and its values are kept in `mods/scripts/values.json`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use serde_json::{Value, json};

/// One script file.
pub struct Script {
    /// The file name without `.user.js`: the script's id everywhere.
    pub id: String,
    pub name: String,
    pub namespace: String,
    pub version: String,
    pub desc: String,
    pub matches: Vec<String>,
    pub excludes: Vec<String>,
    /// "start" | "end" | "idle"
    pub run_at: String,
    /// Libraries to have loaded before the script runs, cached in `.requires`.
    pub requires: Vec<String>,
    /// `@resource NAME URL`, fetched into the same cache.
    pub resources: Vec<(String, String)>,
    /// Set by `@noframes`: the script wants the top page only.
    pub noframes: bool,
    pub code: String,
}

/// One script, parsed from its source: what an install just wrote.
pub fn one(id: &str, src: &str) -> Script {
    parse(id, src)
}

/// Read the metadata block. A file without one still runs, on nothing.
fn parse(id: &str, src: &str) -> Script {
    let mut sc = Script {
        id: id.to_string(),
        name: id.to_string(),
        namespace: String::new(),
        version: String::new(),
        desc: String::new(),
        matches: Vec::new(),
        excludes: Vec::new(),
        run_at: "end".to_string(),
        requires: Vec::new(),
        resources: Vec::new(),
        noframes: false,
        code: src.to_string(),
    };
    for line in src.lines().take(300) {
        let l = line.trim();
        if l == "// ==/UserScript==" {
            break;
        }
        let Some(rest) = l.strip_prefix("//") else { continue };
        let rest = rest.trim_start();
        // `@noframes` stands alone on its line, so there is no value to split off.
        if rest.trim_end_matches(';').trim_end() == "@noframes" {
            sc.noframes = true;
            continue;
        }
        let Some((k, v)) = rest.split_once(char::is_whitespace) else { continue };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match k {
            // The first @name wins: the others are per-language.
            "@name" if sc.name == id => sc.name = v.to_string(),
            "@version" => sc.version = v.to_string(),
            "@namespace" => sc.namespace = v.to_string(),
            "@description" if sc.desc.is_empty() => sc.desc = v.to_string(),
            "@match" | "@include" => sc.matches.push(v.to_string()),
            "@require" => sc.requires.push(v.to_string()),
            "@resource" => {
                if let Some((name, url)) = v.split_once(char::is_whitespace) {
                    sc.resources.push((name.to_string(), url.trim().to_string()));
                }
            }
            "@exclude" | "@exclude-match" => sc.excludes.push(v.to_string()),
            "@run-at" => {
                sc.run_at = match v {
                    "document-start" => "start",
                    "document-idle" => "idle",
                    _ => "end",
                }
                .to_string()
            }
            _ => {}
        }
    }
    sc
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
// @version     1.0\n\
// @description What it does\n\
// @match       *://*/*\n\
// @run-at      document-idle\n\
// @grant       GM_getValue\n\
// @grant       GM_setValue\n\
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
        let Ok(text) = r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string() else { continue };
        let _ = fs::write(cache_path(dir, &url), text);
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

/// `*.example.com` is the domain and everything under it; `*` is any host.
fn host_hits(pat: &str, host: &str) -> bool {
    let pat = pat.trim().to_ascii_lowercase();
    let host = host.trim().to_ascii_lowercase();
    if pat == "*" {
        return true;
    }
    if let Some(suf) = pat.strip_prefix("*.") {
        return host == suf || host.ends_with(&format!(".{suf}"));
    }
    if pat.contains('*') || pat.contains('?') {
        return glob(&pat, &host);
    }
    host == pat
}

/// One `@match` line against a full URL. A line without `scheme://` is read as a host.
fn hits(pat: &str, url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let rest = rest.split('#').next().unwrap_or(rest);
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let host = host.split('@').next_back().unwrap_or(host);
    match pat.split_once("://") {
        Some((sch, tail)) => {
            if !(sch == "*" || sch.eq_ignore_ascii_case(scheme)) {
                return false;
            }
            let (ph, pp) = match tail.find('/') {
                Some(i) => (&tail[..i], &tail[i..]),
                None => (tail, "/"),
            };
            host_hits(ph, host) && glob(pp, path)
        }
        None => host_hits(pat, host),
    }
}

/// Whether a script belongs on this page: some `@match` says yes and no `@exclude` does.
pub fn runs(sc: &Script, url: &str) -> bool {
    if sc.excludes.iter().any(|p| hits(p, url)) {
        return false;
    }
    sc.matches.iter().any(|p| hits(p, url))
}

// ---- values ----------------------------------------------------------------------

static VALUES: Mutex<()> = Mutex::new(());

fn values_path(dir: &Path) -> PathBuf {
    dir.join("values.json")
}

/// Every script's saved values: `{ "<id>": { "key": value } }`.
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

/// The bridge, with this page's values folded in.
fn bridge(dir: &Path, stack: &[Script]) -> String {
    let mut res = serde_json::Map::new();
    let mut meta = serde_json::Map::new();
    for sc in stack {
        let mut one = serde_json::Map::new();
        for (name, url) in &sc.resources {
            if let Ok(text) = fs::read_to_string(cache_path(dir, url)) {
                if text.len() <= 512 * 1024 {
                    one.insert(name.clone(), Value::String(text));
                }
            }
        }
        if !one.is_empty() {
            res.insert(sc.id.clone(), Value::Object(one));
        }
        // A script reads its own name, version and matches from GM_info, and some of
        // them refuse to start without a version.
        let mut m = serde_json::Map::new();
        m.insert("name".into(), Value::String(sc.name.clone()));
        m.insert("namespace".into(), Value::String(sc.namespace.clone()));
        m.insert("version".into(), Value::String(sc.version.clone()));
        m.insert("desc".into(), Value::String(sc.desc.clone()));
        m.insert("matches".into(), json!(sc.matches));
        m.insert(
            "resources".into(),
            json!(sc.resources.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()),
        );
        meta.insert(sc.id.clone(), Value::Object(m));
    }
    include_str!("gm.js")
        .replace("__VALUES__", &read_values(dir).to_string())
        .replace("__RES__", &Value::Object(res).to_string())
        .replace("__META__", &Value::Object(meta).to_string())
}

/// The scripts to run at `at` ("start" | "end" | "idle") on `url`, wrapped so one
/// broken script cannot stop the rest. Empty when there are none.
pub fn injection(dir: &Path, off: &[String], url: &str, at: &str) -> String {
    let stack: Vec<Script> = load(dir)
        .into_iter()
        .filter(|s| s.run_at == at && !off.iter().any(|o| o == &s.id) && runs(s, url))
        .collect();
    if stack.is_empty() {
        return String::new();
    }
    // AddScriptToExecuteOnDocumentCreated runs before the parser has made a single
    // node, which is earlier than a manager's document-start: <html> may not exist yet,
    // and a script that touches document.body there dies on its first line. Wait for the
    // root, then run.
    let mut js = String::from("(()=>{\nconst __lurtRun=()=>{\n");
    js.push_str(&bridge(dir, &stack));
    js.push('\n');
    for sc in &stack {
        let mut libs = String::new();
        let mut complete = true;
        for url in &sc.requires {
            match fs::read_to_string(cache_path(dir, url)) {
                Ok(text) => {
                    libs.push_str(&text);
                    libs.push('\n');
                }
                Err(_) => complete = false,
            }
        }
        // A missing library is worth saying out loud, but not worth stopping for: most
        // scripts only need it on a path they may never take.
        if !complete {
            js.push_str(&format!(
                "console.warn('[lurt script {}] a @require library is missing');\n",
                json!(sc.id)
            ));
        }
        // `@noframes` is ours to honour: the initialisation script reaches every frame.
        let (open, close) = if sc.noframes { ("if(window.top===window.self){", "}") } else { ("", "") };
        // Once per document, however many times the injection is asked for: the same
        // script reaches a page both from its start-up preload and from a later pass.
        js.push_str(&format!(
            "try{{if(!window.__lurtRan)window.__lurtRan={{}};\nif(!window.__lurtRan[{id}]){{window.__lurtRan[{id}]=1;{open}window.__lurtGm.api({id});\n{libs}\n{code}\n{close}}}\n}}catch(e){{window.__lurtGm.fail({id},e)}}\n",
            id = json!(sc.id),
            open = open,
            close = close,
            libs = libs,
            code = sc.code
        ));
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
        "runAt": sc.run_at,
        "matches": sc.matches,
        "excludes": sc.excludes,
        "requires": sc.requires,
        "resources": sc.resources.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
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
        assert!(hits("https://example.com/*", "https://example.com/a/b?c=1"));
        assert!(hits("*://*.example.com/*", "https://www.example.com/x"));
        assert!(hits("*://*.example.com/*", "https://example.com/x"));
        assert!(!hits("*://*.example.com/*", "https://notexample.com/x"));
        assert!(!hits("https://example.com/*", "http://example.com/x"));
        assert!(hits("https://example.com/path/*", "https://example.com/path/deep"));
        assert!(!hits("https://example.com/path/*", "https://example.com/other"));
        assert!(hits("example.com", "https://example.com/x"));
    }

    #[test]
    fn reads_a_metadata_block() {
        let src = "// ==UserScript==\n// @name   Test\n// @version 1.2\n// @match *://*/*\n// @run-at document-start\n// ==/UserScript==\nconsole.log(1)\n";
        let s = parse("t", src);
        assert_eq!(s.name, "Test");
        assert_eq!(s.version, "1.2");
        assert_eq!(s.run_at, "start");
        assert!(runs(&s, "https://anything.test/"));
        assert!(!s.noframes);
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
        let _ = fs::remove_dir_all(&dir);
    }
}
