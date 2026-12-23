//! Dateien übertragen: Teil der Schnittstelle in `viewer.rs`. Übertragen, Nachfragen und Prüfen der Namen macht der Kern
//! (`client/io_loop.rs`, `libs/base/src/fs`); hier stehen Aufträge, Ordnerlisten und Rückfragen für die Oberfläche.
//!
//! Alles, was die Gegenstelle nennt (Namen, Größen, Pfade), gilt als nicht vertrauenswürdig: Lokale Ziele entstehen nur aus geprüften
//! Namen unterhalb des Ordners, den der Nutzer gewählt hat.
use super::{lock, Screen, Shared, Viewer};
use crate::client::{Data, FileManager};
use base::fs;
use base::message_proto::{FileAction, FileEntry, FileType, Message, ReadEmptyDirs, ReadEmptyDirsResponse};
use hbb_common::get_version_number;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// Ab dieser Version nennt die Gegenstelle leere Unterordner
const EMPTY_DIRS_SINCE: &str = "1.3.3";
/// So weit darf eine Gegenstelle über die angekündigte Größe hinausgehen (Dateien können während der Übertragung wachsen)
const GROWTH: u64 = 64 * 1024 * 1024;
/// So viele leere Unterordner legt ein Auftrag höchstens an
const MAX_EMPTY_DIRS: usize = 10_000;
/// Fertige Aufträge, die in der Liste bleiben
const KEEP: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Drive,
    Dir,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// Verknüpfung (symbolischer Link)
    pub link: bool,
    pub hidden: bool,
    pub size: u64,
    /// Sekunden seit 1970, 0 = unbekannt
    pub modified: u64,
}

impl Entry {
    fn from(e: &FileEntry) -> Option<Entry> {
        let (kind, link) = match e.entry_type.enum_value().ok()? {
            FileType::Dir => (EntryKind::Dir, false),
            FileType::DirLink => (EntryKind::Dir, true),
            FileType::DirDrive => (EntryKind::Drive, false),
            FileType::File => (EntryKind::File, false),
            FileType::FileLink => (EntryKind::File, true),
        };
        Some(Entry { name: e.name.clone(), kind, link, hidden: e.is_hidden, size: e.size, modified: e.modified_time })
    }

    pub fn is_dir(&self) -> bool {
        self.kind != EntryKind::File
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub path: String,
    pub entries: Vec<Entry>,
}

/// Schreibweise der Pfade auf einer Seite
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paths {
    pub windows: bool,
}

impl Paths {
    pub fn local() -> Self {
        Paths { windows: cfg!(windows) }
    }

    /// Unter Windows zeigt „/“ die Laufwerke
    pub fn join(self, dir: &str, name: &str) -> String {
        if !self.windows {
            return if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") };
        }
        if dir.is_empty() || dir == "/" {
            // Ohne „\“ meinte „C:“ den aktuellen Ordner des Laufwerks
            return if is_drive(name) { format!("{name}\\") } else { name.to_string() };
        }
        if dir.ends_with(['\\', '/']) { format!("{dir}{name}") } else { format!("{dir}\\{name}") }
    }

