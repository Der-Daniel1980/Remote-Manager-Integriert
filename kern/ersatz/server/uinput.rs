//! Ersatz für `uinput.rs` (Eingaben unter Wayland über einen Dienst mit root-Rechten): nicht enthalten
pub(super) fn prepare_layout(_event: &base::message_proto::KeyEvent) {}

pub mod client {
    use enigo::{Key, KeyboardControllable, MouseButton, MouseControllable};
    use hbb_common::{bail, ResultType};

    pub struct UInputKeyboard;
    impl KeyboardControllable for UInputKeyboard {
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
    pub struct UInputMouse;
    impl MouseControllable for UInputMouse {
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
    impl UInputKeyboard {
        pub async fn new() -> ResultType<Self> {
            bail!("nicht enthalten")
        }
    }
    impl UInputMouse {
        pub async fn new() -> ResultType<Self> {
            bail!("nicht enthalten")
        }
        pub fn send_refresh(&mut self) -> ResultType<()> {
            Ok(())
        }
    }
    pub async fn set_resolution(_minx: i32, _maxx: i32, _miny: i32, _maxy: i32) -> ResultType<()> {
        Ok(())
    }
}
