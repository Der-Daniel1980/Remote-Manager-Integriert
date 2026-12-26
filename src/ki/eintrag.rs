//! Eintrag „remote-manager“ in Claude Code und in der Claude-Desktop-App: nachsehen und für die App schreiben (docs/CLAUDE-ZUGRIFF.md §1).
//! Die Dateien gehören Claude und enthalten auch fremde Einträge, zum Teil mit Schlüsseln. Deshalb kommt der eigene Eintrag in den
//! vorhandenen Text, und alles andere bleibt Zeichen für Zeichen stehen. In Meldungen steht nie etwas aus dem Inhalt.

use crate::paths;
use serde_json::{Value, json};
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const NAME: &str = "remote-manager";
const SERVERS: &str = "mcpServers";
const FILE: &str = "claude_desktop_config.json";

/// Was eingetragen sein soll
pub struct Soll {
    command: String,
    args: Vec<String>,
}

impl Soll {
    /// `vault` nur, wenn der Tresor nicht am üblichen Ort liegt
    pub fn new(cli: &Path, vault: Option<&Path>) -> Result<Soll, String> {
        let text = |p: &Path| paths::absolute(p).to_str().map(str::to_string).ok_or_else(|| format!("Der Pfad lässt sich nicht eintragen: {}", p.display()));
        let mut args = Vec::new();
        if let Some(v) = vault {
            args.extend(["--vault".to_string(), text(v)?]);
        }
        args.push("mcp".into());
        Ok(Soll { command: text(cli)?, args })
    }

    fn value(&self) -> Value {
        json!({ "command": self.command, "args": self.args })
    }

