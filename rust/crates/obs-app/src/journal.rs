//! Journaux et rapports de plantage d'obs-rs-studio, à la manière d'OBS
//! (`obs-main.cpp`, `CrashHandler.cpp`).
//!
//! - Un journal par lancement dans `%APPDATA%\obs-rs-studio\logs`, nommé
//!   « AAAA-MM-JJ HH-MM-SS.txt » (`GenerateTimeDateFilename`), lignes
//!   « HH:MM:SS.mmm: message » (`LogStringChunk`), répétitions résumées
//!   (`too_many_repeated_entries`), au plus `MaxLogs` fichiers
//!   (`delete_oldest_file`).
//! - Rapports « Crash AAAA-MM-JJ HH-MM-SS.txt » dans `crashes` pour une
//!   panique ou une exception native (`main_crash_handler`), avec la
//!   question d'OBS : copier le rapport dans le presse-papiers.
//! - Envoi d'un journal ou du dernier rapport sur le service d'OBS
//!   (`UploadLog`, `CrashHandler::uploadLastCrashLog`) ; l'adresse du
//!   dernier rapport envoyé est gardée (`[CrashHandler]`).

use chrono::{DateTime, Local};
use obs_config::{Config, OpenType};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const UPLOAD_URL: &str = "https://obsproject.com/logs/upload";
pub const ANALYZER_URL: &str = "https://obsproject.com/tools/analyzer";
pub const PRIVACY_URL: &str = "https://obsproject.com/privacy-policy";

/// `#define MAX_REPEATED_LINES 30`
const MAX_REPEATED_LINES: u32 = 30;
/// `#define MAX_CHAR_VARIATION (255 * 3)`
const MAX_CHAR_VARIATION: i32 = 255 * 3;
/// `#define MAX_CRASH_REPORT_SIZE (200 * 1024)`
const MAX_CRASH_REPORT_SIZE: usize = 200 * 1024;

/// Dossiers de l'application : journaux et rapports.
#[derive(Clone, Debug)]
pub struct Journal {
    pub base: PathBuf,
    /// Journal de ce lancement (`currentLogFile`).
    pub current: Option<String>,
    /// Journal du lancement précédent (`lastLogFile`).
    pub last: Option<String>,
}

impl Journal {
    pub fn logs(&self) -> PathBuf {
        self.base.join("logs")
    }

    pub fn crashes(&self) -> PathBuf {
        self.base.join("crashes")
    }

    pub fn current_path(&self) -> Option<PathBuf> {
        self.current.as_ref().map(|f| self.logs().join(f))
    }

    pub fn last_path(&self) -> Option<PathBuf> {
        self.last.as_ref().map(|f| self.logs().join(f))
    }
}

static JOURNAL: OnceLock<Journal> = OnceLock::new();

/// Journal ouvert au démarrage (aucun pendant les tests).
pub fn get() -> Option<&'static Journal> {
    JOURNAL.get()
}

/// `%APPDATA%\obs-rs-studio`.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("obs-rs-studio"))
}

/// `GenerateTimeDateFilename("txt")`.
pub fn time_date_filename(t: &DateTime<Local>) -> String {
    t.format("%Y-%m-%d %H-%M-%S.txt").to_string()
}

/// `CurrentTimeString` : `%T` suivi des millisecondes.
fn current_time_string(t: &DateTime<Local>) -> String {
    t.format("%H:%M:%S%.3f").to_string()
}

/// `CurrentDateTimeString` : `%Y-%m-%d, %X`.
pub fn current_date_time_string(t: &DateTime<Local>) -> String {
    t.format("%Y-%m-%d, %H:%M:%S").to_string()
}

/// Jetons du lexer de base de libobs : suite de chiffres, suite de
/// lettres, ou un autre caractère ; les blancs sont sautés.
fn base_tokens(s: &str) -> impl Iterator<Item = (char, &str)> {
    let mut rest = s;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let first = rest.chars().next()?;
        let kind = if first.is_ascii_digit() {
            'd'
        } else if first.is_ascii_alphabetic() {
            'a'
        } else {
            'o'
        };
        let len = match kind {
            'd' => rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len()),
            'a' => rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len()),
            _ => first.len_utf8(),
        };
        let (tok, r) = rest.split_at(len);
        rest = r;
        Some((kind, tok))
    })
}

