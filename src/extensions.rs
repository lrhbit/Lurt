//! Lurt's built-in page translator, switched on or off in Settings > Extensions.

use std::{sync::Mutex, thread, time::{Duration, Instant}};

use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;

use crate::{Ev, store::Settings};

/// Google needs no key but is blocked in mainland China, so it's only the backup.
const TRANSLATE_URL: &str = "https://translate.googleapis.com/translate_a/t?client=gtx&sl=auto&format=text&tl=";
/// Microsoft's: the same service Edge uses. No key, and reachable from China.
/// Yandex's own endpoint, the one its Android app talks to.
const YANDEX_API: &str = "https://translate.yandex.net/api/v1/tr.json/translate";
/// The free XY-API translator: no key, one text per call, reachable from China.
const XY_API: &str = "https://api.xygeng.cn/openapi/translate/v1";
/// How many of its calls go out at once.
const XY_WORKERS: usize = 8;
const MS_AUTH: &str = "https://edge.microsoft.com/translate/auth";
const MS_API: &str = "https://api-edge.cognitive.microsofttranslator.com/translate?api-version=3.0&to=";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
/// The auth token lasts about ten minutes; fetch a new one well before that.
static MS_TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);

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
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).build().into()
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
        let have = LANGS.iter().find(|l| l.0 == to).copied().unwrap_or(LANGS[0]);
        let (code, en, cn) = have;
        let code = to.as_str();
        // A private tab's text is only sent when you press the button.
        let cfg = json!({
            "to": code,
            "name": if zh { cn } else { en },
            "ui": if zh { "zh" } else { "en" },
            "auto": s.translate_auto && !private,
        });
        js.push_str(&include_str!("translate.js").replace("__CFG__", &cfg.to_string()));
    }
    js
}

fn ms_token(a: &ureq::Agent) -> Option<String> {
    if let Ok(cache) = MS_TOKEN.lock() {
        if let Some((tok, at)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(8 * 60) {
                return Some(tok.clone());
            }
        }
    }
    let mut r = a.get(MS_AUTH).header("User-Agent", UA).call().ok()?;
    let tok = r.body_mut().with_config().limit(16 * 1024).read_to_string().ok()?.trim().to_string();
    // A JWT: three dot-separated parts, the first always starting with "ey".
    if !tok.starts_with("ey") || tok.matches('.').count() != 2 {
        return None;
    }
    if let Ok(mut cache) = MS_TOKEN.lock() {
        *cache = Some((tok.clone(), Instant::now()));
    }
    Some(tok)
}

/// Microsoft's language codes differ for Chinese.
fn ms_code(to: &str) -> String {
    match to {
        "zh-CN" => "zh-Hans".into(),
        "zh-TW" => "zh-Hant".into(),
        other => other.into(),
    }
}

/// When Yandex last turned us down: if it did, skip it for ten minutes instead of
/// making every page wait for the same refusal.
static YANDEX_DOWN: Mutex<Option<Instant>> = Mutex::new(None);

fn yandex_ready() -> bool {
    match YANDEX_DOWN.lock() {
        Ok(seen) => match *seen {
            Some(at) => at.elapsed() > Duration::from_secs(10 * 60),
            None => true,
        },
        Err(_) => true,
    }
}

fn yandex_said(down: bool) {
    if let Ok(mut seen) = YANDEX_DOWN.lock() {
        *seen = if down { Some(Instant::now()) } else { None };
    }
}

