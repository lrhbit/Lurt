//! Lurt's built-in page translator, switched on or off in Settings > Extensions.

use std::{thread, time::Duration};

use serde_json::{Value, json};
use tao::event_loop::EventLoopProxy;

use crate::{Ev, store::Settings};

const TRANSLATE_URL: &str = "https://translate.googleapis.com/translate_a/t?client=gtx&sl=auto&format=text&tl=";

/// Languages offered in Settings, as (code, name). Keep in step with `LANGS` in app.js.
const LANGS: &[(&str, &str)] = &[
    ("en", "English"), ("fr", "French"), ("es", "Spanish"), ("de", "German"), ("it", "Italian"), ("pt", "Portuguese"),
    ("nl", "Dutch"), ("ar", "Arabic"), ("ru", "Russian"), ("tr", "Turkish"), ("pl", "Polish"), ("sv", "Swedish"),
    ("zh-CN", "Chinese"), ("ja", "Japanese"), ("ko", "Korean"), ("hi", "Hindi"),
];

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
        let (code, name) = LANGS.iter().find(|(c, _)| *c == s.translate_to).unwrap_or(&LANGS[0]);
        // A private tab's text is only sent when you press the button.
        let cfg = json!({ "to": code, "name": name, "auto": s.translate_auto && !private });
        js.push_str(&include_str!("translate.js").replace("__CFG__", &cfg.to_string()));
    }
    js
}

/// Translate a page's texts with Google Translate; the answer arrives as `Ev::Translated`.
pub fn translate(tab: u32, request: u64, texts: Vec<String>, to: String, proxy: EventLoopProxy<Ev>) {
    thread::spawn(move || {
        let url = format!("{TRANSLATE_URL}{to}");
        let form: Vec<(&str, &str)> = texts.iter().map(|t| ("q", t.as_str())).collect();
        let answer = agent()
            .post(&url)
            .send_form(form)
            .ok()
            .and_then(|mut r| r.body_mut().with_config().limit(1024 * 1024).read_to_string().ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            // One [translation, source language] pair per text.
            .filter(|v| v.as_array().is_some_and(|a| a.len() == texts.len()));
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
