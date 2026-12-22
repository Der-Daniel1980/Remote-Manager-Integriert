//! Übersetzungen: nur Deutsch und Englisch aus RustDesk
#[path = "../rustdesk/src/lang/de.rs"]
mod de;
#[path = "../rustdesk/src/lang/en.rs"]
mod en;

pub fn translate(name: String) -> String {
    for m in [&*de::T, &*en::T] {
        if let Some(v) = m.get(name.as_str()).filter(|v| !v.is_empty()) {
            return v.to_string();
        }
    }
    name
}