/// `convert_log_name` : « [Crash ]AAAA-MM-JJ HH-MM-SS… » en nombre
/// (chiffres mis bout à bout), 0 si le nom n'a pas cette forme.
pub fn convert_log_name(has_prefix: bool, name: &str) -> u64 {
    let mut t = base_tokens(name);
    if has_prefix && t.next().is_none_or(|(k, _)| k != 'a') {
        return 0;
    }
    let mut digits = String::new();
    for want in ['d', '-', 'd', '-', 'd', 'd', '-', 'd', '-', 'd'] {
        let Some((k, tok)) = t.next() else { return 0 };
        if want == 'd' {
            if k != 'd' {
                return 0;
            }
            digits.push_str(tok);
        } else if k != 'o' || tok != "-" {
            return 0;
        }
    }
    digits.parse().unwrap_or(0)
}

/// Fichiers d'un dossier dont le nom est daté, avec leur date.
fn dated_files(dir: &Path, has_prefix: bool) -> Vec<(u64, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let ts = convert_log_name(has_prefix, &name);
            (ts != 0).then_some((ts, name))
        })
        .collect()
}

/// `delete_oldest_file` : au-delà de `max` fichiers datés, le plus ancien
/// part (un seul, comme OBS).
pub fn delete_oldest_file(dir: &Path, has_prefix: bool, max: u64) {
    let files = dated_files(dir, has_prefix);
    if files.len() as u64 > max
        && let Some((_, name)) = files.iter().min_by_key(|(ts, _)| *ts)
    {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// `get_last_log` : le fichier le plus récent.
pub fn last_log(dir: &Path, has_prefix: bool) -> Option<String> {
    dated_files(dir, has_prefix).into_iter().max_by_key(|(ts, _)| *ts).map(|(_, n)| n)
}

/// `[General] MaxLogs` de `global.ini` (10 par défaut).
fn max_logs() -> u64 {
    crate::model::config_dir()
        .and_then(|d| Config::open(d.join("global.ini"), OpenType::Existing).ok())
        .and_then(|c| c.get_string("General", "MaxLogs").and_then(|v| v.trim().parse().ok()))
        .unwrap_or(10)
}

/// `sum_chars` : `char` signé de MSVC.
fn sum_chars(s: &str) -> i32 {
    s.bytes().map(|b| i32::from(b as i8)).sum()
}

/// État de `too_many_repeated_entries` : le même appel (fichier et ligne
/// tiennent lieu du pointeur de format d'OBS) ou le même texte.
#[derive(Default)]
pub struct Repeats {
    site: Option<(String, u32)>,
    sum: i32,
    len: usize,
    count: u32,
}

impl Repeats {
    /// Vrai si la ligne est de trop ; `summary` reçoit « Last log entry
    /// repeated… » quand une série se termine.
    pub fn too_many(&mut self, site: Option<(String, u32)>, text: &str, summary: &mut Option<u32>) -> bool {
        let new_sum = sum_chars(text);
        let new_len = text.len();
        if site.is_some() && self.site == site {
            if (new_sum - self.sum).abs() < MAX_CHAR_VARIATION {
                let r = self.count >= MAX_REPEATED_LINES;
                self.count += 1;
                return r;
            }
        } else if self.len == new_len && self.sum == new_sum {
            let r = self.count >= MAX_REPEATED_LINES;
            self.count += 1;
            return r;
        }
        if self.count > MAX_REPEATED_LINES {
            *summary = Some(self.count - MAX_REPEATED_LINES);
        }
        self.site = site;
        self.sum = new_sum;
        self.len = new_len;
        self.count = 0;
        false
    }
}

/// `LogStringChunk` : une ligne par fin de ligne, `\r` retiré.
pub fn write_chunk(w: &mut impl Write, time: &str, text: &str) -> std::io::Result<()> {
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        writeln!(w, "{time}: {line}")?;
    }
    Ok(())
}

/// Bibliothèques très bavardes : seuls leurs avertissements sont gardés.
fn noisy(target: &str) -> bool {
    ["wgpu", "naga", "eframe", "egui", "winit", "ureq", "rustls", "cpal", "zbus", "tracing", "calloop", "sctk"]
        .iter()
        .any(|p| target.starts_with(p))
}

struct FileLog {
    inner: Mutex<(File, Repeats)>,
}

impl log::Log for FileLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // `log_level <= LOG_INFO` (pas de `--verbose`).
        m.level() <= log::Level::Info && (m.level() <= log::Level::Warn || !noisy(m.target()))
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let text = r.args().to_string();
        let site = r.file().map(str::to_owned).zip(r.line());
        let now = Local::now();
        let Ok(mut g) = self.inner.lock() else { return };
        let (file, rep) = &mut *g;
        let mut summary = None;
        let skip = rep.too_many(site, &text, &mut summary);
        if let Some(n) = summary {
            let _ = writeln!(file, "{}: Last log entry repeated for {n} more lines", current_time_string(&now));
        }
        if !skip {
            let _ = write_chunk(file, &current_time_string(&now), &text);
        }
        let _ = file.flush();
    }

    fn flush(&self) {
        if let Ok(mut g) = self.inner.lock() {
            let _ = g.0.flush();
        }
    }
}

