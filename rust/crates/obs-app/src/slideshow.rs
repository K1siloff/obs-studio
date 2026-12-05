//! Diaporama (`obs-slideshow-mk2.c`) : liste des fichiers (fichiers et
//! dossiers), tampons de cinq diapositives de part et d'autre, minuterie
//! (`ss_video_tick`), modes « une fois », « en boucle », « aléatoire »,
//! masquage à la fin, comportements à l'activation, actions média
//! (lecture/pause, redémarrer, arrêter, suivante, précédente) et sa
//! transition privée (coupure, fondu, balayage, glissement). Le rendu est
//! dans `video.rs` ; les diapositives y sont désignées par leur chemin.

use obs_data::Data;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// `SLIDE_BUFFER_COUNT`
const SLIDE_BUFFER_COUNT: usize = 5;

/// `enum behavior`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behavior {
    StopRestart,
    PauseUnpause,
    AlwaysPlay,
}

/// `enum obs_media_state` (états qu'un diaporama prend).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaState {
    None,
    Playing,
    Paused,
    Stopped,
    Ended,
}

/// `valid_extension` (obs-slideshow.c, Windows).
pub fn valid_extension(path: &str) -> bool {
    let Some(dot) = path.rfind('.') else { return false };
    let ext = &path[dot..];
    [".bmp", ".tga", ".png", ".jpeg", ".jpg", ".jxr", ".gif", ".webp"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// `sscanf(res_str, "%" PRIu32 "x%" PRIu32, &cx, &cy) == 2`
pub fn scan_size(s: &str) -> Option<(u32, u32)> {
    /// `%u` : blancs, signe, chiffres ; valeur ramenée sur 32 bits.
    fn number(s: &str) -> Option<(u32, &str)> {
        let s = s.trim_start();
        let (neg, s) = match s.as_bytes().first() {
            Some(b'-') => (true, &s[1..]),
            Some(b'+') => (false, &s[1..]),
            _ => (false, s),
        };
        let end = s.bytes().take_while(u8::is_ascii_digit).count();
        if end == 0 {
            return None;
        }
        let v = s[..end].bytes().fold(0u64, |a, d| a.saturating_mul(10).saturating_add(u64::from(d - b'0')));
        let v = if v > u64::from(u32::MAX) { u32::MAX } else { v as u32 };
        Some((if neg { v.wrapping_neg() } else { v }, &s[end..]))
    }
    let (cx, rest) = number(s)?;
    let rest = rest.strip_prefix('x')?;
    let (cy, _) = number(rest)?;
    Some((cx, cy))
}

/// Transition privée en cours (`obs_transition_start`) : la diapositive
/// d'arrivée (`None` : rien), début et durée.
#[derive(Clone, Debug)]
pub struct Trans {
    pub to: Option<String>,
    pub start: Instant,
    pub duration: Duration,
}

impl Trans {
    /// `calc_time`
    pub fn time(&self, now: Instant) -> f32 {
        if now <= self.start {
            return 0.0;
        }
        let ts = now.duration_since(self.start);
        if ts >= self.duration || self.duration.is_zero() {
            return 1.0;
        }
        (ts.as_nanos() as f64 / self.duration.as_nanos() as f64) as f32
    }
}

/// `struct slideshow` et `struct slideshow_data`.
pub struct SlideShow {
    /// Réglages appliqués (`ss_update` quand ils changent).
    pub settings: Option<Data>,
    pub files: Vec<String>,
    /// Identifiant de la transition privée (`None` avant le premier
    /// `ss_update`).
    pub tr_id: Option<&'static str>,
    tr_speed: u32,
    slide_time: f32,
    pub manual: bool,
    randomize: bool,
    looping: bool,
    hide: bool,
    behavior: Behavior,
    restart_on_activate: bool,
    pause_on_deactivate: bool,
    use_cut: bool,
    pub paused: bool,
    stop: bool,
    elapsed: f32,
    /// `slides.cur.slide_idx` (0 sans fichier, comme la structure mise à
    /// zéro d'OBS).
    pub cur: usize,
    prev: VecDeque<usize>,
    next: VecDeque<usize>,
    /// `transition_sources[0]` : diapositive affichée.
    pub shown: Option<String>,
    pub trans: Option<Trans>,
    pub state: MediaState,
    /// `ss->cx`, `ss->cy` (0 : taille illisible, source invisible).
    pub size: (u32, u32),
    active: bool,
    pub last_tick: Option<Instant>,
    /// Graine de `rand()` (générateur de la bibliothèque C de MSVC).
    rng: u32,
    /// Dernière image d'interface où le diaporama a été dessiné
    /// (`obs_source_showing`).
    pub seen: u64,
}

impl SlideShow {
    pub fn new(seed: u32) -> Self {
        Self {
            settings: None,
            files: Vec::new(),
            tr_id: None,
            tr_speed: 0,
            slide_time: 0.0,
            manual: false,
            randomize: false,
            looping: false,
            hide: false,
            behavior: Behavior::AlwaysPlay,
            restart_on_activate: false,
            pause_on_deactivate: false,
            use_cut: false,
            paused: false,
            stop: false,
            elapsed: 0.0,
            cur: 0,
            prev: VecDeque::new(),
            next: VecDeque::new(),
            shown: None,
            trans: None,
            state: MediaState::None,
            size: (0, 0),
            active: false,
            last_tick: None,
            rng: seed,
            seen: 0,
        }
    }

    /// `rand()` de MSVC : 0 à 32767.
    fn rand(&mut self) -> usize {
        self.rng = self.rng.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.rng >> 16) & 0x7FFF) as usize
    }

    /// `random_file` : une autre diapositive au hasard, sans biais. Le
    /// seuil d'OBS ne peut être atteint par `rand()` au-delà de 32768
    /// fichiers (boucle sans fin) : il est alors ignoré.
    fn random_file(&mut self, slide_idx: usize) -> usize {
        let files = self.files.len();
        let mut next = slide_idx;
        if files > 1 {
            let threshold = ((!(files as u64)).wrapping_add(1) % files as u64) as usize;
            let threshold = if threshold > 0x7FFF { 0 } else { threshold };
            while next == slide_idx {
                let mut r = self.rand();
                while r < threshold {
                    r = self.rand();
                }
                next = r % files;
            }
        }
        next
    }

    /// `get_new_file`
    fn get_new_file(&mut self, slide_idx: usize, next: bool) -> usize {
        if self.randomize {
            self.random_file(slide_idx)
        } else if next {
            if slide_idx + 1 >= self.files.len() { 0 } else { slide_idx + 1 }
        } else if slide_idx == 0 {
            self.files.len().wrapping_sub(1)
        } else {
            slide_idx - 1
        }
    }

    fn path(&self, idx: usize) -> Option<String> {
        self.files.get(idx).cloned()
    }

    /// `restart_slides`
    fn restart_slides(&mut self) {
        let mut start = 0;
        if self.randomize && !self.files.is_empty() {
            start = self.rand() % self.files.len();
        }
        self.prev.clear();
        self.next.clear();
        self.cur = 0;
        if self.files.is_empty() {
            return;
        }
        self.cur = start;
        let mut idx = start;
        for _ in 0..SLIDE_BUFFER_COUNT {
            idx = self.get_new_file(idx, true);
            self.next.push_back(idx);
        }
        idx = start;
        for _ in 0..SLIDE_BUFFER_COUNT {
            idx = self.get_new_file(idx, false);
            self.prev.push_front(idx);
        }
    }

    /// Transition terminée : B devient A (`obs_transition_stop`).
    fn finish(&mut self, now: Instant) {
        if self.trans.as_ref().is_some_and(|t| t.time(now) >= 1.0)
            && let Some(t) = self.trans.take()
        {
            self.shown = t.to;
        }
    }

    /// Transition active (`obs_transition_get_time < 1`).
    pub fn transitioning(&self, now: Instant) -> bool {
        self.trans.as_ref().is_some_and(|t| t.time(now) < 1.0)
    }

    /// `obs_transition_get_active_source`
    fn active_source(&self, now: Instant) -> Option<&String> {
        match &self.trans {
            Some(t) if t.time(now) < 1.0 => t.to.as_ref(),
            _ => self.shown.as_ref(),
        }
    }

    /// `obs_transition_set`
    fn set(&mut self, to: Option<String>) {
        self.trans = None;
        self.shown = to;
    }

    /// `obs_transition_start` en mode automatique.
    fn start(&mut self, to: Option<String>, now: Instant) {
        self.finish(now);
        let active = self.transitioning(now);
        if to == self.shown && !active {
            return;
        }
        if let Some(t) = self.trans.take() {
            self.shown = t.to;
        }
        // Coupure (durée fixe nulle) ou durée nulle : tout de suite.
        if self.tr_id == Some("cut_transition") || self.tr_speed == 0 {
            self.shown = to;
            return;
        }
        self.trans = Some(Trans { to, start: now, duration: Duration::from_millis(u64::from(self.tr_speed)) });
    }

    /// `do_transition`
    fn do_transition(&mut self, to_null: bool, now: Instant) {
        let valid = !self.files.is_empty();
        if valid && self.use_cut {
            let p = self.path(self.cur);
            self.set(p);
        } else if valid && !to_null {
            let p = self.path(self.cur);
            self.start(p, now);
        } else {
            self.start(None, now);
            self.state = MediaState::Ended;
        }
    }

    /// `ss_update` : `settings` porte les valeurs par défaut d'OBS.
    pub fn update(&mut self, settings: &Data, now: Instant) {
        let behavior = settings.get_string("playback_behavior");
        let behavior = if behavior.eq_ignore_ascii_case("pause_unpause") {
            Behavior::PauseUnpause
        } else if behavior.eq_ignore_ascii_case("always_play") {
            Behavior::AlwaysPlay
        } else {
            Behavior::StopRestart
        };
        let manual = settings.get_string("slide_mode").eq_ignore_ascii_case("mode_manual");
        let tr = settings.get_string("transition");
        let tr_id = if tr.eq_ignore_ascii_case("cut") {
            "cut_transition"
        } else if tr.eq_ignore_ascii_case("swipe") {
            "swipe_transition"
        } else if tr.eq_ignore_ascii_case("slide") {
            "slide_transition"
        } else {
            "fade_transition"
        };
        // Anciens réglages « loop » / « randomize » migrés vers
        // « playback_mode ».
        let mut mode = settings.get_string("playback_mode").to_owned();
        if !settings.has_user_value("playback_mode") {
            if settings.has_user_value("randomize") && settings.get_bool("randomize") {
                mode = "random".into();
            } else if settings.has_user_value("loop") {
                mode = if settings.get_bool("loop") { "loop" } else { "once" }.into();
            }
        }
        let new_tr = self.tr_id != Some(tr_id);
        let mut duration = settings.get_int("slide_time") as u32;
        let tr_speed = settings.get_int("transition_speed") as u32;
        if tr_id != "cut_transition" {
            duration = duration.max(100).wrapping_add(tr_speed);
        } else {
            duration = duration.max(50);
        }
        // Fichiers : un dossier donne ses images, dans l'ordre du système.
        let mut files = Vec::new();
        for item in settings.get_array("files").into_iter().flatten() {
            let path = item.get_string("value");
            if path.is_empty() {
                continue;
            }
            match std::fs::read_dir(path) {
                Ok(dir) => {
                    for ent in dir.flatten() {
                        if ent.file_type().is_ok_and(|t| t.is_dir()) {
                            continue;
                        }
                        let name = ent.file_name().to_string_lossy().into_owned();
                        if valid_extension(&name) {
                            files.push(format!("{path}/{name}"));
                        }
                    }
                }
                Err(_) => files.push(path.to_owned()),
            }
        }
        let size = scan_size(settings.get_string("use_custom_size")).unwrap_or((0, 0));

        // `ss->data = new_data` : tout repart de zéro.
        self.settings = Some(settings.clone());
        self.files = files;
        self.tr_speed = tr_speed;
        self.slide_time = duration as f32 / 1000.0;
        self.manual = manual;
        self.randomize = mode == "random";
        self.looping = mode == "loop";
        self.hide = settings.get_bool("hide");
        self.behavior = behavior;
        self.restart_on_activate = false;
        self.pause_on_deactivate = false;
        self.use_cut = false;
        self.paused = false;
        self.stop = false;
        self.elapsed = 0.0;
        self.state = MediaState::None;
        if new_tr {
            // Nouvelle transition privée : vide.
            self.tr_id = Some(tr_id);
            self.shown = None;
            self.trans = None;
        }
        self.restart_slides();
        self.size = size;
        if !self.files.is_empty() {
            self.do_transition(false, now);
            self.state = if self.manual { MediaState::Paused } else { MediaState::Playing };
        }
    }

    /// `ss_activate` / `ss_deactivate` quand la source entre au programme
    /// ou en sort.
    pub fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        self.active = active;
        if active {
            match self.behavior {
                Behavior::StopRestart => {
                    self.restart_on_activate = true;
                    self.use_cut = true;
                    self.state = MediaState::Playing;
                }
                Behavior::PauseUnpause => {
                    self.pause_on_deactivate = false;
                    self.state = MediaState::Playing;
                }
                Behavior::AlwaysPlay => {}
            }
        } else if self.behavior == Behavior::PauseUnpause {
            self.pause_on_deactivate = true;
            self.state = MediaState::Paused;
        }
    }

    /// `ss_video_tick`, avec le temps écoulé depuis le tick précédent.
    pub fn tick(&mut self, now: Instant) {
        let seconds = self.last_tick.map_or(0.0, |l| now.saturating_duration_since(l).as_secs_f32());
        self.last_tick = Some(now);
        self.finish(now);
        if self.tr_id.is_none() || self.slide_time == 0.0 {
            return;
        }
        if self.restart_on_activate && self.use_cut {
            self.elapsed = 0.0;
            self.restart_slides();
            self.do_transition(false, now);
            self.restart_on_activate = false;
            self.use_cut = false;
            self.stop = false;
            return;
        }
        if self.pause_on_deactivate || self.manual || self.stop || self.paused {
            return;
        }
        // Liste vide : fondu vers la transparence.
        if self.files.is_empty() && self.active_source(now).is_some() {
            self.do_transition(true, now);
        }
        self.elapsed += seconds;
        if self.elapsed > self.slide_time {
            self.elapsed -= self.slide_time;
            if !self.randomize && !self.looping && self.cur == self.files.len().wrapping_sub(1) {
                self.do_transition(self.hide, now);
                return;
            }
            self.next_slide(now);
        }
    }

    /// `ss_next_slide`
    pub fn next_slide(&mut self, now: Instant) {
        self.finish(now);
        if self.files.is_empty() || self.transitioning(now) {
            return;
        }
        let Some(&last) = self.next.back() else { return };
        let idx = if self.randomize {
            self.random_file(last)
        } else if last + 1 >= self.files.len() {
            0
        } else {
            last + 1
        };
        self.next.push_back(idx);
        self.prev.push_back(self.cur);
        self.cur = self.next.pop_front().unwrap_or(0);
        self.prev.pop_front();
        self.do_transition(false, now);
    }

    /// `ss_previous_slide`
    pub fn previous_slide(&mut self, now: Instant) {
        self.finish(now);
        if self.files.is_empty() || self.transitioning(now) {
            return;
        }
        let Some(&first) = self.prev.front() else { return };
        let idx = if self.randomize {
            self.random_file(first)
        } else if first == 0 {
            self.files.len() - 1
        } else {
            first - 1
        };
        self.prev.push_front(idx);
        self.next.push_front(self.cur);
        self.cur = self.prev.pop_back().unwrap_or(0);
        self.next.pop_back();
        self.do_transition(false, now);
    }

    /// `ss_play_pause`
    pub fn play_pause(&mut self, pause: bool, now: Instant) {
        if self.stop {
            self.stop = false;
            self.paused = false;
            self.do_transition(false, now);
        } else {
            self.paused = pause;
            self.manual = pause;
        }
        self.state = if pause { MediaState::Paused } else { MediaState::Playing };
    }

    /// `ss_restart`
    pub fn restart(&mut self, now: Instant) {
        self.restart_slides();
        self.elapsed = 0.0;
        self.stop = false;
        self.paused = false;
        self.do_transition(false, now);
        self.state = MediaState::Playing;
    }

    /// `ss_stop`
    pub fn stop(&mut self, now: Instant) {
        self.restart_slides();
        self.elapsed = 0.0;
        self.stop = true;
        self.paused = false;
        self.do_transition(true, now);
        self.state = MediaState::Stopped;
    }

    /// Chemins à garder en mémoire : affichés et tampons.
    pub fn wanted(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        out.extend(self.shown.as_deref());
        out.extend(self.trans.as_ref().and_then(|t| t.to.as_deref()));
        for &i in self.prev.iter().chain(self.next.iter()).chain(std::iter::once(&self.cur)) {
            out.extend(self.files.get(i).map(String::as_str));
        }
        out
    }

    /// Prochaine diapositive (décodée d'avance, `decode_image`).
    pub fn upcoming(&self) -> Option<&str> {
        self.next.front().and_then(|&i| self.files.get(i)).map(String::as_str)
    }

    /// Avance les horloges de `by` (tests).
    #[cfg(test)]
    pub fn rewind(&mut self, by: Duration) {
        if let Some(l) = self.last_tick.as_mut() {
            *l -= by;
        }
        if let Some(t) = self.trans.as_mut() {
            t.start -= by;
        }
    }
}

