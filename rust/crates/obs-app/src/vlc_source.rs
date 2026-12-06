//! Source « Vidéo VLC » (`plugins/vlc-video/vlc-video-source.c`), sans
//! VLC : la liste de lecture (fichiers, dossiers, adresses, listes .m3u,
//! .pls, .xspf), sa boucle et son ordre aléatoire, le comportement quand
//! elle n'est pas visible, la piste audio, la mise en cache réseau, les
//! commandes et les raccourcis. Chaque élément est lu par le lecteur de la
//! source Média ; l'enchaînement suit le lecteur de liste de libvlc
//! (`media_list_player.c`) : un arrêt revient au début de la liste, la
//! pause bascule, « Suivant » au bout d'une liste sans boucle ne fait que
//! la terminer.

use crate::media::{MediaAction, MediaEvent, MediaSource, MediaState};
use obs_data::Data;
use std::time::{Duration, Instant};

pub const S_PLAYLIST: &str = "playlist";
pub const S_LOOP: &str = "loop";
pub const S_SHUFFLE: &str = "shuffle";
pub const S_BEHAVIOR: &str = "playback_behavior";
pub const S_NETWORK_CACHING: &str = "network_caching";
pub const S_TRACK: &str = "track";
pub const S_SUBTITLE_ENABLE: &str = "subtitle_enable";
pub const S_SUBTITLE_TRACK: &str = "subtitle";

/// `EXTENSIONS_VIDEO` de `vlc-video-plugin.h`.
pub const EXTENSIONS_VIDEO: &str = "*.3g2;*.3gp;*.3gp2;*.3gpp;*.amv;*.asf;*.avi;\
*.bik;*.bin;*.crf;*.divx;*.drc;*.dv;*.evo;*.f4v;*.flv;*.gvi;*.gxf;\
*.iso;*.m1v;*.m2v;*.m2t;*.m2ts;*.m4v;*.mkv;*.mov;*.mp2;*.mp2v;*.mp4;\
*.mp4v;*.mpe;*.mpeg;*.mpeg1;*.mpeg2;*.mpeg4;*.mpg;*.mpv2;*.mts;\
*.mtv;*.mxf;*.mxg;*.nsv;*.nuv;*.ogg;*.ogm;*.ogv;*.ogx;*.ps;*.rec;\
*.rm;*.rmvb;*.rpl;*.thp;*.tod;*.ts;*.tts;*.txd;*.vob;*.vro;*.webm;\
*.wm;*.wmv;*.wtv;*.xesc";

/// `EXTENSIONS_AUDIO`.
pub const EXTENSIONS_AUDIO: &str = "*.3ga;*.669;*.a52;*.aac;*.ac3;*.adt;*.adts;*.aif;*.aifc;*.aiff;*.amb;*.amr;\
*.aob;*.ape;*.au;*.awb;*.caf;*.dts;*.flac;*.it;*.kar;*.m4a;*.m4b;*.m4p;*.m5p;*.mid;*.mka;*.mlp;*.mod;*.mpa;\
*.mp1;*.mp2;*.mp3;*.mpc;*.mpga;*.mus;*.oga;*.ogg;*.oma;*.opus;*.qcp;*.ra;*.rmi;*.s3m;*.sid;*.spx;*.tak;*.thd;\
*.tta;*.voc;*.vqf;*.w64;*.wav;*.wma;*.wv;*.xa;*.xm";

/// `EXTENSIONS_PLAYLIST`.
pub const EXTENSIONS_PLAYLIST: &str =
    "*.asx;*.b4s;*.cue;*.ifo;*.m3u;*.m3u8;*.pls;*.ram;*.rar;*.sdp;*.vlc;*.xspf;*.wax;*.wvx;*.zip;*.conf";

/// `valid_extension` : `ext` (point compris) dans `EXTENSIONS_MEDIA`,
/// sans tenir compte de la casse.
pub fn valid_extension(ext: &str) -> bool {
    !ext.is_empty()
        && [EXTENSIONS_VIDEO, EXTENSIONS_AUDIO, EXTENSIONS_PLAYLIST]
            .iter()
            .flat_map(|l| l.split(';'))
            .any(|e| e.trim_start_matches('*').eq_ignore_ascii_case(ext))
}