/// Description du système pour l'en-tête du journal et les rapports.
fn system_info() -> (String, String, u64, u64, usize, usize, u64) {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
    let s = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_frequency())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    let cpu = s.cpus().first().map(|c| c.brand().trim().to_owned()).unwrap_or_default();
    let speed = s.cpus().first().map(|c| c.frequency()).unwrap_or(0);
    let os = format!(
        "{} (build {})",
        System::long_os_version().unwrap_or_default(),
        System::kernel_version().unwrap_or_default()
    );
    (
        cpu,
        os,
        s.total_memory() / (1024 * 1024),
        s.available_memory() / (1024 * 1024),
        System::physical_core_count().unwrap_or(0),
        s.cpus().len(),
        speed,
    )
}

/// `GetVersionString`.
pub fn version_string() -> String {
    format!("{} (rust)", env!("CARGO_PKG_VERSION"))
}

/// Ouvre le journal de ce lancement (`create_log_file`) et écrit l'en-tête
/// d'OBS (date, version, processeur, mémoire, Windows).
pub fn init(base: PathBuf) -> Option<&'static Journal> {
    let logs = base.join("logs");
    std::fs::create_dir_all(&logs).ok()?;
    let last = last_log(&logs, false);
    let now = Local::now();
    let current = time_date_filename(&now);
    let file = File::create(logs.join(&current)).ok()?;
    delete_oldest_file(&logs, false, max_logs());
    let logger = FileLog { inner: Mutex::new((file, Repeats::default())) };
    log::set_boxed_logger(Box::new(logger)).ok()?;
    log::set_max_level(log::LevelFilter::Info);
    let j = JOURNAL.get_or_init(|| Journal { base, current: Some(current), last });
    let (cpu, os, total, free, phys, logical, speed) = system_info();
    log::info!("Current Date/Time: {}", current_date_time_string(&now));
    log::info!("Portable mode: false");
    log::info!("obs-rs-studio {} (64-bit, {})", version_string(), std::env::consts::OS);
    log::info!("---------------------------------");
    log::info!("CPU Name: {cpu}");
    log::info!("CPU Speed: {speed}MHz");
    log::info!("Physical Cores: {phys}, Logical Cores: {logical}");
    log::info!("Physical Memory: {total}MB Total, {free}MB Free");
    log::info!("Windows Version: {os}");
    Some(j)
}

// ------------------------------------------------------------ plantages

