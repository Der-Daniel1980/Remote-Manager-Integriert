//! Annehmende Seite unter Linux (nur X11): Mauszeiger über XFixes, ohne zusätzliche Bibliotheken
use base::message_proto::{CursorData, DisplayInfo, Resolution};
use hbb_common::{bail, ResultType};
use std::cell::RefCell;
use x11rb::{
    connection::Connection as _,
    protocol::{xfixes::ConnectionExt as _, xproto::ConnectionExt as _},
    rust_connection::RustConnection,
};

thread_local! {
    static X: RefCell<Option<(RustConnection, u32)>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&RustConnection, u32) -> Option<T>) -> Option<T> {
    X.with(|x| {
        let mut x = x.borrow_mut();
        if x.is_none() {
            let (c, screen) = x11rb::connect(None).ok()?;
            c.xfixes_query_version(4, 0).ok()?.reply().ok()?;
            let root = c.setup().roots.get(screen)?.root;
            *x = Some((c, root));
        }
        let (c, root) = x.as_ref()?;
        f(c, *root)
    })
}

pub fn get_cursor_pos() -> Option<(i32, i32)> {
    with(|c, root| c.query_pointer(root).ok()?.reply().ok()).map(|p| (p.root_x as i32, p.root_y as i32))
}
pub fn set_cursor_pos(x: i32, y: i32) -> bool {
    with(|c, root| c.warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, x as _, y as _).ok()?.check().ok()).is_some()
}
pub fn clip_cursor(_rect: Option<(i32, i32, i32, i32)>) -> bool {
    true
}
pub fn reset_input_cache() {}

/// Bildschirm mit dem Zeiger
pub fn get_focused_display(displays: Vec<DisplayInfo>) -> Option<usize> {
    let (x, y) = get_cursor_pos()?;
    displays.iter().position(|d| (d.x..d.x + d.width).contains(&x) && (d.y..d.y + d.height).contains(&y))
}

pub fn get_cursor() -> ResultType<Option<u64>> {
    Ok(with(|c, _| c.xfixes_get_cursor_image().ok()?.reply().ok()).filter(|i| i.cursor_image.iter().any(|p| p >> 24 != 0)).map(|i| i.cursor_serial as u64))
}
pub fn get_cursor_data(id: u64) -> ResultType<CursorData> {
    let Some(i) = with(|c, _| c.xfixes_get_cursor_image().ok()?.reply().ok()).filter(|i| i.cursor_serial as u64 == id) else {
        bail!("Mauszeiger {id} gibt es nicht mehr");
    };
    let rgba: Vec<u8> = i.cursor_image.iter().flat_map(|p| if p >> 24 == 0 { [0; 4] } else { [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8] }).collect();
    Ok(CursorData { id, hotx: i.xhot as _, hoty: i.yhot as _, width: i.width as _, height: i.height as _, colors: rgba.into(), ..Default::default() })
}

/// Andere Auflösungen bietet diese Seite unter Linux nicht an
pub fn resolutions(_name: &str) -> Vec<Resolution> {
    Vec::new()
}
pub fn current_resolution(_name: &str) -> ResultType<Resolution> {
    bail!("nicht enthalten")
}
pub fn change_resolution_directly(_name: &str, _w: usize, _h: usize) -> ResultType<()> {
    bail!("nicht enthalten")
}
pub fn lock_screen() {}
