//! Kleines Prüfprogramm für den Sitzungskern (docs/KERN.md). Ohne Angaben zeigt es nur, dass der Kern läuft und wo er seine
//! Einstellungen ablegt. Für eine Sitzung mit dem Testaufbau die Umgebungsvariablen setzen (nie echte Geräte):
//!   RMK_SERVER, RMK_RELAY, RMK_KEY, RMK_ID, RMK_PASSWORD, optional RMK_WRONG=1 (erst ein falsches Kennwort), RMK_SECONDS,
//!   RMK_BMP=Datei für das letzte Bild
use rm_kern::viewer::*;
use std::time::{Duration, Instant};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn main() {
    if let Err(e) = prepare("RmKernProbe") {
        eprintln!("{e}");
        std::process::exit(1);
    }
    println!("Kern {CORE_VERSION}, Einstellungen in {}", data_dir().display());
    if var("RMK_ID").is_empty() {
        println!("Ohne Server: {}", Viewer::connect(Kind::Screen, "123456789", false, "", || {}).err().unwrap_or_default());
        return;
    }
    set_server(&ServerConfig { address: var("RMK_SERVER"), relay: var("RMK_RELAY"), key: var("RMK_KEY"), always_relay: false });
    let start = Instant::now();
    let viewer = Viewer::connect(Kind::Screen, &var("RMK_ID"), !var("RMK_RELAY").is_empty(), "", || {}).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let mut last = Phase::Closed;
    let mut wrong = !var("RMK_WRONG").is_empty();
    let (mut frames, mut image) = (0, None);
    let seconds = var("RMK_SECONDS").parse().unwrap_or(10);
    let mut running: Option<Instant> = None;
    while start.elapsed() < Duration::from_secs(60) {
        let s = viewer.status();
        if s.phase != last {
            println!("{:5} ms  {:?}", start.elapsed().as_millis(), s.phase);
            match s.phase {
                Phase::Password { .. } => {
                    viewer.login(&if wrong { "falsch".into() } else { var("RMK_PASSWORD") });
                    wrong = false;
                }
                Phase::Running => running = Some(Instant::now()),
                Phase::Failed { .. } | Phase::Closed | Phase::Insecure { .. } => break,
                _ => {}
            }
            last = s.phase;
        }
        if let Some(f) = viewer.take_frame() {
            frames += 1;
            if let Some(old) = image.replace(f) {
                viewer.recycle(old);
            }
            if frames == 1 {
                viewer.mouse(Mouse::Move, s.display.x + s.display.w / 2, s.display.y + s.display.h / 2, Modifiers::default());
            }
        }
        if running.is_some_and(|t| t.elapsed() > Duration::from_secs(seconds)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let s = viewer.status();
    println!("{frames} Bilder, {:?}", Status { ..s });
    if let Some(f) = image.filter(|_| !var("RMK_BMP").is_empty()) {
        std::fs::write(var("RMK_BMP"), bmp(&f)).unwrap();
    }
}

fn bmp(f: &Frame) -> Vec<u8> {
    let size = 54 + f.width * f.height * 4;
    let mut v = b"BM".to_vec();
    v.extend((size as u32).to_le_bytes());
    v.extend([0; 4]);
    v.extend(54u32.to_le_bytes());
    v.extend(40u32.to_le_bytes());
    v.extend((f.width as i32).to_le_bytes());
    v.extend((-(f.height as i32)).to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(32u16.to_le_bytes());
    v.extend([0; 24]);
    v.extend(f.rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]));
    v
}