/// Écrit un rapport « Crash … .txt » (`main_crash_handler`).
pub fn write_crash(base: &Path, text: &str, now: &DateTime<Local>) -> Option<PathBuf> {
    let dir = base.join("crashes");
    std::fs::create_dir_all(&dir).ok()?;
    delete_oldest_file(&dir, true, max_logs());
    let path = dir.join(format!("Crash {}", time_date_filename(now)));
    let mut text = text.to_owned();
    if text.len() > MAX_CRASH_REPORT_SIZE {
        let mut cut = MAX_CRASH_REPORT_SIZE - 1;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Rapport d'OBS : cause, date, adresse, version, système, puis la pile.
pub fn crash_report(cause: &str, fault: &str, thread: &str, stack: &str, now: &DateTime<Local>) -> String {
    let (cpu, os, ..) = system_info();
    let mut s = String::new();
    let _ = writeln!(s, "{cause}");
    let _ = writeln!(s, "Date/Time: {}", current_date_time_string(now));
    let _ = writeln!(s, "Fault address: {fault}");
    let _ = writeln!(s, "obs-rs-studio version: {} (64-bit)", version_string());
    let _ = writeln!(s, "Windows version: {os}");
    let _ = writeln!(s, "CPU: {cpu}");
    let _ = writeln!(s);
    let _ = writeln!(s, "Thread {thread} (Crashed)");
    s.push_str(stack);
    s
}

/// `CRASH_MESSAGE` : propose de copier le rapport, qui reste enregistré.
fn crash_box(path: &Path, text: &str) {
    let msg = format!(
        "Oups, OBS a planté !\n\nVoulez-vous copier le rapport de plantage dans le presse-papiers ? \
         Il reste enregistré dans :\n\n{}",
        path.display()
    );
    let r = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("OBS a planté !")
        .set_description(msg)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    if r == rfd::MessageDialogResult::Yes
        && let Ok(mut c) = arboard::Clipboard::new()
    {
        let _ = c.set_text(text.to_owned());
    }
}

fn on_native(c: &obs_platform::crash::NativeCrash) {
    let Some(j) = get() else { return };
    let now = Local::now();
    let name = obs_platform::crash::exception_name(c.code);
    let cause = if name.is_empty() {
        format!("Unhandled exception: {:x}", c.code)
    } else {
        format!("Unhandled exception: {:x} ({name})", c.code)
    };
    let fault = match &c.module {
        Some((m, off)) => format!("{:X} ({m}+0x{off:X})", c.address),
        None => format!("{:X}", c.address),
    };
    let stack = std::backtrace::Backtrace::force_capture().to_string();
    let text = crash_report(&cause, &fault, "", &stack, &now);
    log::error!("{cause}");
    log::logger().flush();
    if let Some(p) = write_crash(&j.base, &text, &now) {
        crash_box(&p, &text);
    }
}

/// Paniques et exceptions natives : rapport écrit, noté dans le journal ;
/// la question d'OBS s'affiche quand le fil principal tombe (le programme
/// s'arrête), un fil secondaire ne laisse que le rapport.
pub fn install_crash_handlers() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let Some(j) = get() else { return };
        let now = Local::now();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let fault = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let thread = std::thread::current();
        let tname = thread.name().unwrap_or("").to_owned();
        let stack = std::backtrace::Backtrace::force_capture().to_string();
        let text = crash_report(&format!("Unhandled panic: {msg}"), &fault, &tname, &stack, &now);
        log::error!("Unhandled panic: {msg} ({fault})");
        log::logger().flush();
        if let Some(p) = write_crash(&j.base, &text, &now)
            && tname == "main"
        {
            crash_box(&p, &text);
        }
    }));
    obs_platform::crash::on_native_crash(on_native);
}

// ------------------------------------------------------------ envoi

/// `LogFileType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Current,
    Last,
    Crash,
}

/// Texte envoyé : l'en-tête d'OBS puis le fichier (`UploadLog`,
/// `buildCrashLogUploadContent`).
pub fn upload_body(kind: LogKind, content: &str, now: &DateTime<Local>) -> String {
    let when = current_date_time_string(now);
    let v = version_string();
    match kind {
        LogKind::Current => format!("OBS {v} log file uploaded at {when} (Active Log)\n\n{content}"),
        LogKind::Last => format!("OBS {v} log file uploaded at {when} (Complete Log)\n\n{content}"),
        LogKind::Crash => format!("OBS {v} crash file uploaded at {when}\n\n{content}"),
    }
}

/// `RemoteTextThread` puis `logUploadFinished` : adresse du fichier envoyé.
pub fn upload(url: &str, body: String) -> Result<String, String> {
    let mut resp = ureq::post(url)
        .header("User-Agent", "obs-rs-studio")
        .content_type("text/plain")
        .send(body)
        .map_err(|e| e.to_string())?;
    let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| "Une erreur est survenue lors du téléchargement du dernier journal de plantage. Veuillez réessayer plus tard.".to_owned())?;
    v.get("url").and_then(|u| u.as_str()).map(str::to_owned).ok_or_else(|| "Réponse sans adresse".to_owned())
}

/// `ReadLogFile` : le fichier, ou l'erreur d'OBS s'il manque ou est vide.
pub fn read_log(path: Option<&Path>) -> Result<String, String> {
    const NO_FILE: &str = "Aucun fichier à téléverser n'a été trouvé ou le fichier était vide.";
    let bytes = path.and_then(|p| std::fs::read(p).ok()).ok_or(NO_FILE)?;
    let s = String::from_utf8_lossy(&bytes).into_owned();
    if s.is_empty() { Err(NO_FILE.into()) } else { Ok(s) }
}

