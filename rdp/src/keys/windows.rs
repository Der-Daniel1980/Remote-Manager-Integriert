use super::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Ein Haken je Prozess – jede Sitzung hat ihren eigenen Prozess
static ACTIVE: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static HOOK: Mutex<Option<(Rules, Sink)>> = Mutex::new(None);

pub struct Keys(());

impl Keys {
    /// `window`: HWND der Sitzung. Der Haken lässt alles durch, bis [`Self::set`] ihn einschaltet.
    pub fn new(window: u64, sink: Sink) -> Self {
        WINDOW.store(window as isize, SeqCst);
        *lock(&HOOK) = Some((Rules::default(), sink));
        static THREAD: std::sync::Once = std::sync::Once::new();
        THREAD.call_once(|| {
            std::thread::spawn(|| unsafe {
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(callback), GetModuleHandleW(std::ptr::null()), 0);
                let mut msg: MSG = std::mem::zeroed();
                // der Haken lebt, solange dieser Thread Nachrichten abholt
                while !hook.is_null() && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
            });
        });
        Keys(())
    }

    pub fn set(&mut self, on: bool, combos: bool) {
        let on = on && in_front();
        let mut hook = lock(&HOOK);
        let Some((rules, sink)) = hook.as_mut() else { return };
        if on != ACTIVE.swap(on, SeqCst) {
            if on {
                let lit = |vk: u16| unsafe { GetKeyState(vk as i32) & 1 != 0 };
                sink(&[Event::Locks(lit(VK_SCROLL), lit(VK_NUMLOCK), lit(VK_CAPITAL))]);
            } else {
                sink(&rules.release());
            }
        }
        if rules.combos != combos {
            sink(&rules.release());
            rules.combos = combos;
        }
    }

    pub fn active(&self) -> bool {
        ACTIVE.load(SeqCst)
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        self.set(false, false);
        *lock(&HOOK) = None;
    }
}

fn in_front() -> bool {
    unsafe { GetForegroundWindow() as isize == WINDOW.load(SeqCst) }
}

/// Windows nennt Num und Pause genau andersherum als das RDP-Protokoll
fn code(k: &KBDLLHOOKSTRUCT) -> Code {
    match k.vkCode as u16 {
        VK_PAUSE => PAUSE,
        VK_NUMLOCK => 0x45,
        VK_RSHIFT => RSHIFT,
        _ if k.flags & LLKHF_EXTENDED != 0 => 0xE000 | (k.scanCode as u16 & 0xFF),
        _ => k.scanCode as u16 & 0xFF,
    }
}

unsafe extern "system" fn callback(n: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let pass = || unsafe { CallNextHookEx(std::ptr::null_mut(), n, message, data) };
    if n != HC_ACTION as i32 || !ACTIVE.load(SeqCst) {
        return pass();
    }
    let k = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
    let down = matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
    let mut hook = lock(&HOOK);
    let Some((rules, sink)) = hook.as_mut() else { return pass() };
    if !in_front() {
        ACTIVE.store(false, SeqCst);
        sink(&rules.release());
        return pass();
    }
    if k.vkCode as u16 == VK_PACKET {
        sink(&[Event::Unicode(k.scanCode as u16, down)]);
        return 1;
    }
    // Windows drückt vor AltGr zusätzlich ein linkes Strg, das es auf der Tastatur nicht gibt. Der Server macht das selbst.
    if k.scanCode & 0x200 != 0 && k.vkCode as u16 == VK_LCONTROL {
        return if rules.combos { 1 } else { pass() };
    }
    if k.scanCode & 0xFF == 0 {
        return pass(); // Medientasten ohne Scancode bleiben hier
    }
    let v = rules.key(code(k), down);
    if !v.send.is_empty() {
        sink(&v.send);
    }
    drop(hook);
    if v.swallow { 1 } else { pass() }
}

/// Tastaturbelegung dieses Rechners, damit der Server dieselbe wählt
pub fn layout() -> u32 {
    let mut name = [0u16; KL_NAMELENGTH as usize];
    if unsafe { GetKeyboardLayoutNameW(name.as_mut_ptr()) } == 0 {
        return 0x409;
    }
    let text: String = char::decode_utf16(name).filter_map(Result::ok).take_while(|c| *c != '\0').collect();
    u32::from_str_radix(&text, 16).unwrap_or(0x409)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(vk: u16, scan: u32, extended: bool) -> Code {
        code(&KBDLLHOOKSTRUCT { vkCode: vk as u32, scanCode: scan, flags: if extended { LLKHF_EXTENDED } else { 0 }, time: 0, dwExtraInfo: 0 })
    }

    #[test]
    fn scancodes() {
        assert_eq!(k(VK_NUMLOCK, 0x45, true), 0x45);
        assert_eq!(k(VK_PAUSE, 0x45, false), PAUSE);
        assert_eq!(k(VK_RMENU, 0x38, true), ALTGR);
        assert_eq!(k(VK_RSHIFT, 0x36, true), RSHIFT);
        assert_eq!(k(VK_DELETE, 0x53, true), DEL);
        assert_eq!(k(VK_DECIMAL, 0x53, false), 0x53);
    }

    #[test]
    fn layout_is_known() {
        assert!(layout() & 0xFFFF != 0);
    }
}
