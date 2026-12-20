//! User scripts: Tampermonkey-style `*.user.js` files in `mods/scripts`, run on the
//! pages their `@match` and `@include` lines name.
//!
//! There is no sandbox: a script shares the page's world, gets the `GM_*` functions on
//! `window`, and its values are kept in `mods/scripts/values.json`.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::{Value, json};

/// One script file.
pub struct Script {
    /// The file name without `.user.js`: the script's id everywhere.
    pub id: String,
    pub name: String,
    pub version: String,
    pub desc: String,
    pub matches: Vec<String>,
    pub excludes: Vec<String>,
    /// "start" | "end" | "idle"
    pub run_at: String,
    pub code: String,
}

/// Read the metadata block. A file without one still runs, on nothing.
fn parse(id: &str, src: &str) -> Script {
    let mut sc = Script {
        id: id.to_string(),
        name: id.to_string(),
        version: String::new(),
        desc: String::new(),
        matches: Vec::new(),
        excludes: Vec::new(),
        run_at: "end".to_string(),
        code: src.to_string(),
    };
    for line in src.lines().take(300) {
        let l = line.trim();
        if l == "// ==/UserScript==" {
            break;
        }
        let Some(rest) = l.strip_prefix("//") else { continue };
        let rest = rest.trim_start();
        let Some((k, v)) = rest.split_once(char::is_whitespace) else { continue };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match k {
            // The first @name wins: the others are per-language.
            "@name" if sc.name == id => sc.name = v.to_string(),
            "@version" => sc.version = v.to_string(),
            "@description" if sc.desc.is_empty() => sc.desc = v.to_string(),
            "@match" | "@include" => sc.matches.push(v.to_string()),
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
fn bridge(dir: &Path) -> String {
    include_str!("gm.js").replace("__VALUES__", &read_values(dir).to_string())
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
    let mut js = String::from("(()=>{\n");
    js.push_str(&bridge(dir));
    js.push('\n');
    for sc in &stack {
        js.push_str(&format!(
            "try{{window.__lurtGm.api({});\n{}\n}}catch(e){{console.error('[lurt script {}]',e)}}\n",
            json!(sc.id),
            sc.code,
            sc.id
        ));
    }
    js.push_str("})();");
    js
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
    }
}