    /// Übergeordneter Ordner; None = ganz oben
    pub fn parent(self, path: &str) -> Option<String> {
        if !self.windows {
            let p = path.trim_end_matches('/');
            let at = p.rfind('/')?;
            return Some(if at == 0 { "/".into() } else { p[..at].to_string() });
        }
        let p = path.trim_end_matches(['\\', '/']);
        if p.is_empty() {
            return None;
        }
        // Freigabe \\rechner\name: darüber gibt es keinen Ordner, der sich lesen ließe
        if p.starts_with("\\\\") && p[2..].split('\\').count() <= 2 {
            return Some("/".into());
        }
        match p.rfind(['\\', '/']) {
            Some(at) if is_drive(&p[..at]) => Some(format!("{}\\", &p[..at])),
            Some(at) => Some(p[..at].to_string()),
            None => Some("/".into()),
        }
    }
}

/// Unsichtbare Zeichen, mit denen „exe.fdp“ wie „pdf.exe“ aussieht
fn turns_text(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Name zum Anzeigen: Unsichtbares und Steuerzeichen werden sichtbar
pub fn shown_name(name: &str) -> String {
    name.chars().map(|c| if c.is_control() || turns_text(c) { '\u{fffd}' } else { c }).collect()
}

fn is_drive(name: &str) -> bool {
    matches!(name.as_bytes(), [d, b':'] if d.is_ascii_alphabetic())
}

/// Darf eine Datei oder ein Ordner auf diesem Rechner so heißen? Der Kern prüft Übertragenes selbst noch einmal.
pub fn name_problem(name: &str) -> Option<&'static str> {
    name_problem_for(name, cfg!(windows))
}

fn name_problem_for(name: &str, windows: bool) -> Option<&'static str> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.chars().any(|c| c.is_control()) {
        return Some("Dieser Name ist nicht erlaubt.");
    }
    if name.chars().any(turns_text) {
        return Some("Der Name enthält unsichtbare Zeichen, die die Schreibrichtung ändern. So lässt sich die echte Dateiendung verbergen.");
    }
    if !windows {
        return None;
    }
    if name.contains(['\\', ':', '<', '>', '"', '|', '?', '*']) {
        return Some("Unter Windows darf ein Name keines dieser Zeichen enthalten: \\ / : * ? \" < > |");
    }
    if name.ends_with(['.', ' ']) {
        return Some("Unter Windows darf ein Name nicht mit Punkt oder Leerzeichen enden.");
    }
    fs::download::reserved_name(name).then_some("Diesen Namen hat Windows für Geräte reserviert.")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// vom Gerät auf diesen PC
    Download,
    Upload,
    /// Löschen, Anlegen und Umbenennen am Gerät
    Delete,
    Create,
    Rename,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Done,
    /// Datei gab es schon und sie wurde nicht ersetzt
    Skipped,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: i32,
    pub kind: JobKind,
    /// Name für die Anzeige
    pub name: String,
    pub state: JobState,
    /// Anzahl der Dateien und Bytes; None, solange die Liste fehlt
    pub files: Option<usize>,
    pub total: u64,
    pub done: u64,
    /// Bytes je Sekunde
    pub speed: f64,
    /// Fehler bei einzelnen Dateien eines Ordners (Löschen)
    pub errors: usize,
    from: String,
    to: String,
    dir: bool,
    /// Die leeren Unterordner sind angefragt und noch nicht genannt
    empty_dirs: bool,
    /// noch zu löschende Dateien, letzte zuerst; danach der Ordner selbst
    queue: Vec<String>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.state == JobState::Running
    }

    /// Kopie für die Anzeige, ohne die womöglich lange Liste der noch zu löschenden Dateien
    fn shown(&self) -> Job {
        Job { name: self.name.clone(), state: self.state.clone(), from: String::new(), to: String::new(), queue: Vec::new(), ..*self }
    }

    fn end(&mut self, state: JobState) {
        if self.running() {
            if state == JobState::Done {
                self.done = self.total;
            }
            self.state = state;
            self.speed = 0.0;
            self.queue = Vec::new();
        }
    }
}

/// Eine Datei gibt es am Ziel schon
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub job: i32,
    /// vorhandene Datei am Ziel
    pub path: String,
    /// Größe und Änderungszeit stimmen überein
    pub identical: bool,
    pub upload: bool,
    file_num: i32,
}

#[derive(Default)]
pub(super) struct Files {
    listing: Option<Result<Listing, String>>,
    jobs: Vec<Job>,
    questions: VecDeque<Question>,
}

impl Files {
    fn job(&mut self, id: i32) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id && j.running())
    }

    /// Verbindung weg: Was lief, läuft nicht mehr
    pub(super) fn disconnected(&mut self) {
        self.questions.clear();
        for j in &mut self.jobs {
            j.end(JobState::Failed("Die Verbindung wurde getrennt.".into()));
        }
    }
}

fn message(set: impl FnOnce(&mut FileAction)) -> Data {
    let (mut action, mut msg) = (FileAction::new(), Message::new());
    set(&mut action);
    msg.set_file_action(action);
    Data::Message(msg)
}

fn remove_dir(id: i32, path: &str) -> Data {
    Data::RemoveDir((id, path.to_string()))
}