/// `os_get_path_extension` : depuis le dernier point du nom (point
/// compris).
fn extension(path: &str) -> &str {
    let name_start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    path[name_start..].rfind('.').map_or("", |i| &path[name_start + i..])
}

fn is_url(path: &str) -> bool {
    path.contains("://")
}

/// `add_file` : sous Windows, chemin local écrit avec des `\`.
fn normalize(path: &str) -> String {
    if cfg!(windows) && !is_url(path) { path.replace('/', "\\") } else { path.to_owned() }
}

/// La liste des réglages, dossiers dépliés (fichiers aux extensions de
/// `EXTENSIONS_MEDIA`, dans l'ordre du système), entrées vides sautées.
pub fn expand(playlist: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for path in playlist.iter().filter(|p| !p.is_empty()) {
        match std::fs::read_dir(path) {
            Ok(dir) => {
                for ent in dir.flatten() {
                    if ent.file_type().is_ok_and(|t| t.is_dir()) {
                        continue;
                    }
                    let name = ent.file_name().to_string_lossy().into_owned();
                    if valid_extension(extension(&name)) {
                        out.push(normalize(&format!("{path}/{name}")));
                    }
                }
            }
            Err(_) => out.push(normalize(path)),
        }
    }
    out
}

/// `file:///C:/a%20b.mp4` → `C:/a b.mp4` ; le reste tel quel.
fn from_file_url(s: &str) -> String {
    let Some(rest) = s.strip_prefix("file://") else { return s.to_owned() };
    let rest = rest.strip_prefix('/').filter(|r| r.get(1..2) == Some(":")).unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Entrée d'une liste relative à son dossier.
fn resolve(base: &std::path::Path, entry: &str) -> String {
    let e = from_file_url(entry.trim());
    if is_url(&e) || std::path::Path::new(&e).is_absolute() {
        normalize(&e)
    } else {
        normalize(&base.join(&e).to_string_lossy())
    }
}

/// Les éléments d'une liste de lecture locale (.m3u, .m3u8, .pls,
/// .xspf), comme VLC en fait des sous-éléments ; `None` : à lire tel quel
/// (autre format, flux HLS, fichier illisible).
pub fn playlist_items(path: &str) -> Option<Vec<String>> {
    if is_url(path) {
        return None;
    }
    let ext = extension(path).to_ascii_lowercase();
    if !matches!(ext.as_str(), ".m3u" | ".m3u8" | ".pls" | ".xspf") {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8(bytes.clone()).unwrap_or_else(|_| bytes.iter().map(|&b| b as char).collect());
    let text = text.trim_start_matches('\u{feff}');
    let base = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(""));
    let items: Vec<String> = match ext.as_str() {
        ".m3u" | ".m3u8" => {
            // Flux HLS : FFmpeg le lit lui-même.
            if text.contains("#EXT-X-") {
                return None;
            }
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| resolve(base, l))
                .collect()
        }
        ".pls" => {
            let mut v: Vec<(u32, String)> = text
                .lines()
                .filter_map(|l| {
                    let (k, val) = l.trim().split_once('=')?;
                    let n = k.trim().strip_prefix("File").or_else(|| k.trim().strip_prefix("file"))?;
                    Some((n.parse().ok()?, resolve(base, val)))
                })
                .collect();
            v.sort_by_key(|(n, _)| *n);
            v.into_iter().map(|(_, p)| p).collect()
        }
        _ => {
            let mut v = Vec::new();
            let mut rest = text;
            while let Some(i) = rest.find("<location>") {
                rest = &rest[i + "<location>".len()..];
                let Some(j) = rest.find("</location>") else { break };
                let loc = rest[..j].replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">");
                v.push(resolve(base, &loc));
                rest = &rest[j..];
            }
            v
        }
    };
    Some(items)
}

/// `enum behavior`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Behavior {
    #[default]
    StopRestart,
    PauseUnpause,
    AlwaysPlay,
}