/// `[CrashHandler]` : dernier rapport envoyé et son adresse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrashState {
    pub file: Option<PathBuf>,
    pub url: Option<String>,
    pub time: i64,
}

fn crash_ini(base: &Path) -> PathBuf {
    base.join("plantages.ini")
}

impl CrashState {
    /// `updateCrashLogFromConfig`.
    pub fn load(base: &Path) -> Self {
        let Ok(c) = Config::open(crash_ini(base), OpenType::Existing) else { return Self::default() };
        Self {
            file: c.get_string("CrashHandler", "last_crash_log_file").filter(|s| !s.is_empty()).map(PathBuf::from),
            url: c.get_string("CrashHandler", "last_crash_log_url").filter(|s| !s.is_empty()).map(str::to_owned),
            time: c.get_int("CrashHandler", "last_crash_log_time"),
        }
    }

    /// `saveCrashLogToConfig`.
    pub fn save(&self, base: &Path) -> Result<(), String> {
        let mut c = Config::open(crash_ini(base), OpenType::Always).map_err(|e| format!("{e:?}"))?;
        let file = self.file.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        c.set_string("CrashHandler", "last_crash_log_file", &file);
        c.set_int("CrashHandler", "last_crash_log_time", self.time);
        c.set_string("CrashHandler", "last_crash_log_url", self.url.as_deref().unwrap_or(""));
        c.save_safe("tmp", None).map_err(|e| format!("{e:?}"))
    }

    /// `updateLocalCrashLogState` puis `hasNewCrashLog` : `None` sans aucun
    /// rapport, sinon vrai si le dernier rapport n'a pas encore d'adresse.
    pub fn refresh(&mut self, base: &Path) -> Option<bool> {
        *self = Self::load(base);
        let local = last_log(&base.join("crashes"), true).map(|n| base.join("crashes").join(n));
        if local.is_none() && self.file.is_none() {
            return None;
        }
        if local != self.file {
            self.file = local;
            self.url = None;
            return Some(true);
        }
        Some(self.url.is_none())
    }
}

/// `uploadLastCrashLog` : adresse déjà connue, ou envoi du dernier rapport
/// puis adresse retenue.
pub fn upload_crash(base: &Path, url: &str) -> Result<String, String> {
    let mut st = CrashState::default();
    let fresh = st.refresh(base);
    if fresh == Some(false)
        && let Some(u) = st.url.clone()
    {
        return Ok(u);
    }
    let content = read_log(st.file.as_deref())?;
    let now = Local::now();
    let link = upload(url, upload_body(LogKind::Crash, &content, &now))?;
    st.url = Some(link.clone());
    st.time = now.timestamp();
    st.save(base)?;
    Ok(link)
}