/// Leere Unterordner, die beim Übertragen von Dateien nicht von selbst entstehen: `path` unterhalb von `root`, als Teile
fn below<'a>(root: &str, path: &'a str) -> Option<Vec<&'a str>> {
    let sep = ['/', '\\'];
    let rest = path.strip_prefix(root.trim_end_matches(sep))?;
    if !rest.is_empty() && !rest.starts_with(sep) {
        return None;
    }
    Some(rest.split(sep).filter(|p| !p.is_empty()).collect())
}

/// Ordner der Gegenstelle hier anlegen – mit denselben Prüfungen wie für Dateien
fn make_local_dir(base: &str, parts: &[&str]) -> Result<(), String> {
    if let Some(p) = parts.iter().find_map(|p| name_problem(p)) {
        return Err(p.into());
    }
    let base = PathBuf::from(base);
    if std::fs::symlink_metadata(&base).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Der Zielordner ist eine Verknüpfung.".into());
    }
    let dir = fs::join_validated_path(&base, &parts.join("/")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())
}

// ---------- Rückmeldungen des Kerns ----------

impl Screen {
    fn job(&self, id: i32, f: impl FnOnce(&mut Job) -> Vec<Data>) -> bool {
        let mut files = lock(&self.s.files);
        let Some(send) = files.job(id).map(f) else { return false };
        drop(files);
        for d in send {
            self.s.send(d);
        }
        self.wake();
        true
    }

    fn drop_questions(&self, id: i32) {
        lock(&self.s.files).questions.retain(|q| q.job != id);
    }

    pub(super) fn folder(&self, id: i32, entries: &[FileEntry], path: String) {
        if id <= 0 {
            let entries = entries.iter().filter_map(Entry::from).collect();
            lock(&self.s.files).listing = Some(Ok(Listing { path, entries }));
            return self.wake();
        }
        let old = get_version_number(&lock(&self.s.status).version) < get_version_number(EMPTY_DIRS_SINCE);
        let sep = if self.s.peer_paths().windows { "\\" } else { "/" };
        self.job(id, |j| {
            j.files = Some(entries.len());
            match j.kind {
                JobKind::Delete => {
                    j.total = entries.len() as u64;
                    let dir = j.from.trim_end_matches(['/', '\\']);
                    // Der Kern hat unter Linux „\“ in „/“ verwandelt; Windows versteht beides
                    j.queue = entries.iter().rev().map(|e| format!("{dir}{sep}{}", e.name)).collect();
                    vec![next_removal(j)]
                }
                JobKind::Download if j.dir && !old => {
                    j.total = entries.iter().fold(0, |n, e| n.saturating_add(e.size));
                    j.empty_dirs = true;
                    vec![message(|a| a.set_read_empty_dirs(ReadEmptyDirs { path: j.from.clone(), include_hidden: true, ..Default::default() }))]
                }
                _ => {
                    j.total = entries.iter().fold(0, |n, e| n.saturating_add(e.size));
                    Vec::new()
                }
            }
        });
    }

    pub(super) fn empty_dirs(&self, res: &ReadEmptyDirsResponse) {
        // Die Antwort nennt keine Nummer, nur den Ordner. Es zählt genau eine je Auftrag.
        let mut files = lock(&self.s.files);
        let Some(j) = files.jobs.iter_mut().find(|j| j.empty_dirs && j.from == res.path) else { return };
        j.empty_dirs = false;
        if matches!(j.state, JobState::Cancelled | JobState::Failed(_)) {
            return;
        }
        let (id, to) = (j.id, j.to.clone());
        drop(files);
        let mut failed = res.empty_dirs.len().saturating_sub(MAX_EMPTY_DIRS);
        for d in res.empty_dirs.iter().take(MAX_EMPTY_DIRS) {
            failed += below(&res.path, &d.path).ok_or(String::new()).and_then(|parts| make_local_dir(&to, &parts)).is_err() as usize;
        }
        if let Some(j) = lock(&self.s.files).jobs.iter_mut().find(|j| j.id == id) {
            j.errors += failed;
        }
        self.wake();
    }

