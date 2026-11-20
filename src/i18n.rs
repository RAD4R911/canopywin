// 26 languages, carried over from the Electron version (assets/i18n.json).
use serde_json::Value;
use std::sync::OnceLock;

static DATA: OnceLock<Value> = OnceLock::new();
fn data() -> &'static Value {
    DATA.get_or_init(|| serde_json::from_str(include_str!("../assets/i18n.json")).unwrap_or(Value::Null))
}

pub fn langs() -> Vec<String> {
    data().as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

pub fn pick(code: &str) -> String {
    let b = code.to_lowercase();
    let b = b.split(|c| c == '-' || c == '_').next().unwrap_or("en").to_string();
    if data().get(&b).is_some() {
        b
    } else {
        "en".into()
    }
}

pub fn t(lang: &str, key: &str) -> String {
    let d = data();
    if let Some(s) = d.get(lang).and_then(|l| l.get(key)).and_then(|v| v.as_str()) {
        return s.to_string();
    }
    if let Some(s) = d.get("en").and_then(|l| l.get(key)).and_then(|v| v.as_str()) {
        return s.to_string();
    }
    key.to_string()
}

pub fn name(lang: &str) -> String {
    t(lang, "name")
}

/// WMO weather code -> short description
pub fn wx(lang: &str, code: i32) -> String {
    let i = if code == 0 { 0 } else if code <= 3 { 1 } else if code <= 48 { 2 } else if code <= 57 { 3 } else if code <= 67 { 4 } else if code <= 77 { 5 } else if code <= 82 { 6 } else if code <= 86 { 5 } else { 7 };
    let d = data();
    let arr = d.get(lang).and_then(|l| l.get("wx")).or_else(|| d.get("en").and_then(|l| l.get("wx")));
    arr.and_then(|a| a.get(i)).and_then(|v| v.as_str()).unwrap_or("").to_string()
}