    /// Weitere Angaben im Eintrag (z. B. `type`, `env`) stören nicht
    fn fits(&self, entry: &Value) -> bool {
        let same = |a: &str, b: &str| if cfg!(windows) { a.replace('/', "\\").to_lowercase() == b.replace('/', "\\").to_lowercase() } else { a == b };
        let args = entry["args"].as_array().map(Vec::as_slice).unwrap_or_default();
        entry["command"].as_str().is_some_and(|c| same(c, &self.command)) && args.len() == self.args.len() && args.iter().zip(&self.args).all(|(a, b)| a.as_str().is_some_and(|a| same(a, b)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lage {
    /// Claude ist hier nicht eingerichtet
    Absent,
    Missing,
    /// Es gibt den Eintrag, aber mit einem anderen Programm oder Tresor
    Other,
    Entered,
    /// Datei nicht lesbar oder kein gültiges JSON
    Broken,
}

/// Wo Claude seine Einträge hat
pub struct Orte {
    code: PathBuf,
    /// Ordner der Desktop-App. Unter Windows hat die Store-Fassung einen eigenen; oft führen beide Wege zu derselben Datei
    desktop: Vec<PathBuf>,
}

impl Orte {
    pub fn of_user() -> Orte {
        let home = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).or_else(dirs::home_dir).unwrap_or_default();
        let mut desktop: Vec<PathBuf> = dirs::config_dir().map(|d| d.join("Claude")).into_iter().collect();
        if cfg!(windows) {
            desktop.extend(dirs::data_local_dir().map(|d| packaged(&d)).unwrap_or_default());
        }
        Orte { code: home.join(".claude.json"), desktop }
    }

    /// Für Tests: alles unter einem Ordner
    pub fn within(dir: &Path) -> Orte {
        let mut desktop = vec![dir.join("Roaming").join("Claude")];
        desktop.extend(packaged(&dir.join("Local")));
        Orte { code: dir.join(".claude.json"), desktop }
    }

    /// Eintrag für alle Projekte dieses Benutzers
    pub fn code(&self, soll: &Soll) -> Lage {
        if self.code.exists() { look(&self.code, soll) } else { Lage::Absent }
    }

    pub fn desktop(&self, soll: &Soll) -> Lage {
        let all: Vec<Lage> = self.files().iter().map(|f| look(f, soll)).collect();
        let any = |l: Lage| all.contains(&l);
        if all.is_empty() {
            return Lage::Absent;
        }
        [Lage::Broken, Lage::Other, Lage::Missing].into_iter().find(|l| any(*l)).unwrap_or(Lage::Entered)
    }

    /// In der Desktop-App eintragen, an jedem Ort, an dem sie einen Ordner hat. Liefert die angelegten Sicherungen.
    pub fn enter_desktop(&self, soll: &Soll) -> Result<Vec<PathBuf>, String> {
        let files = self.files();
        if files.is_empty() {
            return Err("Die Claude-Desktop-App wurde nicht gefunden. Starte sie einmal und versuche es dann erneut.".into());
        }
        // Erst alle prüfen: Ist eine Datei kaputt, wird auch die andere nicht angefasst
        for f in &files {
            if let Some(t) = read(f)? {
                with_entry(&t, soll).map_err(|e| told(f, e))?;
            }
        }
        // Jede Datei neu lesen: Führen zwei Wege zu derselben, steht der Eintrag beim zweiten schon da
        let mut saved = Vec::new();
        for f in &files {
            saved.extend(write(f, soll)?);
        }
        Ok(saved)
    }

    fn files(&self) -> Vec<PathBuf> {
        self.desktop.iter().filter(|d| d.is_dir()).map(|d| d.join(FILE)).collect()
    }
}

/// `%LOCALAPPDATA%\Packages\Claude_*\LocalCache\Roaming\Claude`
fn packaged(local: &Path) -> Vec<PathBuf> {
    let Ok(list) = std::fs::read_dir(local.join("Packages")) else { return vec![] };
    let mut all: Vec<PathBuf> = list.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("Claude_")).map(|e| e.path().join("LocalCache").join("Roaming").join("Claude")).collect();
    all.sort();
    all
}

fn told(file: &Path, e: impl std::fmt::Display) -> String {
    format!("{}\n\n{e}", file.display())
}

/// `None`: gibt es nicht
fn read(file: &Path) -> Result<Option<String>, String> {
    match std::fs::read(file) {
        Ok(b) => String::from_utf8(b).map(Some).map_err(|_| told(file, "Die Datei ist kein gültiges JSON (keine UTF-8-Kodierung).")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(told(file, format!("Die Datei lässt sich nicht lesen: {e}"))),
    }
}

/// Marke am Dateianfang, die manche Editoren schreiben; serde_json kennt sie nicht
fn split_mark(text: &str) -> (&str, &str) {
    text.split_at(if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 })
}

fn parse(body: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("Die Datei ist kein gültiges JSON (Zeile {}, Spalte {}).", e.line(), e.column()))?;
    let servers = v.get(SERVERS);
    if !v.is_object() || servers.is_some_and(|s| !s.is_object()) {
        return Err(format!("Die Datei ist anders aufgebaut als erwartet („{SERVERS}“ ist keine Liste von Einträgen)."));
    }
    Ok(v)
}

fn look(file: &Path, soll: &Soll) -> Lage {
    match read(file) {
        Ok(None) => Lage::Missing,
        Ok(Some(t)) => match parse(split_mark(&t).1) {
            Ok(v) => match v.get(SERVERS).and_then(|s| s.get(NAME)) {
                None => Lage::Missing,
                Some(e) if soll.fits(e) => Lage::Entered,
                Some(_) => Lage::Other,
            },
            Err(_) => Lage::Broken,
        },
        Err(_) => Lage::Broken,
    }
}

/// Text mit dem Eintrag, `None`: steht schon da
fn with_entry(text: &str, soll: &Soll) -> Result<Option<String>, String> {
    let (mark, body) = split_mark(text);
    let mut want = parse(body)?;
    if want.get(SERVERS).and_then(|s| s.get(NAME)).is_some_and(|e| soll.fits(e)) {
        return Ok(None);
    }
    let entry = soll.value();
    let root = body.find('{').expect("Objekt");
    let new = match find(body, root, SERVERS) {
        None => add(body, root, SERVERS, &json!({ NAME: entry })),
        Some(servers) => match find(body, servers.start, NAME) {
            None => add(body, servers.start, NAME, &entry),
            Some(old) => format!("{}{entry}{}", &body[..old.start], &body[old.end..]),
        },
    };
    // Nur schreiben, wenn genau das herauskommt, was gemeint war
    want[SERVERS][NAME] = entry;
    if serde_json::from_str::<Value>(&new).ok().as_ref() != Some(&want) {
        return Err("Der Eintrag ließ sich nicht sicher einfügen. Bitte trage ihn von Hand ein.".into());
    }
    Ok(Some(format!("{mark}{new}")))
}

/// Stelle eines Werts im Objekt, das bei `open` beginnt. Bei doppelten Namen zählt der letzte, wie beim Lesen
fn find(text: &str, open: usize, name: &str) -> Option<Range<usize>> {
    members(text, open).into_iter().rev().find(|m| m.name == name).map(|m| m.value)
}

/// Hinten anfügen, mit demselben Abstand wie vor dem ersten Eintrag; so passen Einrückung und Zeilenenden
fn add(text: &str, open: usize, name: &str, value: &Value) -> String {
    let (at, before) = match (members(text, open).first(), members(text, open).last()) {
        (Some(first), Some(last)) => (last.value.end, format!(",{}", &text[open + 1..first.start])),
        _ => (open + 1, String::new()),
    };
    format!("{}{before}{}: {value}{}", &text[..at], Value::from(name), &text[at..])
}

struct Member {
    name: String,
    /// Beginn des Namens
    start: usize,
    value: Range<usize>,
}

/// Einträge des Objekts, das bei `open` beginnt. Nur für Text, den serde_json schon gelesen hat
fn members(text: &str, open: usize) -> Vec<Member> {
    let b = text.as_bytes();
    let (mut list, mut depth, mut i) = (Vec::new(), 0, open);
    let (mut name, mut from): (Option<(usize, String)>, usize) = (None, open);
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if depth == 1 && name.is_none() {
                    name = text.get(start..=i).and_then(|t| serde_json::from_str(t).ok()).map(|n| (start, n));
                }
            }
            b'{' | b'[' => depth += 1,
            b':' if depth == 1 => from = i + 1,
            c @ (b',' | b'}' | b']') => {
                if depth == 1 && let Some((start, name)) = name.take() {
                    let raw = &text[from..i];
                    let value = from + (raw.len() - raw.trim_start().len());
                    list.push(Member { name, start, value: value..from + raw.trim_end().len() });
                }
                if c != b',' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    list
}

/// Eine Datei sichern und mit dem Eintrag neu schreiben. Liefert die Sicherung, falls es die Datei schon gab und sie zu ändern war
fn write(file: &Path, soll: &Soll) -> Result<Option<PathBuf>, String> {
    let cannot = |e: std::io::Error| told(file, format!("Die Datei lässt sich nicht schreiben: {e}"));
    let Some(old) = read(file)? else {
        let text = serde_json::to_string_pretty(&json!({ SERVERS: { NAME: soll.value() } })).expect("JSON") + "\n";
        // nie über eine Datei, die inzwischen entstanden ist
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(file).map_err(cannot)?;
        std::io::Write::write_all(&mut f, text.as_bytes()).map_err(cannot)?;
        return Ok(None);
    };
    let Some(new) = with_entry(&old, soll).map_err(|e| told(file, e))? else { return Ok(None) };
    let backup = backup_name(file);
    std::fs::copy(file, &backup).map_err(|e| told(file, format!("Die Sicherung ließ sich nicht anlegen, geändert wurde nichts: {e}")))?;
    // Ein Verweis bleibt ein Verweis: ersetzt wird die Datei, auf die er zeigt
    let target = if file.is_symlink() { std::fs::canonicalize(file).map_err(cannot)? } else { file.to_path_buf() };
    let part = target.with_extension(format!("json.{NAME}.tmp"));
    // Kopieren nimmt die Rechte der Datei mit
    let done = std::fs::copy(&target, &part).and_then(|_| std::fs::write(&part, &new)).map_err(cannot).and_then(|()| {
        // Claude kann die Datei inzwischen selbst geändert haben
        if [&backup, &target].iter().any(|p| std::fs::read(p).ok().as_deref() != Some(old.as_bytes())) {
            return Err(told(file, "Die Datei wurde gerade von einem anderen Programm geändert. Bitte versuche es noch einmal."));
        }
        std::fs::rename(&part, &target).map_err(cannot)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&backup);
    }
    done.map(|()| Some(backup))
}

fn backup_name(file: &Path) -> PathBuf {
    let name = format!("{FILE}.sicherung-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let mut path = file.with_file_name(&name);
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = file.with_file_name(format!("{name}-{n}"));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Dir {
            let d = std::env::temp_dir().join(format!("rm-eintrag-{}", crate::model::new_id()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        /// Ordner der Desktop-App: gewöhnlich und Store-Fassung
        fn plain(&self) -> PathBuf {
            self.0.join("Roaming").join("Claude")
        }
        fn store(&self) -> PathBuf {
            self.0.join("Local/Packages/Claude_abc/LocalCache/Roaming/Claude")
        }
        fn put(&self, dir: &Path, text: &str) -> PathBuf {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(FILE), text).unwrap();
            dir.join(FILE)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn cli() -> PathBuf {
        std::env::temp_dir().join("Mein \"Ordner\" ä").join("cli.exe")
    }
    fn soll() -> Soll {
        Soll::new(&cli(), None).unwrap()
    }
    fn names(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }
    fn text(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn vault_only_when_elsewhere() {
        assert_eq!(soll().value(), json!({ "command": cli(), "args": ["mcp"] }));
        let v = std::env::temp_dir().join("t.rmv");
        assert_eq!(Soll::new(&cli(), Some(&v)).unwrap().value()["args"], json!(["--vault", v, "mcp"]));
    }

    /// Alles andere bleibt Zeichen für Zeichen stehen: Reihenfolge, Einrückung, Zeilenenden, große Zahlen, Schreibweisen
    #[test]
    fn other_entries_stay_as_they_are() {
        let s = soll();
        let entry = s.value().to_string();
        let old = "\u{feff}{\r\n  \"z\": 12345678901234567890123,\r\n  \"mcpServers\": {\r\n    \"b\": { \"command\": \"x\", \"env\": {\"K\": \"a\\\"},{\\\\\"} },\r\n    \"\\u0061\": {}\r\n  },\r\n  \"a\": [1.50, {\"mcpServers\": {}}]\r\n}\r\n";
        let new = with_entry(old, &s).unwrap().unwrap();
        assert_eq!(new, old.replace("\"\\u0061\": {}", &format!("\"\\u0061\": {{}},\r\n    \"remote-manager\": {entry}")));
        assert_eq!(with_entry(&new, &s).unwrap(), None, "ein zweites Mal ändert nichts");

        for (old, new) in [
            ("{}", format!("{{\"mcpServers\": {{\"remote-manager\":{entry}}}}}")),
            ("{\"mcpServers\":{}}", format!("{{\"mcpServers\":{{\"remote-manager\": {entry}}}}}")),
            ("{\n\t\"x\": null\n}", format!("{{\n\t\"x\": null,\n\t\"mcpServers\": {{\"remote-manager\":{entry}}}\n}}")),
            // vorhandener Eintrag mit anderem Programm
            ("{\"mcpServers\":{\"remote-manager\": {\"command\":\"alt\"} ,\"b\":1}}", format!("{{\"mcpServers\":{{\"remote-manager\": {entry} ,\"b\":1}}}}")),
            // doppelt: es zählt der letzte
            ("{\"mcpServers\":1,\"mcpServers\":{\"b\":2}}", format!("{{\"mcpServers\":1,\"mcpServers\":{{\"b\":2,\"remote-manager\": {entry}}}}}")),
        ] {
            assert_eq!(with_entry(old, &s).unwrap().as_deref(), Some(new.as_str()), "{old}");
        }
    }

    #[test]
    fn broken_files_stay_untouched() {
        for bad in ["", "{", "{\"a\": \"geheim\",}", "// x\n{}", "[]", "{\"mcpServers\": []}", "{\"mcpServers\": null}"] {
            let d = Dir::new();
            let good = d.put(&d.plain(), "{\"a\":1}");
            let broken = d.put(&d.store(), bad);
            let orte = Orte::within(&d.0);
            assert_eq!(orte.desktop(&soll()), Lage::Broken, "{bad}");
            let e = orte.enter_desktop(&soll()).unwrap_err();
            assert!(e.contains(FILE) && !e.contains("geheim"), "{e}");
            assert_eq!((text(&good).as_str(), text(&broken).as_str()), ("{\"a\":1}", bad), "auch die heile Datei bleibt");
            assert_eq!((names(&d.plain()), names(&d.store())), (1, 1), "keine Sicherung, kein Rest");
        }
    }

    #[test]
    fn enters_everywhere_with_backup() {
        let d = Dir::new();
        let s = soll();
        assert_eq!(Orte::within(&d.0).desktop(&s), Lage::Absent);
        assert!(Orte::within(&d.0).enter_desktop(&s).unwrap_err().contains("nicht gefunden"));

        let (a, b) = (d.put(&d.plain(), "{\"a\":1}"), d.store().join(FILE));
        std::fs::create_dir_all(d.store()).unwrap();
        let orte = Orte::within(&d.0);
        assert_eq!(orte.desktop(&s), Lage::Missing);
        let saved = orte.enter_desktop(&s).unwrap();
        assert_eq!(saved.iter().map(|p| text(p)).collect::<Vec<_>>(), ["{\"a\":1}"], "neue Dateien brauchen keine Sicherung");
        assert_eq!((orte.desktop(&s), look(&a, &s), look(&b, &s)), (Lage::Entered, Lage::Entered, Lage::Entered));
        assert_eq!((names(&d.plain()), names(&d.store())), (2, 1));
        assert!(orte.enter_desktop(&s).unwrap().is_empty() && names(&d.plain()) == 2, "schon eingetragen: keine weitere Sicherung");

        // anderer Tresor: ersetzen, wieder mit Sicherung, auch in derselben Sekunde
        let other = Soll::new(&cli(), Some(&d.0.join("t.rmv"))).unwrap();
        assert_eq!(orte.desktop(&other), Lage::Other);
        assert_eq!(orte.enter_desktop(&other).unwrap().len(), 2);
        assert_eq!((orte.desktop(&other), names(&d.plain())), (Lage::Entered, 3));
    }

    /// Beide Wege führen zu derselben Datei: einmal geändert, eine Sicherung
    #[cfg(unix)]
    #[test]
    fn same_file_on_both_ways() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        for whole_folder in [true, false] {
            let d = Dir::new();
            let real = d.put(&d.plain(), "{\"a\":1}");
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
            let store = d.store();
            std::fs::create_dir_all(store.parent().unwrap()).unwrap();
            if whole_folder {
                symlink(d.plain(), &store).unwrap();
            } else {
                std::fs::create_dir(&store).unwrap();
                symlink(&real, store.join(FILE)).unwrap();
            }
            // erst über den Verweis
            let mut orte = Orte::within(&d.0);
            orte.desktop.reverse();
            assert_eq!(orte.enter_desktop(&soll()).unwrap().len(), 1);
            assert_eq!(orte.desktop(&soll()), Lage::Entered);
            assert!(whole_folder || store.join(FILE).is_symlink(), "der Verweis bleibt");
            assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn claude_code_is_only_read() {
        let d = Dir::new();
        let (orte, s) = (Orte::within(&d.0), soll());
        assert_eq!(orte.code(&s), Lage::Absent);
        let put = |v: Value| std::fs::write(d.0.join(".claude.json"), v.to_string()).unwrap();
        put(json!({ "projects": { "x": { "mcpServers": { NAME: s.value() } } } }));
        assert_eq!(orte.code(&s), Lage::Missing, "nur für ein Projekt eingetragen");
        put(json!({ "mcpServers": { NAME: { "type": "stdio", "command": cli(), "args": ["mcp"], "env": {} } } }));
        assert_eq!(orte.code(&s), Lage::Entered);
        put(json!({ "mcpServers": { NAME: { "command": "woanders", "args": ["mcp"] } } }));
        assert_eq!(orte.code(&s), Lage::Other);
    }
}