    pub(super) fn progress(&self, id: i32, speed: f64, finished: f64) {
        self.job(id, |j| {
            (j.speed, j.done) = (speed, finished as u64);
            // Mehr als angekündigt: nicht zulassen, dass eine Gegenstelle die Platte füllt
            if j.kind == JobKind::Download && j.files.is_some() && j.done > j.total.saturating_mul(2).saturating_add(GROWTH) {
                j.end(JobState::Failed("Das Gerät hat weit mehr geschickt als angekündigt. Die Übertragung wurde abgebrochen.".into()));
                return vec![Data::CancelJob(id)];
            }
            Vec::new()
        });
    }

    pub(super) fn finished(&self, id: i32, error: Option<String>) {
        if id <= 0 {
            if let Some(e) = error {
                lock(&self.s.files).listing = Some(Err(e));
                self.wake();
            }
            return;
        }
        self.job(id, |j| {
            if j.kind == JobKind::Delete && j.files.is_some() && j.dir {
                j.errors += error.is_some() as usize;
                if j.done < j.total {
                    j.done += 1;
                    return vec![next_removal(j)];
                }
                // Der Kern der Gegenstelle meldet auch dann Erfolg, wenn der Ordner nicht leer wurde
                j.end(if j.errors == 0 { JobState::Done } else { JobState::Failed(format!("{} Dateien ließen sich nicht löschen.", j.errors)) });
                return Vec::new();
            }
            j.end(match error.as_deref() {
                // Der Kern meldet Erfolg, sobald das Gerät „fertig“ sagt – auch ohne je eine Dateiliste
                None if j.kind == JobKind::Download && j.files.is_none() => JobState::Failed("Das Gerät hat nichts geschickt.".into()),
                None => JobState::Done,
                Some("skipped") => JobState::Skipped,
                Some(e) => JobState::Failed(super::explain(e)),
            });
            Vec::new()
        });
        if !lock(&self.s.files).jobs.iter().any(|j| j.id == id && j.running()) {
            self.drop_questions(id);
        }
    }

    pub(super) fn exists(&self, id: i32, file_num: i32, path: String, upload: bool, identical: bool) {
        let mut files = lock(&self.s.files);
        let known = files.questions.iter().any(|q| (q.job, q.file_num) == (id, file_num));
        if files.job(id).is_some() && !known {
            files.questions.push_back(Question { job: id, path, identical, upload, file_num });
        }
        drop(files);
        self.wake();
    }
}

fn next_removal(j: &mut Job) -> Data {
    match j.queue.pop() {
        Some(path) => Data::RemoveFile((j.id, path, j.done as i32, true)),
        None => remove_dir(j.id, &j.from),
    }
}

impl Shared {
    pub(super) fn peer_paths(&self) -> Paths {
        Paths { windows: lock(&self.status).platform == "Windows" }
    }
}

// ---------- Aufträge ----------

impl Viewer {
    /// Schreibweise der Pfade am Gerät
    pub fn peer_paths(&self) -> Paths {
        self.shared().peer_paths()
    }

    /// Ordner am Gerät lesen; die Antwort kommt über [`Self::take_listing`]. Leer = Benutzerordner
    pub fn read_remote_dir(&self, path: &str, hidden: bool) {
        self.session.read_remote_dir(path.to_string(), hidden);
    }

    pub fn take_listing(&self) -> Option<Result<Listing, String>> {
        lock(&self.shared().files).listing.take()
    }

    pub fn jobs(&self) -> Vec<Job> {
        lock(&self.shared().files).jobs.iter().map(Job::shown).collect()
    }

    pub fn clear_finished(&self) {
        lock(&self.shared().files).jobs.retain(Job::running);
    }

    fn add(&self, kind: JobKind, name: &str, from: String, to: String, dir: bool) -> i32 {
        let id = fs::get_next_job_id();
        let mut files = lock(&self.shared().files);
        while files.jobs.len() >= KEEP {
            let Some(old) = files.jobs.iter().position(|j| !j.running()) else { break };
            files.jobs.remove(old);
        }
        files.jobs.push(Job { id, kind, name: name.into(), state: JobState::Running, files: None, total: 0, done: 0, speed: 0.0, errors: 0, from, to, dir, empty_dirs: false, queue: Vec::new() });
        id
    }

