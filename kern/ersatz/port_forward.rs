//! Portweiterleitung ist nicht enthalten
use crate::client::{Data, Interface, LoginConfigHandler};
use hbb_common::{bail, tokio::sync::mpsc, ResultType};
use std::sync::{Arc, RwLock};

pub fn mux_enabled() -> bool {
    false
}
pub async fn wait_for_tunnel_close_reasons() {}
#[allow(clippy::too_many_arguments)]
pub async fn listen(
    _id: String,
    _password: String,
    _port: i32,
    _interface: impl Interface,
    _ui_receiver: mpsc::UnboundedReceiver<Data>,
    _key: &str,
    _token: &str,
    _lc: Arc<RwLock<LoginConfigHandler>>,
    _remote_host: String,
    _remote_port: i32,
) -> ResultType<()> {
    bail!("Portweiterleitung ist nicht enthalten")
}