impl Behavior {
    fn parse(s: &str) -> Self {
        if s.eq_ignore_ascii_case("pause_unpause") {
            Self::PauseUnpause
        } else if s.eq_ignore_ascii_case("always_play") {
            Self::AlwaysPlay
        } else {
            Self::StopRestart
        }
    }
}

/// Mélange de Fisher-Yates (`rand() % i`), au hasard du système.
fn shuffle(files: &mut Vec<String>) {
    let mut idxs: Vec<usize> = (0..files.len()).collect();
    let mut out = Vec::with_capacity(files.len());
    while !idxs.is_empty() {
        let r = getrandom::u64().unwrap_or(0) as usize;
        let idx = idxs.remove(r % idxs.len());
        out.push(std::mem::take(&mut files[idx]));
    }
    *files = out;
}

/// La liste de lecture d'une source VLC (`struct vlc_source`) ; l'élément
/// en cours est lu par la [`MediaSource`] de la source.
#[derive(Default)]
pub(crate) struct Playlist {
    pub files: Vec<String>,
    /// Élément en cours (`current_playing_item_path`) ; `None` après un
    /// arrêt ou au bout de la liste.
    pub cur: Option<usize>,
    looping: bool,
    behavior: Behavior,
    network_caching: i64,
    track: i64,
    /// Piste de sous-titres affichée (1 et plus), si activés.
    subtitle: Option<i64>,
    settings: Option<Data>,
    /// `obs_source_active` : au programme.
    pub active: bool,
    /// `obs_source_showing` : affichée quelque part.
    pub showing: bool,
    events: Vec<MediaEvent>,
    /// Fin de l'élément en cours déjà traitée.
    ended: bool,
    started: Option<Instant>,
    /// Éléments finis aussitôt ouverts, d'affilée : la liste s'arrête
    /// quand aucun ne s'ouvre.
    failures: usize,
}

impl Playlist {
    pub fn settings(&self) -> Option<&Data> {
        self.settings.as_ref()
    }

    /// Réglages du lecteur pour un élément.
    fn item_settings(&self, path: &str) -> Data {
        let mut d = Data::new();
        d.set_bool("is_local_file", true);
        d.set_string("local_file", path);
        d.set_bool("looping", false);
        // `vlcs_stopped` : l'image part à la fin d'un élément sans boucle.
        d.set_bool("clear_on_media_end", !self.looping);
        // Démarré par la liste seulement.
        d.set_bool("restart_on_activate", true);
        d.set_bool("close_when_inactive", false);
        d.set_int("speed_percent", 100);
        d.set_int("audio_track_index", (self.track - 1).max(0));
        if let Some(n) = self.subtitle {
            // `:sub-track`.
            d.set_int("subtitle_track_index", (n - 1).max(0));
        }
        if is_url(path) {
            // `:network-caching` : file d'attente du démultiplexeur.
            d.set_string("ffmpeg_options", &format!("max_delay={}", self.network_caching.max(0) * 1000));
        }
        d
    }

    /// L'élément `i` depuis son début.
    fn play_index(&mut self, m: &mut MediaSource, i: usize) {
        self.cur = Some(i);
        let s = self.item_settings(&self.files[i]);
        if m.settings() != Some(&s) {
            m.update(&s);
        }
        m.start_item();
        self.ended = false;
        self.started = Some(Instant::now());
    }

    /// `set_relative_playlist_position_and_play` (±1) : faux quand la
    /// liste est au bout (l'élément en cours oublié).
    fn advance(&mut self, m: &mut MediaSource, forward: bool) -> bool {
        let n = self.files.len();
        if n == 0 {
            return false;
        }
        let next = match self.cur {
            None => Some(0),
            Some(i) if forward => {
                if i + 1 < n {
                    Some(i + 1)
                } else {
                    self.looping.then_some(0)
                }
            }
            Some(i) => {
                if i > 0 {
                    Some(i - 1)
                } else {
                    self.looping.then_some(n - 1)
                }
            }
        };
        match next {
            Some(i) => {
                self.play_index(m, i);
                true
            }
            None => {
                self.cur = None;
                false
            }
        }
    }