    /// Datei oder Ordner (samt Inhalt) vom Gerät holen. Verknüpfungen innerhalb von Ordnern überträgt RustDesk nicht.
    pub fn download(&self, remote_dir: &str, entry: &Entry, local_dir: &str) -> Result<(), String> {
        if let Some(p) = name_problem(&entry.name) {
            return Err(format!("„{}“ lässt sich hier nicht speichern. {p}", entry.name));
        }
        // Unter Windows steht „/“ für die Liste der Laufwerke
        if entry.kind == EntryKind::Drive || !Path::new(local_dir).is_absolute() || !Path::new(local_dir).is_dir() {
            return Err("Bitte auf diesem PC zuerst einen Ordner öffnen.".into());
        }
        let from = self.peer_paths().join(remote_dir, &entry.name);
        let to = Paths::local().join(local_dir, &entry.name);
        self.not_twice(false, &to)?;
        let id = self.add(JobKind::Download, &entry.name, from.clone(), to.clone(), entry.is_dir());
        // Versteckte Dateien gehören zum Ordner: sonst fehlten sie in der Kopie, ohne dass es jemand merkt
        self.session.send_files(id, 0, from, to, 0, true, true);
        Ok(())
    }

    /// Datei oder Ordner (samt Inhalt) zum Gerät schicken
    pub fn upload(&self, local_dir: &str, entry: &Entry, remote_dir: &str) -> Result<(), String> {
        let peer = self.peer_paths();
        if let Some(p) = name_problem_for(&entry.name, peer.windows) {
            return Err(format!("„{}“ lässt sich am Gerät nicht speichern. {p}", entry.name));
        }
        if entry.kind == EntryKind::Drive || remote_dir.is_empty() || (peer.windows && remote_dir == "/") {
            return Err("Bitte am Gerät zuerst einen Ordner öffnen.".into());
        }
        let from = Paths::local().join(local_dir, &entry.name);
        let to = peer.join(remote_dir, &entry.name);
        self.not_twice(true, &to)?;
        let id = self.add(JobKind::Upload, &entry.name, from.clone(), to.clone(), entry.is_dir());
        if entry.is_dir() {
            // Leere Ordner überträgt der Kern nicht. Das Lesen kann dauern – nicht im Zeichen-Thread
            let (session, from, to) = (self.session.clone(), from.clone(), to.clone());
            std::thread::spawn(move || {
                for d in fs::get_empty_dirs_recursive(&from, true).unwrap_or_default() {
                    if let Some(parts) = below(&from, &d.path) {
                        let dir = parts.iter().fold(to.clone(), |dir, part| peer.join(&dir, part));
                        session.create_dir(fs::get_next_job_id(), dir, true);
                    }
                }
            });
        }
        self.session.send_files(id, 0, from, to, 0, true, false);
        Ok(())
    }

    /// Zwei gleichzeitige Übertragungen mit demselben Ziel schrieben in dieselbe Datei
    fn not_twice(&self, upload: bool, to: &str) -> Result<(), String> {
        let known = lock(&self.shared().files).jobs.iter().any(|j| j.running() && j.to == to && (j.kind == JobKind::Upload) == upload);
        if known { Err("Zu diesem Ziel läuft schon eine Übertragung.".into()) } else { Ok(()) }
    }

    /// Am Gerät löschen, Ordner samt Inhalt. Die Rückfrage stellt die Oberfläche.
    pub fn delete_remote(&self, dir: &str, entry: &Entry) {
        if entry.kind == EntryKind::Drive {
            return;
        }
        let path = self.peer_paths().join(dir, &entry.name);
        // Eine Verknüpfung auf einen Ordner: nur sie selbst, nicht was dahinter liegt
        let whole = entry.kind == EntryKind::Dir && !entry.link;
        let id = self.add(JobKind::Delete, &entry.name, path.clone(), String::new(), whole);
        if whole {
            self.session.remove_dir_all(id, path, true, true);
        } else {
            self.session.remove_file(id, path, 0, true);
        }
    }

    pub fn create_remote_dir(&self, dir: &str, name: &str) -> Result<(), String> {
        let peer = self.peer_paths();
        if let Some(p) = name_problem_for(name, peer.windows) {
            return Err(p.into());
        }
        let path = peer.join(dir, name);
        let id = self.add(JobKind::Create, name, path.clone(), String::new(), true);
        self.session.create_dir(id, path, true);
        Ok(())
    }

