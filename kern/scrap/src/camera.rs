//! Ersatz für `common/camera.rs`: Eine Kamera gibt diese Seite nie frei.
use crate::common::{bail, ResultType};
use crate::TraitCapturer;
use base::message_proto::{DisplayInfo, Resolution};

pub const PRIMARY_CAMERA_IDX: usize = 0;

pub fn primary_camera_exists() -> bool {
    false
}
pub fn is_camera_supported() -> bool {
    false
}

pub struct Cameras;
impl Cameras {
    pub fn all_info() -> ResultType<Vec<DisplayInfo>> {
        Ok(Vec::new())
    }
    pub fn exists(_index: usize) -> bool {
        false
    }
    pub fn get_camera_resolution(_index: usize) -> ResultType<Resolution> {
        bail!("Kamera ist nicht enthalten")
    }
    pub fn get_sync_cameras() -> Vec<DisplayInfo> {
        Vec::new()
    }
    pub fn get_capturer(_index: usize) -> ResultType<Box<dyn TraitCapturer>> {
        bail!("Kamera ist nicht enthalten")
    }
}
