//! Ersatz für `rdp_input.rs` (Eingaben unter Wayland über das Portal): nicht enthalten
pub mod client {
    use enigo::{Key, KeyboardControllable, MouseButton, MouseControllable};
    use hbb_common::{bail, ResultType};

    pub struct RdpInputKeyboard;
    impl KeyboardControllable for RdpInputKeyboard {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_mut_any(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn key_sequence(&mut self, _sequence: &str) {}
        fn key_down(&mut self, _key: Key) -> enigo::ResultType {
            Ok(())
        }
        fn key_up(&mut self, _key: Key) {}
        fn key_click(&mut self, _key: Key) {}
        fn get_key_state(&mut self, _key: Key) -> bool {
            false
        }
    }
    pub struct RdpInputMouse;
    impl MouseControllable for RdpInputMouse {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_mut_any(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn mouse_move_to(&mut self, _x: i32, _y: i32) {}
        fn mouse_move_relative(&mut self, _x: i32, _y: i32) {}
        fn mouse_down(&mut self, _button: MouseButton) -> enigo::ResultType {
            Ok(())
        }
        fn mouse_up(&mut self, _button: MouseButton) {}
        fn mouse_click(&mut self, _button: MouseButton) {}
        fn mouse_scroll_x(&mut self, _length: i32) {}
        fn mouse_scroll_y(&mut self, _length: i32) {}
    }
    impl RdpInputKeyboard {
        pub fn new(_conn: (), _session: ()) -> ResultType<Self> {
            bail!("nicht enthalten")
        }
    }
    impl RdpInputMouse {
        pub fn new(_conn: (), _session: (), _stream: scrap::wayland::pipewire::PwStreamInfo, _size: (usize, usize)) -> ResultType<Self> {
            bail!("nicht enthalten")
        }
    }
}
