//! Ersatz für `privacy_mode.rs`: Den Bildschirm für den Menschen davor abdunkeln kann diese Seite nicht.
use hbb_common::{tokio::sync::oneshot, ResultType};

pub const INVALID_PRIVACY_MODE_CONN_ID: i32 = 0;
pub const TURN_OFF_OTHER_ID: &str = "";
pub const NO_PHYSICAL_DISPLAYS: &str = "";
pub const PRIVACY_MODE_IMPL_WIN_MAG: &str = "privacy_mode_impl_mag";
pub const PRIVACY_MODE_IMPL_WIN_VIRTUAL_DISPLAY: &str = "privacy_mode_impl_virtual_display";

#[derive(Debug, Clone)]
pub enum PrivacyModeState {
    OffSucceeded,
    OffByPeer,
    OffUnknown,
}
pub fn check_privacy_mode() {}
pub fn prepare_virtual_display(_impl_key: &str, _conn: i32) -> ResultType<Option<oneshot::Receiver<ResultType<Option<u32>>>>> {
    Ok(None)
}
pub async fn turn_on_privacy(_impl_key: &str, _conn: i32, #[cfg(windows)] _display: Option<u32>) -> Option<ResultType<bool>> {
    None
}
pub fn turn_off_privacy(_conn: i32, _state: Option<PrivacyModeState>) -> Option<ResultType<()>> {
    None
}
pub(crate) fn close_other_remote_connections_for_privacy(_owner: i32) {}
pub fn get_supported_privacy_mode_impl() -> Vec<(&'static str, &'static str)> {
    Vec::new()
}
pub fn get_cur_impl_key() -> Option<String> {
    None
}
pub fn is_current_privacy_mode_impl(_impl_key: &str) -> bool {
    false
}
pub fn check_privacy_mode_err(_id: i32, _display: usize, _timeout: u64) -> String {
    String::new()
}
pub fn is_privacy_mode_supported() -> bool {
    false
}
pub fn get_privacy_mode_conn_id() -> Option<i32> {
    None
}
pub fn is_in_privacy_mode() -> bool {
    false
}
#[cfg(windows)]
pub mod win_mag {
    pub fn create_capturer(_conn: i32, _origin: (i32, i32), _w: usize, _h: usize) -> hbb_common::ResultType<Option<scrap::Capturer>> {
        Ok(None)
    }
}
