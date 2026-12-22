//! Ersatz für `terminal_service.rs`: Ein Terminal für die Gegenseite gibt es nicht. Die Berechtigung dazu ist fest aus
//! (`crate::host::allowed`); jeder Aufruf endet hier trotzdem mit einem Fehler.
use super::service::{EmptyExtraFieldService, GenericService};
use base::message_proto::{TerminalAction, TerminalResponse};
use hbb_common::{bail, ResultType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserToken(pub usize);
impl UserToken {
    pub fn new(handle: usize) -> Self {
        Self(handle)
    }
    pub fn as_raw(&self) -> usize {
        self.0
    }
}
pub fn generate_service_id() -> String {
    String::new()
}
pub fn is_service_specified_user(_id: &str) -> Option<bool> {
    None
}
pub fn get_terminal_session_count(_zombies: bool) -> usize {
    0
}
pub fn set_persistent(_id: &str, _on: bool) -> ResultType<()> {
    bail!("Terminal ist nicht enthalten")
}
pub fn new(id: String, _persistent: bool, _token: Option<UserToken>) -> GenericService {
    EmptyExtraFieldService::new(id, false).sp
}
pub struct TerminalServiceProxy;
impl TerminalServiceProxy {
    pub fn new(_id: String, _persistent: Option<bool>, _token: Option<UserToken>) -> Self {
        Self
    }
    pub fn handle_action(&mut self, _action: &TerminalAction) -> ResultType<Option<TerminalResponse>> {
        bail!("Terminal ist nicht enthalten")
    }
    pub fn on_disconnect(&self) {}
}