    pub fn rename_remote(&self, dir: &str, old: &str, new: &str) -> Result<(), String> {
        let peer = self.peer_paths();
        if let Some(p) = name_problem_for(new, peer.windows) {
            return Err(p.into());
        }
        let path = peer.join(dir, old);
        let id = self.add(JobKind::Rename, &format!("{old} in {new}"), path.clone(), String::new(), false);
        self.session.rename_file(id, path, new.to_string(), true);
        Ok(())
    }

    pub fn cancel_job(&self, id: i32) {
        self.session.cancel_job(id);
        let mut files = lock(&self.shared().files);
        files.questions.retain(|q| q.job != id);
        if let Some(j) = files.job(id) {
            j.end(JobState::Cancelled);
        }
    }

    /// Älteste offene Nachfrage
    pub fn question(&self) -> Option<Question> {
        lock(&self.shared().files).questions.front().cloned()
    }

    /// Antwort auf [`Self::question`]; `all` = für den Rest dieses Auftrags merken
    pub fn answer(&self, q: &Question, replace: bool, all: bool) {
        lock(&self.shared().files).questions.retain(|o| o != q);
        self.session.set_confirm_override_file(q.job, q.file_num, replace, all, q.upload);
    }
}

// ---------- dieser PC ----------

/// Ordner auf diesem PC lesen; leer = Benutzerordner
pub fn read_local_dir(path: &str, hidden: bool) -> Result<Listing, String> {
    let path = if path.is_empty() { fs::get_home_as_string() } else { path.to_string() };
    let dir = fs::read_dir(Path::new(&path), hidden).map_err(|e| e.to_string())?;
    Ok(Listing { path: dir.path, entries: dir.entries.iter().filter_map(Entry::from).collect() })
}

/// Datei oder Ordner auf diesem PC löschen. Verknüpfungen werden entfernt, nicht verfolgt.
pub fn delete_local(dir: &str, entry: &Entry) -> Result<(), String> {
    if entry.kind == EntryKind::Drive || name_problem(&entry.name).is_some() {
        return Err("Das lässt sich hier nicht löschen.".into());
    }
    let path = Path::new(dir).join(&entry.name);
    // nicht auf die Liste verlassen: Sie kann älter sein als der Klick
    let kind = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?.file_type();
    if kind.is_dir() {
        return std::fs::remove_dir_all(&path).map_err(|e| e.to_string());
    }
    #[cfg(windows)]
    if std::os::windows::fs::FileTypeExt::is_symlink_dir(&kind) {
        return std::fs::remove_dir(&path).map_err(|e| e.to_string());
    }
    std::fs::remove_file(&path).map_err(|e| e.to_string())
}

pub fn create_local_dir(dir: &str, name: &str) -> Result<(), String> {
    if let Some(p) = name_problem(name) {
        return Err(p.into());
    }
    std::fs::create_dir(Path::new(dir).join(name)).map_err(|e| e.to_string())
}

/// Umbenennen, ohne etwas zu ersetzen, das schon so heißt
pub fn rename_local(dir: &str, old: &str, new: &str) -> Result<(), String> {
    if let Some(p) = name_problem(old).or(name_problem(new)) {
        return Err(p.into());
    }
    let (from, to) = (Path::new(dir).join(old), Path::new(dir).join(new));
    // Nur Groß- und Kleinschreibung geändert: Unter Windows ist das dieselbe Datei
    if std::fs::symlink_metadata(&to).is_ok() && !(cfg!(windows) && old.to_lowercase() == new.to_lowercase()) {
        return Err(format!("„{new}“ gibt es schon."));
    }
    std::fs::rename(from, to).map_err(|e| e.to_string())
}

#[cfg(feature = "selbsttest")]
pub mod selbsttest {
    use super::*;

    fn job(kind: JobKind, dir: bool, from: &str, to: &str) -> Job {
        Job { id: 7, kind, name: "x".into(), state: JobState::Running, files: None, total: 0, done: 0, speed: 0.0, errors: 0, from: from.into(), to: to.into(), dir, empty_dirs: false, queue: Vec::new() }
    }

    fn screen(j: Job) -> (Screen, hbb_common::tokio::sync::mpsc::UnboundedReceiver<Data>) {
        let v = Screen::default();
        let (tx, rx) = hbb_common::tokio::sync::mpsc::unbounded_channel();
        *v.s.sender.write().unwrap() = Some(std::sync::Arc::new(std::sync::RwLock::new(Some(tx))));
        lock(&v.s.status).version = "1.5.5".into();
        lock(&v.s.files).jobs.push(j);
        (v, rx)
    }