#[cfg(test)]
/// Serveur local qui répond comme le service d'OBS et garde le corps reçu.
pub(crate) fn fake_server() -> (String, std::thread::JoinHandle<String>) {
    use std::io::Read;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/logs/upload", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let body = loop {
            let n = s.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let t = String::from_utf8_lossy(&buf).into_owned();
            if let Some(i) = t.find("\r\n\r\n") {
                let len: usize = t[..i]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                if buf.len() >= i + 4 + len {
                    break t;
                }
            }
        };
        let reply = r#"{"url":"https://obsproject.com/logs/abc123"}"#;
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
        body
    });
    (url, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obs-rs-journal-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn noms_dates_comme_obs() {
        assert_eq!(convert_log_name(false, "2026-12-05 14-03-22.txt"), 20261205140322);
        assert_eq!(convert_log_name(true, "Crash 2026-12-05 14-03-22.txt"), 20261205140322);
        assert_eq!(convert_log_name(false, "Crash 2026-12-05 14-03-22.txt"), 0);
        assert_eq!(convert_log_name(false, "notes.md"), 0);
        assert_eq!(convert_log_name(false, "2026-12-05_14-03-22.txt"), 0);
        let t = Local::now();
        assert_ne!(convert_log_name(false, &time_date_filename(&t)), 0);
    }

    #[test]
    fn le_plus_ancien_part_au_dela_du_maximum() {
        let d = temp("purge");
        for n in ["2026-11-30 09-00-00.txt", "2026-12-04 21-15-02.txt", "2026-12-01 10-00-00.txt", "lisez-moi.txt"] {
            std::fs::write(d.join(n), "x").unwrap();
        }
        delete_oldest_file(&d, false, 3);
        assert!(d.join("2026-11-30 09-00-00.txt").exists());
        delete_oldest_file(&d, false, 2);
        assert!(!d.join("2026-11-30 09-00-00.txt").exists());
        assert!(d.join("lisez-moi.txt").exists());
        assert_eq!(last_log(&d, false).as_deref(), Some("2026-12-04 21-15-02.txt"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn lignes_et_repetitions() {
        let mut out = Vec::new();
        write_chunk(&mut out, "10:00:00.000", "a\r\nb").unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "10:00:00.000: a\n10:00:00.000: b\n");
        let mut r = Repeats::default();
        let site = || Some(("x.rs".to_owned(), 3));
        let mut summary = None;
        let kept = (0..40).filter(|i| !r.too_many(site(), &format!("image {i}"), &mut summary)).count();
        assert_eq!(kept, 31);
        assert!(!r.too_many(None, "autre chose", &mut summary));
        assert_eq!(summary, Some(9));
    }

    #[test]
    fn rapport_de_plantage_ecrit() {
        let d = temp("crash");
        let now = Local::now();
        let text = crash_report("Unhandled panic: boum", "src/main.rs:1:1", "main", "pile", &now);
        assert!(text.starts_with("Unhandled panic: boum\nDate/Time: "));
        assert!(text.contains("Thread main (Crashed)\npile"));
        let p = write_crash(&d, &text, &now).unwrap();
        assert!(p.file_name().unwrap().to_string_lossy().starts_with("Crash "));
        assert_eq!(last_log(&d.join("crashes"), true).as_deref(), p.file_name().and_then(|n| n.to_str()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn envoi_d_un_journal() {
        let (url, h) = fake_server();
        let now = Local::now();
        let link = upload(&url, upload_body(LogKind::Current, "10:00:00.000: bonjour", &now)).unwrap();
        assert_eq!(link, "https://obsproject.com/logs/abc123");
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /logs/upload"));
        assert!(req.to_ascii_lowercase().contains("content-type: text/plain"));
        assert!(req.contains("log file uploaded at") && req.contains("(Active Log)\n\n10:00:00.000: bonjour"));
        assert_eq!(read_log(None), Err("Aucun fichier à téléverser n'a été trouvé ou le fichier était vide.".into()));
    }

    #[test]
    fn rapport_envoye_une_seule_fois() {
        let d = temp("envoi");
        let mut st = CrashState::default();
        assert_eq!(st.refresh(&d), None);
        let now = Local::now();
        write_crash(&d, "Unhandled panic: x", &now).unwrap();
        let (url, h) = fake_server();
        assert_eq!(upload_crash(&d, &url).unwrap(), "https://obsproject.com/logs/abc123");
        assert!(h.join().unwrap().contains("crash file uploaded at"));
        // Déjà envoyé : l'adresse revient sans nouvel envoi.
        assert_eq!(upload_crash(&d, "http://127.0.0.1:9/").unwrap(), "https://obsproject.com/logs/abc123");
        assert_eq!(st.refresh(&d), Some(false));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Vrai journal et vraie panique dans un fil : l'en-tête est écrit et
    /// le rapport « Crash … » aussi (le dossier reste : le journal est
    /// ouvert jusqu'à la fin des tests).
    #[test]
    fn panique_reelle_rapportee() {
        let d = temp("reel");
        let j = init(d.clone()).expect("journal ouvert");
        install_crash_handlers();
        let r = std::thread::Builder::new().name("essai".into()).spawn(|| panic!("panique d'essai")).unwrap().join();
        assert!(r.is_err());
        let log = std::fs::read_to_string(j.current_path().unwrap()).unwrap();
        assert!(log.contains(": Current Date/Time: ") && log.contains(": Physical Cores: "));
        assert!(log.contains("Unhandled panic: panique d'essai"));
        let crash = last_log(&j.crashes(), true).expect("rapport écrit");
        let text = std::fs::read_to_string(j.crashes().join(crash)).unwrap();
        assert!(text.starts_with(
            "Unhandled panic: panique d'essai
Date/Time: "
        ));
        assert!(
            text.contains("Fault address: ") && text.contains("journal.rs") && text.contains("Thread essai (Crashed)")
        );
    }
}
