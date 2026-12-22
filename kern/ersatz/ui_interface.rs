//! Ersatz für `ui_interface.rs`: Einstellungen direkt aus der eigenen Konfiguration
use hbb_common::config::{Config, LocalConfig};

pub fn get_builtin_option(key: &str) -> String {
    crate::get_builtin_option(key)
}
pub fn get_option<T: AsRef<str>>(key: T) -> String {
    Config::get_option(key.as_ref())
}
pub fn set_option(key: String, value: String) {
    Config::set_option(key, value);
}
pub fn is_installed() -> bool {
    false
}
pub fn set_auth_option(key: String, value: String) -> hbb_common::ResultType<()> {
    Config::set_option(key, value);
    Ok(())
}
pub fn get_local_option(key: String) -> String {
    crate::get_local_option(&key)
}
pub fn set_local_option(key: String, value: String) {
    LocalConfig::set_option(key, value);
}
pub fn get_api_server() -> String {
    String::new()
}
pub fn handle_relay_id(id: &str) -> &str {
    if id.ends_with(r"\r") || id.ends_with(r"/r") {
        &id[..id.len() - 2]
    } else {
        id
    }
}
pub fn resolve_avatar_url(_avatar: String) -> String {
    String::new()
}
pub fn use_texture_render() -> bool {
    false
}
/// Aufzeichnen gibt es nicht
pub fn video_save_directory(_root: bool) -> String {
    String::new()
}