    fn file(name: &str, size: u64) -> FileEntry {
        FileEntry { name: name.into(), size, entry_type: FileType::File.into(), ..Default::default() }
    }

    fn state(v: &Screen) -> JobState {
        lock(&v.s.files).jobs[0].state.clone()
    }

    pub fn pfade() {
        let (w, l) = (Paths { windows: true }, Paths { windows: false });
        assert_eq!((l.join("/", "a"), l.join("/a", "b")), ("/a".into(), "/a/b".into()));
        assert_eq!((l.parent("/a/b"), l.parent("/a"), l.parent("/")), (Some("/a".into()), Some("/".into()), None));
        assert_eq!((w.join("/", "C:"), w.join("C:\\", "x"), w.join("C:\\x", "y")), ("C:\\".into(), "C:\\x".into(), "C:\\x\\y".into()));
        assert_eq!((w.parent("C:\\x\\y"), w.parent("C:\\x"), w.parent("C:\\"), w.parent("/")), (Some("C:\\x".into()), Some("C:\\".into()), Some("/".into()), None));
        assert_eq!(w.parent("\\\\srv\\freigabe"), Some("/".into()));
        assert_eq!(w.parent("\\\\srv\\freigabe\\a"), Some("\\\\srv\\freigabe".into()));
        for bad in ["", ".", "..", "a/b", "a\0", "a\nb"] {
            assert!(name_problem_for(bad, false).is_some() && name_problem_for(bad, true).is_some(), "{bad:?}");
        }
        for bad in ["a\\b", "a:b", "CON", "con.txt", "nul", "COM1", "lpt9.log", "COM¹", "x.", "x ", "a?"] {
            assert!(name_problem_for(bad, true).is_some(), "{bad}");
        }
        assert!(name_problem_for("rechnung\u{202e}fdp.exe", false).is_some());
        assert_eq!(shown_name("a\u{202e}b\n"), "a\u{fffd}b\u{fffd}");
        for good in ["Übersicht 2026.pdf", "console", "COM10", ".profile", "a b"] {
            assert!(name_problem_for(good, true).is_none(), "{good}");
        }
        assert_eq!(below("/a", "/a/b/c"), Some(vec!["b", "c"]));
        assert_eq!(below("C:\\a\\", "C:\\a"), Some(vec![]));
        assert_eq!(below("/a", "/ab/c"), None);
    }