    /// `libvlc_media_list_player_play`.
    fn play(&mut self, m: &mut MediaSource) {
        if self.cur.is_none() {
            self.advance(m, true);
            return;
        }
        match m.state() {
            MediaState::Paused => m.pause_quiet(false),
            MediaState::Playing => {}
            _ => {
                m.start_item();
                self.ended = false;
                self.started = Some(Instant::now());
            }
        }
    }

    /// `libvlc_media_list_player_pause` : bascule.
    fn pause(&mut self, m: &mut MediaSource) {
        match m.state() {
            MediaState::Playing => m.pause_quiet(true),
            MediaState::Paused => m.pause_quiet(false),
            _ => {}
        }
    }

    /// `libvlc_media_list_player_stop` : la liste repart du début.
    fn stop(&mut self, m: &mut MediaSource) {
        m.stop_quiet();
        self.cur = None;
        self.ended = false;
    }

    /// `vlcs_update` (réglages complétés des valeurs par défaut).
    pub fn update(&mut self, m: &mut MediaSource, settings: &Data) {
        let list: Vec<String> = settings
            .get_array(S_PLAYLIST)
            .map(|a| a.iter().map(|d| d.get_string("value").to_owned()).collect())
            .unwrap_or_default();
        self.looping = settings.get_bool(S_LOOP);
        self.behavior = Behavior::parse(settings.get_string(S_BEHAVIOR));
        self.network_caching = settings.get_int(S_NETWORK_CACHING);
        self.track = settings.get_int(S_TRACK);
        self.subtitle = settings.get_bool(S_SUBTITLE_ENABLE).then(|| settings.get_int(S_SUBTITLE_TRACK));
        let mut files = expand(&list);
        self.stop(m);
        if files.len() > 1 && settings.get_bool(S_SHUFFLE) {
            shuffle(&mut files);
        }
        // Les listes .m3u, .pls, .xspf deviennent leurs éléments (VLC en
        // fait des sous-éléments, joués à leur place).
        self.files = files.into_iter().flat_map(|f| playlist_items(&f).unwrap_or_else(|| vec![f])).collect();
        self.failures = 0;
        if !self.files.is_empty() && (self.behavior == Behavior::AlwaysPlay || self.active) {
            self.play(m);
        } else {
            m.clear();
        }
        self.settings = Some(settings.clone());
    }

    /// `vlcs_activate`.
    pub fn activate(&mut self, m: &mut MediaSource) {
        if matches!(self.behavior, Behavior::StopRestart | Behavior::PauseUnpause) {
            self.play(m);
        }
    }

    /// `vlcs_deactivate`.
    pub fn deactivate(&mut self, m: &mut MediaSource) {
        match self.behavior {
            Behavior::StopRestart => {
                self.stop(m);
                m.clear();
            }
            Behavior::PauseUnpause => self.pause(m),
            Behavior::AlwaysPlay => {}
        }
    }

    /// Chaque image : fin d'un élément (`MediaPlayerEndReached`), puis le
    /// suivant.
    pub fn tick(&mut self, m: &mut MediaSource) {
        if self.ended || m.state() != MediaState::Ended || self.cur.is_none() {
            return;
        }
        self.ended = true;
        let quick = self.started.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        self.failures = if quick { self.failures + 1 } else { 0 };
        if self.failures >= self.files.len().max(1) {
            log::warn!("VLC Source: no playlist item could be played, stopping");
            self.cur = None;
            return;
        }
        self.advance(m, true);
    }

    /// `obs_source_media_*` : l'action, puis son signal.
    pub fn action(&mut self, m: &mut MediaSource, act: MediaAction) {
        let e = match act {
            // `vlcs_play_pause`.
            MediaAction::PlayPause(pause) => {
                let st = m.state();
                if pause && st == MediaState::Playing {
                    self.pause(m);
                } else if !pause && st == MediaState::Paused {
                    self.play(m);
                }
                if pause { MediaEvent::Pause } else { MediaEvent::Play }
            }
            MediaAction::Restart => {
                self.stop(m);
                self.play(m);
                MediaEvent::Restart
            }
            MediaAction::Stop => {
                self.stop(m);
                m.clear();
                MediaEvent::Stopped
            }
            MediaAction::Next => {
                self.advance(m, true);
                MediaEvent::Next
            }
            MediaAction::Previous => {
                self.advance(m, false);
                MediaEvent::Previous
            }
        };
        self.events.push(e);
    }