/// `recalculate_transition_matrix` avec `OBS_TRANSITION_SCALE_ASPECT` et
/// `OBS_ALIGN_CENTER` : échelle et position d'une diapositive de taille
/// `src` dans le diaporama de taille `tr`.
pub fn slide_matrix(tr: (u32, u32), src: (u32, u32)) -> Option<(f32, f32, f32)> {
    let (tr_cx, tr_cy) = (tr.0 as f32, tr.1 as f32);
    let (source_cx, source_cy) = (src.0 as f32, src.1 as f32);
    if source_cx == 0.0 || source_cy == 0.0 {
        return None;
    }
    let tr_aspect = tr_cx / tr_cy;
    let source_aspect = source_cx / source_cy;
    let use_width = tr_aspect < source_aspect;
    let scale = if use_width { tr_cx / source_cx } else { tr_cy / source_cy };
    // `add_alignment` : `(float)(cx / 2)` sur des entiers.
    let dx = (tr_cx - source_cx * scale) as i32;
    let dy = (tr_cy - source_cy * scale) as i32;
    Some((scale, (dx / 2) as f32, (dy / 2) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(json: &str) -> Data {
        let mut s = Data::from_json(json).unwrap();
        crate::props::defaults("slideshow_v2", (1920, 1080), &mut s);
        s
    }

    fn files(n: usize) -> String {
        let list: Vec<String> = (0..n).map(|i| format!(r#"{{"value":"Z:/absent/{i}.png"}}"#)).collect();
        list.join(",")
    }

    #[test]
    fn taille_extensions_et_matrice() {
        assert_eq!(scan_size("1920x1080"), Some((1920, 1080)));
        assert_eq!(scan_size(" 640x 480 px"), Some((640, 480)));
        assert_eq!(scan_size("Automatique"), None);
        assert_eq!(scan_size("640X480"), None);
        assert!(valid_extension("a/b.JPG") && valid_extension("x.webp") && !valid_extension("x.mp4"));
        assert!(!valid_extension("sans"));
        // 4:3 dans 16:9 : hauteur pleine, centrée (division entière).
        assert_eq!(slide_matrix((1920, 1080), (800, 600)), Some((1.8, 240.0, 0.0)));
        // Plus large : largeur pleine.
        assert_eq!(slide_matrix((1920, 1080), (1000, 250)), Some((1.92, 0.0, 300.0)));
        assert_eq!(slide_matrix((101, 100), (100, 100)), Some((1.0, 0.0, 0.0)));
    }

    #[test]
    fn minuterie_boucle_une_fois_et_masquage() {
        let t0 = Instant::now();
        let mut ss = SlideShow::new(1);
        ss.update(&settings(&format!(r#"{{"files":[{}],"slide_time":1000,"transition_speed":500}}"#, files(3))), t0);
        assert_eq!(ss.state, MediaState::Playing);
        // Premier fondu depuis rien.
        assert_eq!(ss.shown, None);
        assert_eq!(ss.trans.as_ref().unwrap().to.as_deref(), Some("Z:/absent/0.png"));
        ss.tick(t0);
        // Diapositive toutes les 1,5 s (durée + transition).
        let ms = |n: u64| t0 + Duration::from_millis(n);
        ss.tick(ms(600));
        assert_eq!(ss.shown.as_deref(), Some("Z:/absent/0.png"));
        ss.tick(ms(1400));
        assert_eq!(ss.cur, 0);
        ss.tick(ms(1600));
        assert_eq!(ss.cur, 1);
        assert!(ss.transitioning(ms(1700)));
        // Suivante refusée pendant la transition.
        ss.next_slide(ms(1700));
        assert_eq!(ss.cur, 1);
        ss.tick(ms(3200));
        assert_eq!(ss.cur, 2);
        ss.tick(ms(4800));
        assert_eq!(ss.cur, 0, "en boucle");

        // Une fois, masquer à la fin : transition vers rien, état fini.
        let mut ss = SlideShow::new(1);
        ss.update(
            &settings(&format!(
                r#"{{"files":[{}],"slide_time":1000,"transition_speed":0,"playback_mode":"once","hide":true}}"#,
                files(2)
            )),
            t0,
        );
        ss.tick(t0);
        ss.tick(ms(1100));
        assert_eq!((ss.cur, ss.shown.as_deref()), (1, Some("Z:/absent/1.png")));
        ss.tick(ms(2200));
        assert_eq!(ss.shown, None);
        assert_eq!(ss.state, MediaState::Ended);
        // Ancien réglage « loop » faux : une fois.
        let mut ss = SlideShow::new(1);
        ss.update(&settings(&format!(r#"{{"files":[{}],"loop":false}}"#, files(2))), t0);
        assert!(!ss.looping && !ss.randomize);
    }

    #[test]
    fn manuel_actions_media_et_comportements() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut ss = SlideShow::new(7);
        ss.update(
            &settings(&format!(
                r#"{{"files":[{}],"slide_mode":"mode_manual","transition":"cut","playback_behavior":"stop_restart"}}"#,
                files(4)
            )),
            t0,
        );
        assert_eq!(ss.state, MediaState::Paused);
        assert_eq!(ss.shown.as_deref(), Some("Z:/absent/0.png"));
        ss.tick(ms(10_000));
        assert_eq!(ss.cur, 0, "manuel : pas de minuterie");
        ss.next_slide(ms(10_001));
        ss.next_slide(ms(10_002));
        assert_eq!(ss.shown.as_deref(), Some("Z:/absent/2.png"));
        ss.previous_slide(ms(10_003));
        ss.previous_slide(ms(10_004));
        ss.previous_slide(ms(10_005));
        assert_eq!(ss.shown.as_deref(), Some("Z:/absent/3.png"));
        // Arrêt : vers rien ; lecture : reprend au début.
        ss.stop(ms(10_006));
        assert_eq!((ss.shown.as_deref(), ss.state), (None, MediaState::Stopped));
        ss.play_pause(false, ms(10_007));
        assert_eq!(ss.shown.as_deref(), Some("Z:/absent/0.png"));
        // Arrêter et redémarrer : à l'activation, retour en coupure au début.
        ss.next_slide(ms(10_008));
        ss.set_active(true);
        ss.tick(ms(10_009));
        assert_eq!((ss.cur, ss.shown.as_deref()), (0, Some("Z:/absent/0.png")));

        // Pause quand caché.
        let mut ss = SlideShow::new(7);
        ss.update(
            &settings(&format!(
                r#"{{"files":[{}],"slide_time":100,"transition":"cut","playback_behavior":"pause_unpause"}}"#,
                files(3)
            )),
            t0,
        );
        ss.tick(t0);
        ss.set_active(true);
        ss.set_active(false);
        assert_eq!(ss.state, MediaState::Paused);
        ss.tick(ms(1000));
        assert_eq!(ss.cur, 0);
        ss.set_active(true);
        ss.tick(ms(1001));
        ss.tick(ms(1200));
        assert_eq!(ss.cur, 1);
    }

    #[test]
    fn aleatoire_jamais_deux_fois_la_meme() {
        let t0 = Instant::now();
        let mut ss = SlideShow::new(3);
        ss.update(&settings(&format!(r#"{{"files":[{}],"playback_mode":"random","transition":"cut"}}"#, files(5))), t0);
        let mut last = ss.cur;
        for i in 0..50 {
            ss.next_slide(t0 + Duration::from_millis(i));
            assert_ne!(ss.cur, last);
            assert!(ss.cur < 5);
            last = ss.cur;
        }
        // Un seul fichier : toujours lui.
        let mut ss = SlideShow::new(3);
        ss.update(&settings(&format!(r#"{{"files":[{}],"playback_mode":"random"}}"#, files(1))), t0);
        ss.next_slide(t0 + Duration::from_secs(5));
        assert_eq!(ss.cur, 0);
    }

    #[test]
    fn dossier_et_liste_videe() {
        let dir = std::env::temp_dir().join(format!("obs-rs-diapo-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sous")).unwrap();
        for f in ["b.png", "a.JPG", "c.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let p = dir.to_string_lossy().replace('\\', "/");
        let t0 = Instant::now();
        let mut ss = SlideShow::new(1);
        ss.update(&settings(&format!(r#"{{"files":[{{"value":"{p}"}},{{"value":""}}]}}"#)), t0);
        let mut got = ss.files.clone();
        got.sort();
        assert_eq!(got, [format!("{p}/a.JPG"), format!("{p}/b.png")]);
        // Liste vidée : la diapositive affichée part en fondu.
        ss.tick(t0 + Duration::from_secs(1));
        assert!(ss.shown.is_some());
        ss.update(&settings(r#"{"files":[]}"#), t0 + Duration::from_secs(1));
        assert_eq!(ss.state, MediaState::None);
        ss.tick(t0 + Duration::from_millis(1001));
        assert_eq!(ss.trans.as_ref().map(|t| t.to.clone()), Some(None));
        assert_eq!(ss.state, MediaState::Ended);
        // Taille illisible : 0.
        ss.update(&settings(r#"{"files":[],"use_custom_size":"auto"}"#), t0);
        assert_eq!(ss.size, (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