/// Yandex keys a session on 32 lowercase hex digits, and takes it as `id=<sess>-0-0`.
/// A UUID with its dashes gets "Session is invalid" (code 405), so this is not one.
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
/// `lang` naming only the target. Answers in Google's shape.
fn yandex(texts: &[String], to: &str) -> Option<Value> {
    let a: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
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
        let mut r = a
            .post(&url)
            .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .send_form(form)
            .ok()?;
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

/// XY-API's codes: one "zh" for both Chinese scripts.
fn xy_code(to: &str) -> &str {
    match to {
        "zh-CN" | "zh-TW" => "zh",
        other => other,
    }
}

/// Full-width punctuation the way Chinese text uses it; machine output mixes them.
fn tidy_zh(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let cjk = |c: char| ('\u{3400}'..='\u{9fff}').contains(&c);
    let mut out = String::with_capacity(s.len() + 8);
    for (i, &c) in cs.iter().enumerate() {
        let prev = if i > 0 { cs[i - 1] } else { ' ' };
        let next = cs.get(i + 1).copied().unwrap_or(' ');
        let wide = match c {
            ',' => Some('，'),
            ';' => Some('；'),
            ':' => Some('：'),
            '?' => Some('？'),
            '!' => Some('！'),
            _ => None,
        };
        match wide {
            Some(w) if cjk(prev) || cjk(next) => out.push(w),
            _ => out.push(c),
        }
    }
    out
}

fn xy_one(a: &ureq::Agent, text: &str, to: &str) -> Option<String> {
    let body = json!({ "text": text, "source": "auto", "target": xy_code(to) });
    let mut r = a
        .post(XY_API)
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .ok()?;
    let text = r.body_mut().with_config().limit(512 * 1024).read_to_string().ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    if v.get("code").and_then(Value::as_i64) != Some(200) {
        return None;
    }
    v.get("data")?.get("result")?.as_str().map(str::to_string)
}

/// The free one: no key, works from China. One text per call, so eight go at once.
/// Answers in Google's shape, [[text, source], ...].
fn xygeng(texts: &[String], to: &str) -> Option<Value> {
    use std::sync::{Arc, Mutex};

    if texts.is_empty() {
        return None;
    }
    let a: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let zh = xy_code(to) == "zh";
    let next = Arc::new(Mutex::new(0usize));
    let out = Arc::new(Mutex::new(vec![None::<String>; texts.len()]));
    std::thread::scope(|scope| {
        for _ in 0..XY_WORKERS.min(texts.len()) {
            let next = Arc::clone(&next);
            let out = Arc::clone(&out);
            let a = a.clone();
            scope.spawn(move || {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        if *n >= texts.len() {
                            break;
                        }
                        let i = *n;
                        *n += 1;
                        i
                    };
                    if let Some(r) = xy_one(&a, &texts[i], to) {
                        let r = if zh { tidy_zh(&r) } else { r };
                        if let Ok(mut o) = out.lock() {
                            o[i] = Some(r);
                        }
                    }
                }
            });
        }
    });
    let done = Arc::try_unwrap(out).ok()?.into_inner().ok()?;
    // More than half missing means the service is down, not one bad line.
    let missing = done.iter().filter(|v| v.is_none()).count();
    if missing * 2 > done.len() {
        return None;
    }
    let mut rows = Vec::with_capacity(done.len());
    for (i, r) in done.into_iter().enumerate() {
        rows.push(json!([r.unwrap_or_else(|| texts[i].clone()), ""]));
    }
    Some(Value::Array(rows))
}