    /// Raccourcis `VLCSource.*` : seulement quand la source est affichée.
    pub fn hotkey(&mut self, m: &mut MediaSource, op: crate::scene_hotkeys::MediaOp) {
        use crate::scene_hotkeys::MediaOp;
        if !self.showing {
            return;
        }
        let act = match op {
            MediaOp::PlayPause => match m.state() {
                MediaState::Playing => MediaAction::PlayPause(true),
                MediaState::Paused => MediaAction::PlayPause(false),
                _ => return,
            },
            MediaOp::Restart => MediaAction::Restart,
            MediaOp::Stop => MediaAction::Stop,
            MediaOp::Next => MediaAction::Next,
            MediaOp::Previous => MediaAction::Previous,
            MediaOp::Play | MediaOp::Pause => return,
        };
        self.action(m, act);
    }

    /// Signaux de la liste depuis la dernière lecture.
    pub fn take_events(&mut self) -> Vec<MediaEvent> {
        std::mem::take(&mut self.events)
    }
}

/// Étiquettes FFmpeg lues pour chaque `tag_id` de `vlcs_get_metadata`
/// (`libvlc_meta_*`) ; `None` : VLC n'en a pas d'équivalent dans FFmpeg.
fn ffmpeg_keys(tag_id: &str) -> Option<&'static [&'static str]> {
    Some(match tag_id {
        "title" => &["title"],
        "artist" => &["artist", "author"],
        "genre" => &["genre"],
        "copyright" => &["copyright"],
        "album" => &["album"],
        "track_number" => &["track"],
        "description" => &["description", "comment"],
        "rating" => &["rating"],
        "date" => &["date", "year", "creation_time"],
        "setting" => &["setting"],
        "url" => &["url", "purl"],
        "language" => &["language"],
        "now_playing" => &["StreamTitle", "icy-title"],
        "publisher" => &["publisher"],
        "encoded_by" => &["encoded_by", "encoder"],
        "artwork_url" => &["artwork_url"],
        "track_id" => &["track_id", "MusicBrainz Track Id"],
        "track_total" => &["track_total", "TRACKTOTAL", "totaltracks"],
        "director" => &["director"],
        "season" => &["season_number", "season"],
        "episode" => &["episode_sort", "episode_id", "episode"],
        "show_name" => &["show", "show_name"],
        "actors" => &["actors", "actor"],
        "album_artist" => &["album_artist"],
        "disc_number" => &["disc"],
        "disc_total" => &["disc_total", "DISCTOTAL", "totaldiscs"],
        _ => return None,
    })
}

/// `vlcs_get_metadata` : la valeur de l'étiquette pour le média en cours
/// (`None` : pas de média, étiquette inconnue ou absente). Sans titre,
/// VLC donne le nom du fichier.
pub(crate) fn metadata(m: &MediaSource, tag_id: &str) -> Option<String> {
    let input = m.input()?.to_owned();
    let keys = ffmpeg_keys(tag_id)?;
    let tags = m.tags();
    let found = keys.iter().find_map(|k| tags.iter().find(|(t, _)| t.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone()));
    let found = match (tag_id, found) {
        // « 3/12 » : le numéro, ou le total.
        ("track_number" | "disc_number", Some(v)) => Some(v.split('/').next().unwrap_or("").trim().to_owned()),
        ("track_total" | "disc_total", None) => {
            let k = if tag_id == "track_total" { "track" } else { "disc" };
            tags.iter()
                .find(|(t, _)| t.eq_ignore_ascii_case(k))
                .and_then(|(_, v)| v.split_once('/'))
                .map(|(_, n)| n.trim().to_owned())
        }
        (_, f) => f,
    };
    if tag_id == "title" && found.is_none() {
        let name = input.rsplit(['/', '\\']).next().unwrap_or(&input).to_owned();
        return Some(name);
    }
    found
}

