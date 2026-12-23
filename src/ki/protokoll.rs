//! Was Claude wann an welchem Gerät getan hat, als Textdatei auf diesem PC. Nie dabei: Kennwörter, getippter Text, Bildinhalte und Ausgaben.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX: u64 = 2 * 1024 * 1024;

pub struct Protokoll {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Protokoll {
    pub fn new(path: PathBuf) -> Protokoll {
        Protokoll { path, lock: Mutex::new(()) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Fehler: Dann darf auch nichts geschehen
    pub fn write(&self, device: &str, text: &str) -> std::io::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() > MAX) {
            std::fs::rename(&self.path, self.path.with_extension("alt.txt"))?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        f.write_all(format!("{now}  {}  {}\n", super::plain(device, 80), super::plain(text, 400)).as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_each_and_limited() {
        let path = std::env::temp_dir().join(format!("rm-protokoll-{}.txt", crate::model::new_id()));
        let p = Protokoll::new(path.clone());
        p.write("Gerät\n1", "a\r\nb\u{202e}c").unwrap();
        p.write("Gerät 1", "zwei").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.lines().count() == 2 && text.contains("Gerät 1  a  bc"), "{text}");
        std::fs::write(&path, vec![b'x'; MAX as usize + 1]).unwrap();
        p.write("Gerät 1", "drei").unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() < 200 && path.with_extension("alt.txt").exists());
        std::fs::remove_file(path.with_extension("alt.txt")).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