    /// Leere Ordner legt unser eigener Code an: nie außerhalb des Ziels, nie durch eine Verknüpfung
    pub fn leere_ordner_bleiben_im_ziel() {
        let root = std::env::temp_dir().join(format!("rmk-ordner-{}", std::process::id()));
        let (to, outside) = (root.join("ziel"), root.join("fremd"));
        std::fs::create_dir_all(&to).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, to.join("link")).unwrap();
        let (v, mut rx) = screen(job(JobKind::Download, true, "/fern/d", to.to_str().unwrap()));
        v.empty_dirs(&ReadEmptyDirsResponse { path: "/fern/d".into(), empty_dirs: vec![base::message_proto::FileDirectory { path: "/fern/d/ungefragt".into(), ..Default::default() }], ..Default::default() });
        assert!(!to.join("ungefragt").exists());
        v.folder(7, &[], "/fern/d".into());
        assert!(matches!(rx.try_recv(), Ok(Data::Message(_))));
        let dir = |p: &str| base::message_proto::FileDirectory { path: p.into(), ..Default::default() };
        let bad = ["/fern/d/../../fremd/a", "/etc/x", "/fern/dd/x", "/fern/d/link/a"];
        let mut all: Vec<_> = bad.iter().map(|p| dir(p)).collect();
        all.push(dir("/fern/d/gut/leer"));
        v.empty_dirs(&ReadEmptyDirsResponse { path: "/fern/d".into(), empty_dirs: all, ..Default::default() });
        assert!(to.join("gut/leer").is_dir());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), if cfg!(unix) { 2 } else { 3 });
        assert_eq!(lock(&v.s.files).jobs[0].errors, if cfg!(unix) { 4 } else { 3 });
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Ordner löschen: Datei für Datei, erst danach der Ordner; Fehler bleiben sichtbar
    pub fn loeschen_der_reihe_nach() {
        let (v, mut rx) = screen(job(JobKind::Delete, true, "/d", ""));
        v.folder(7, &[file("a", 1), file("u/b", 1)], "/d".into());
        assert!(matches!(rx.try_recv(), Ok(Data::RemoveFile((7, p, 0, true))) if p == "/d/a"));
        v.finished(7, None);
        assert!(matches!(rx.try_recv(), Ok(Data::RemoveFile((7, p, 1, true))) if p == "/d/u/b"));
        v.finished(7, Some("Permission denied".into()));
        assert!(matches!(rx.try_recv(), Ok(Data::RemoveDir((7, p))) if p == "/d"));
        v.finished(7, None);
        assert!(matches!(state(&v), JobState::Failed(e) if e.starts_with("1 Dateien")));
        // Der Ordner lässt sich nicht einmal lesen
        let (v, _rx) = screen(job(JobKind::Delete, true, "/d", ""));
        v.finished(7, Some("Permission denied".into()));
        assert!(matches!(state(&v), JobState::Failed(_)));
    }

    pub fn mehr_als_angekuendigt() {
        let (v, mut rx) = screen(job(JobKind::Download, false, "/a", "/tmp/a"));
        v.folder(7, &[file("", 1000)], "/a".into());
        v.progress(7, 1.0, 2000.0);
        assert_eq!(state(&v), JobState::Running);
        v.progress(7, 1.0, (GROWTH + 2001) as f64);
        assert!(matches!(state(&v), JobState::Failed(_)));
        assert!(matches!(rx.try_recv(), Ok(Data::CancelJob(7))));
    }

    pub fn rueckfragen() {
        let (v, _rx) = screen(job(JobKind::Download, false, "/a", "/tmp/a"));
        v.exists(8, 0, "/tmp/fremd".into(), false, false);
        assert!(lock(&v.s.files).questions.is_empty(), "nur zu eigenen Aufträgen");
        v.exists(7, 0, "/tmp/a".into(), false, true);
        assert_eq!(lock(&v.s.files).questions.len(), 1);
        v.finished(7, Some("skipped".into()));
        assert_eq!(state(&v), JobState::Skipped);
        assert!(lock(&v.s.files).questions.is_empty());
        // Ordnerliste und ihre Fehler gehören zu keinem Auftrag
        v.folder(0, &[file("a", 3)], "/x".into());
        assert_eq!(lock(&v.s.files).listing.take().unwrap().unwrap().entries.len(), 1);
        v.finished(0, Some("weg".into()));
        assert!(lock(&v.s.files).listing.take().unwrap().is_err());
    }

    pub fn dieser_pc() {
        let dir = std::env::temp_dir().join(format!("rmk-lokal-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("voll/tief")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        std::fs::write(dir.join("voll/tief/c"), "c").unwrap();
        let d = dir.to_str().unwrap();
        assert!(rename_local(d, "a.txt", "b.txt").is_err(), "nichts ersetzen");
        assert!(rename_local(d, "a.txt", "../a.txt").is_err() && create_local_dir(d, "../x").is_err());
        rename_local(d, "a.txt", "neu.txt").unwrap();
        create_local_dir(d, "ordner").unwrap();
        let list = read_local_dir(d, false).unwrap();
        let find = |n: &str| list.entries.iter().find(|e| e.name == n).cloned().unwrap();
        assert_eq!((find("neu.txt").size, find("ordner").kind), (1, EntryKind::Dir));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("voll"), dir.join("link")).unwrap();
            let link = read_local_dir(d, false).unwrap().entries.into_iter().find(|e| e.name == "link").unwrap();
            assert!(link.link && link.is_dir());
            delete_local(d, &link).unwrap();
            assert!(dir.join("voll/tief/c").exists() && !dir.join("link").exists(), "nur die Verknüpfung");
        }
        delete_local(d, &find("voll")).unwrap();
        delete_local(d, &find("neu.txt")).unwrap();
        assert!(!dir.join("voll").exists() && !dir.join("neu.txt").exists() && dir.join("b.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