/// `vlcs_defaults`.
pub fn defaults(s: &mut Data) {
    s.set_default_bool(S_LOOP, true);
    s.set_default_bool(S_SHUFFLE, false);
    s.set_default_string(S_BEHAVIOR, "stop_restart");
    s.set_default_int(S_NETWORK_CACHING, 400);
    s.set_default_int(S_TRACK, 1);
    s.set_default_bool(S_SUBTITLE_ENABLE, false);
    s.set_default_int(S_SUBTITLE_TRACK, 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_de_vlc() {
        assert!(valid_extension(".mp4"));
        assert!(valid_extension(".MKV"));
        assert!(valid_extension(".flac"));
        assert!(valid_extension(".m3u8"));
        assert!(!valid_extension(".txt"));
        assert!(!valid_extension(""));
        assert!(!valid_extension("mp4"));
        assert_eq!(extension("C:/a.b/c"), "");
        assert_eq!(extension("C:/a/clip.Final.webm"), ".webm");
    }

    #[test]
    fn dossiers_et_listes() {
        let dir = std::env::temp_dir().join(format!("obs-rs-vlc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sous")).unwrap();
        for f in ["b.mp4", "a.mp3", "notes.txt", "sous/c.mp4"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let d = dir.to_string_lossy().into_owned();
        let got = expand(&[d.clone(), String::new(), "https://exemple.fr/x.mp4".into()]);
        let sep = if cfg!(windows) { "\\" } else { "/" };
        let a = normalize(&format!("{d}/a.mp3"));
        let b = normalize(&format!("{d}/b.mp4"));
        assert_eq!(got, vec![a.clone(), b.clone(), "https://exemple.fr/x.mp4".to_owned()]);
        assert!(a.contains(&format!("{sep}a.mp3")));
        std::fs::write(dir.join("l.m3u"), "#EXTM3U\n#EXTINF:1,Un\nb.mp4\n\nsous/c.mp4\nhttps://x.fr/y.mp3\n").unwrap();
        let m3u = playlist_items(&dir.join("l.m3u").to_string_lossy()).unwrap();
        assert_eq!(m3u.len(), 3);
        assert_eq!(m3u[0], normalize(&dir.join("b.mp4").to_string_lossy()));
        assert_eq!(m3u[2], "https://x.fr/y.mp3");
        std::fs::write(dir.join("l.pls"), "[playlist]\nFile2=sous/c.mp4\nFile1=b.mp4\nNumberOfEntries=2\n").unwrap();
        let pls = playlist_items(&dir.join("l.pls").to_string_lossy()).unwrap();
        assert_eq!(
            pls,
            vec![normalize(&dir.join("b.mp4").to_string_lossy()), normalize(&dir.join("sous/c.mp4").to_string_lossy())]
        );
        std::fs::write(
            dir.join("l.xspf"),
            "<?xml version=\"1.0\"?><playlist><trackList><track><location>file:///C:/Mes%20vid%C3%A9os/v.mp4</location></track><track><location>b.mp4</location></track></trackList></playlist>",
        )
        .unwrap();
        let x = playlist_items(&dir.join("l.xspf").to_string_lossy()).unwrap();
        assert_eq!(x[0], normalize("C:/Mes vidéos/v.mp4"));
        assert_eq!(x[1], normalize(&dir.join("b.mp4").to_string_lossy()));
        std::fs::write(dir.join("hls.m3u8"), "#EXTM3U\n#EXT-X-VERSION:3\nseg0.ts\n").unwrap();
        assert!(playlist_items(&dir.join("hls.m3u8").to_string_lossy()).is_none(), "flux HLS lu par FFmpeg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn melange_complet() {
        let mut v: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        shuffle(&mut v);
        let mut s = v.clone();
        s.sort_by_key(|x| x.parse::<u32>().unwrap());
        assert_eq!(s, (0..20).map(|i| i.to_string()).collect::<Vec<_>>());
    }
}