/// Microsoft Translator, answered in the same shape as Google's: [[text, source], ...].
fn microsoft(a: &ureq::Agent, texts: &[String], to: &str) -> Option<Value> {
    let token = ms_token(a)?;
    let body = Value::Array(texts.iter().map(|t| json!({ "Text": t })).collect());
    let mut r = a
        .post(&format!("{MS_API}{}", ms_code(to)))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("User-Agent", UA)
        .send(body.to_string())
        .ok()?;
    let text = r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let items = v.as_array()?;
    if items.len() != texts.len() {
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let text = it.get("translations")?.get(0)?.get("text")?.as_str()?.to_string();
        let src = it
            .get("detectedLanguage")
            .and_then(|d| d.get("language"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        out.push(json!([text, src]));
    }
    Some(Value::Array(out))
}

/// Google's: the backup for everywhere Microsoft is unreachable.
fn google(a: &ureq::Agent, texts: &[String], to: &str) -> Option<Value> {
    let form: Vec<(&str, &str)> = texts.iter().map(|t| ("q", t.as_str())).collect();
    let mut r = a.post(&format!("{TRANSLATE_URL}{to}")).header("User-Agent", UA).send_form(form).ok()?;
    let text = r.body_mut().with_config().limit(1024 * 1024).read_to_string().ok()?;
    serde_json::from_str::<Value>(&text)
        .ok()
        // One [translation, source language] pair per text.
        .filter(|v| v.as_array().is_some_and(|a| a.len() == texts.len()))
}

/// Where the texts go and into what, copied out of Settings so the request can run
/// on its own thread.
#[derive(Clone)]
pub struct Translator {
    /// "auto" (the free services) | "api" (your own OpenAI-compatible endpoint).
    pub kind: String,
    pub base: String,
    pub key: String,
    pub model: String,
    pub to: String,
}

/// For the prompt: the language an LLM is asked to write in.
fn lang_name(code: &str) -> &'static str {
    match code {
        "zh-CN" => "Simplified Chinese",
        "zh-TW" => "Traditional Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "ar" => "Arabic",
        "hi" => "Hindi",
        "nl" => "Dutch",
        "tr" => "Turkish",
        "pl" => "Polish",
        "sv" => "Swedish",
        _ => "English",
    }
}

/// The model may wrap its answer in a code fence.
fn as_array(text: &str) -> Option<Value> {
    let t = text.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    let t = t.strip_suffix("```").unwrap_or(t).trim();
    serde_json::from_str::<Value>(t).ok().filter(Value::is_array)
}

/// Your own key: any OpenAI-compatible chat endpoint (DeepSeek, Moonshot, a local
/// server). This is the one that works from anywhere, but needs a key.
fn via_api(job: &Translator, texts: &[String]) -> Option<Value> {
    let key = job.key.trim();
    let base = job.base.trim().trim_end_matches('/');
    if key.is_empty() || base.is_empty() {
        return None;
    }
    let items = serde_json::to_string(texts).ok()?;
    let body = json!({
        "model": job.model.trim(),
        "temperature": 0,
        "messages": [
            {
                "role": "system",
                "content": format!(
                    "Translate every string of this JSON array into {}. Answer with a JSON array of exactly the same length, translations only, nothing else.",
                    lang_name(&job.to)
                )
            },
            { "role": "user", "content": items }
        ]
    });
    let a: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut r = a
        .post(&format!("{base}/chat/completions"))
        .header("Authorization", &format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .ok()?;
    let text = r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let content = v.get("choices")?.get(0)?.get("message")?.get("content")?.as_str()?;
    let arr = as_array(content)?;
    let arr = arr.as_array()?;
    if arr.len() != texts.len() {
        return None;
    }
    let mut out = Vec::with_capacity(arr.len());
    for it in arr {
        out.push(json!([it.as_str()?, ""]));
    }
    Some(Value::Array(out))
}

/// Translate a page's texts; the answer arrives as `Ev::Translated`.
pub fn translate(tab: u32, request: u64, texts: Vec<String>, job: Translator, proxy: EventLoopProxy<Ev>) {
    thread::spawn(move || {
        let a = agent();
        // Free services first unless a key was picked as the way to go; whichever
        // fails, the other one gets a turn.
        let free = || {
            if yandex_ready() {
                // A stale session is the one failure worth a second ask, with a new id.
                let got = yandex(&texts, &job.to).or_else(|| yandex(&texts, &job.to));
                yandex_said(got.is_none());
                got
            } else {
                None
            }
            .or_else(|| xygeng(&texts, &job.to))
                .or_else(|| microsoft(&a, &texts, &job.to))
                .or_else(|| google(&a, &texts, &job.to))
        };
        let mine = || via_api(&job, &texts);
        let answer = if job.kind == "api" { mine().or_else(free) } else { free().or_else(mine) };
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
        let texts = ["Bonjour le monde", "Guten Morgen"];
        let form: Vec<(&str, &str)> = texts.iter().map(|t| ("q", *t)).collect();
        let text = agent().post(&format!("{TRANSLATE_URL}en")).send_form(form).unwrap().body_mut().read_to_string().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap()[1][0], "Good morning");
    }
}
