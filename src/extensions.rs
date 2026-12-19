//! Lurt's built-in page translator, switched on or off in Settings > Extensions.
//!
//! One service, and it needs no key: Yandex, at the endpoint its own Android app
//! calls. Everything else that was tried here (Google, Microsoft's Edge token,
//! XY-API, a bring-your-own-key chat model) is gone.

use std::{sync::Mutex, thread, time::Duration};

use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;

use crate::{Ev, store::Settings};

/// Yandex's translate endpoint, as its Android app calls it.
const YANDEX_API: &str = "https://translate.yandex.net/api/v1/tr.json/translate";
/// Asked as a browser: the endpoint serves browsers as readily as the app.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Languages offered in Settings, as (code, English name, Chinese name). Keep the codes in
/// step with `LANGS` in app.js.
const LANGS: &[(&str, &str, &str)] = &[
    ("en", "English", "英语"), ("fr", "French", "法语"), ("es", "Spanish", "西班牙语"),
    ("de", "German", "德语"), ("it", "Italian", "意大利语"), ("pt", "Portuguese", "葡萄牙语"),
    ("nl", "Dutch", "荷兰语"), ("ar", "Arabic", "阿拉伯语"), ("ru", "Russian", "俄语"),
    ("tr", "Turkish", "土耳其语"), ("pl", "Polish", "波兰语"), ("sv", "Swedish", "瑞典语"),
    ("zh-CN", "Chinese", "中文"), ("ja", "Japanese", "日语"), ("ko", "Korean", "韩语"),
    ("hi", "Hindi", "印地语"),
];

/// The language pages are translated into. "ui" means whatever the interface itself
/// speaks, so switching the interface switches the target with it.
pub fn target(s: &Settings) -> String {
    match s.translate_to.as_str() {
        "ui" => {
            if s.language == "zh" {
                "zh-CN".into()
            } else {
                "en".into()
            }
        }
        other => other.to_string(),
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(25))).build().into()
}

/// Whether the translator is offered on a site.
pub fn translates_on(s: &Settings, host: &str) -> bool {
    s.translate && !s.translate_off.iter().any(|h| h == host)
}

/// What to run on a page once it has loaded.
pub fn page_scripts(s: &Settings, host: &str, private: bool) -> String {
    let mut js = String::new();
    if translates_on(s, host) {
        let zh = s.language == "zh";
        let to = target(s);
        let (_, en, cn) = LANGS.iter().find(|l| l.0 == to).copied().unwrap_or(LANGS[0]);
        // A private tab's text is only sent when you press the button.
        let cfg = json!({
            "to": to,
            "name": if zh { cn } else { en },
            "ui": if zh { "zh" } else { "en" },
            "auto": s.translate_auto && !private,
        });
        js.push_str(&include_str!("translate.js").replace("__CFG__", &cfg.to_string()));
    }
    js
}

/// Yandex keys a session on 32 lowercase hex digits, and takes it as `id=<sess>-0-0`.
/// A UUID with its dashes is refused with 405 "Session is invalid", so this is not one.
fn hex32() -> String {
    use std::{
        collections::hash_map::RandomState,
        hash::{BuildHasher, Hasher},
        time::{SystemTime, UNIX_EPOCH},
    };
    let mut out = String::with_capacity(32);
    for round in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
                ^ ((round as u128) << 96),
        );
        h.write_u64(std::process::id() as u64);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// One session for the life of the program: Yandex remembers the id it has seen.
static YANDEX_SESS: Mutex<Option<String>> = Mutex::new(None);

fn yandex_sess() -> String {
    let mut slot = match YANDEX_SESS.lock() {
        Ok(s) => s,
        Err(p) => p.into_inner(),
    };
    if slot.as_deref().map_or(true, str::is_empty) {
        *slot = Some(hex32());
    }
    slot.clone().unwrap_or_default()
}

/// When Yandex calls our session stale, throw it away so the next try starts a new one.
fn yandex_forget() {
    if let Ok(mut slot) = YANDEX_SESS.lock() {
        *slot = None;
    }
}

/// Yandex's language codes carry no region: "zh-CN" is plain "zh".
fn yandex_lang(to: &str) -> &str {
    to.split('-').next().unwrap_or("en")
}

/// Yandex, the way its Android app asks: one form, a `text` field per string, and
/// `lang` naming only the target. Answers in Google's shape, [text, source] per line.
fn yandex(texts: &[String], to: &str) -> Option<Value> {
    let a = agent();
    let lang = yandex_lang(to);
    let mut out: Vec<Value> = Vec::with_capacity(texts.len());
    let mut at = 0usize;
    while at < texts.len() {
        // Keep one form under about 8 kB, a few dozen strings at a time.
        let mut size = 0usize;
        let mut end = at;
        while end < texts.len() && end - at < 40 {
            let add = texts[end].len() * 3 + 6;
            if end > at && size + add > 7000 {
                break;
            }
            size += add;
            end += 1;
        }
        let mut form: Vec<(&str, &str)> = texts[at..end].iter().map(|t| ("text", t.as_str())).collect();
        form.push(("lang", lang));
        let url = format!("{YANDEX_API}?srv=android&id={}-0-0", yandex_sess());
        let mut r = a.post(&url).header("User-Agent", UA).send_form(form).ok()?;
        let body = r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().ok()?;
        let v: Value = serde_json::from_str(&body).ok()?;
        match v.get("code").and_then(Value::as_i64) {
            Some(200) => {}
            Some(405) => {
                // The session went stale: a fresh one gets its own chance.
                yandex_forget();
                return None;
            }
            _ => return None,
        }
        let got = v.get("text")?.as_array()?;
        if got.len() != end - at {
            return None;
        }
        let src = v.get("lang").and_then(Value::as_str).unwrap_or_default();
        let src = src.split('-').next().unwrap_or_default().to_string();
        for it in got {
            out.push(json!([it.as_str()?, src.clone()]));
        }
        at = end;
    }
    Some(Value::Array(out))
}

/// Where the texts go and into what, copied out of Settings so the request can run
/// on its own thread.
#[derive(Clone)]
pub struct Translator {
    pub to: String,
}

/// Translate a page's texts; the answer arrives as `Ev::Translated`.
pub fn translate(tab: u32, request: u64, texts: Vec<String>, job: Translator, proxy: EventLoopProxy<Ev>) {
    thread::spawn(move || {
        // A stale session is the one failure worth a second ask, with a new id.
        let answer = yandex(&texts, &job.to).or_else(|| yandex(&texts, &job.to));
        let _ = proxy.send_event(Ev::Translated(tab, request, answer.unwrap_or(Value::Null)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Calls the real service: `cargo test translates -- --ignored`
    #[test]
    #[ignore]
    fn translates() {
        let texts = vec!["Bonjour le monde".to_string(), "Guten Morgen".to_string()];
        let out = yandex(&texts, "en").expect("yandex answered");
        assert_eq!(out[0][0], "Hello world");
    }
}
