//! Welche Sitzung gerade die Tastatur hat (`keyboard.rs` fragt danach)
use crate::{viewer::Screen, ui_session_interface::Session};
use std::sync::Mutex;

lazy_static::lazy_static! {
    pub static ref CUR_SESSION: Mutex<Option<Session<Screen>>> = Default::default();
}

/// gehört zur Hülle in `sciter.rs`
pub mod remote {
    pub fn make_fd(_id: i32, _entries: &Vec<base::message_proto::FileEntry>, _only_count: bool) -> crate::Value {
        crate::Value
    }
}

pub mod inline {
    pub fn get_chatbox() -> String {
        String::new()
    }
}
