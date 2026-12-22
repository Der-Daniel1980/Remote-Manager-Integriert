//! Ersatz für `wayland.rs`: Aufgenommen wird nur unter X11 (docs/KERN.md)
use base::message_proto::{DisplayInfo, Message};
use hbb_common::{bail, ResultType};

pub fn init() {}
pub fn clear() {}
pub(super) fn increment_active_display_count() -> usize {
    1
}
pub(super) fn decrement_active_display_count() -> usize {
    0
}
pub(super) fn ensure_inited() -> ResultType<()> {
    Ok(())
}
pub(super) async fn check_init() -> ResultType<()> {
    Ok(())
}
pub(super) fn is_inited() -> Option<Message> {
    None
}
pub(super) fn is_inited_msg_delay_ms() -> u64 {
    0
}
pub(super) async fn get_displays_and_primary() -> ResultType<(Vec<DisplayInfo>, usize)> {
    bail!("Wayland ist nicht enthalten")
}
pub(super) fn try_close_portal_session() {}
pub(super) fn get_capturer_for_display(_display: usize) -> ResultType<super::video_service::CapturerInfo> {
    bail!("Wayland ist nicht enthalten")
}
pub fn common_get_error() -> String {
    String::new()
}
