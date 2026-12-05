//! Page Avancé des paramètres (`LoadAdvancedSettings`,
//! `SaveAdvancedSettings`) et groupe « Avancé » de la page Audio
//! (`audioAdvGroupBox`) : réglages de l'application (`global.ini`), de
//! l'utilisateur (`user.ini`) et du profil (`basic.ini`).

use crate::settings::group;
use crate::settings_general::check;
use crate::settings_output::{grid, label, note, spin, text};
use crate::theme::*;
use eframe::egui::{self, RichText};
use obs_config::Config;

type Items = Vec<(String, String, bool)>;

pub(crate) const PRIORITIES: [(&str, &str); 5] = [
    ("High", "Haute"),
    ("AboveNormal", "Supérieure à la normale"),
    ("Normal", "Normale"),
    ("BelowNormal", "Au-dessous de la normale"),
    ("Idle", "Basse"),
];

const COLOR_FORMATS: [(&str, &str); 8] = [
    ("NV12", "NV12 (8-bit, 4:2:0, 2 niveaux)"),
    ("I420", "I420 (8-bit, 4:2:0, 3 niveaux)"),
    ("I444", "I444 (8-bit, 4:4:4, 3 niveaux)"),
    ("P010", "P010 (10-bit, 4:2:0, 2 niveaux)"),
    ("I010", "I010 (10-bit, 4:2:0, 3 niveaux)"),
    ("P216", "P216 (16-bit, 4:2:2, 2 niveaux)"),
    ("P416", "P416 (16-bit, 4:4:4, 2 niveaux)"),
    // « RGB » : valeur gardée pour ne pas casser les anciens profils.
    ("RGB", "BGRA (8 bits)"),
];

const COLOR_SPACES: [(&str, &str); 5] = [
    ("sRGB", "sRGB"),
    ("709", "Rec. 709"),
    ("601", "Rec. 601"),
    ("2100PQ", "Rec. 2100 (PQ)"),
    ("2100HLG", "Rec. 2100 (HLG)"),
];

const COLOR_RANGES: [(&str, &str); 2] = [("Partial", "Limité"), ("Full", "Complète")];

const IP_FAMILIES: [(&str, &str); 3] =
    [("IPv4+IPv6", "IPv4 et IPv6 (par défaut)"), ("IPv4", "IPv4 uniquement"), ("IPv6", "IPv6 uniquement")];

pub(crate) const FOCUS_TYPES: [(&str, &str); 3] = [
    ("NeverDisableHotkeys", "Ne jamais désactiver les raccourcis clavier"),
    ("DisableHotkeysInFocus", "Désactiver les raccourcis clavier lorsque la fenêtre principale est au premier plan"),
    ("DisableHotkeysOutOfFocus", "Désactiver les raccourcis clavier quand la fenêtre principale est en arrière-plan"),
];

/// `makeFormatToolTip`.
const FILENAME_CODES: [(&str, &str); 28] = [
    ("CCYY", "Année, 4 chiffres"),
    ("YY", "Année, 2 derniers chiffres (00-99)"),
    ("MM", "Mois en nombre (01-12)"),
    ("DD", "Jour du mois, avec zéros (01-31)"),
    ("hh", "Heure en format 24h (00-23)"),
    ("mm", "Minutes (00-59)"),
    ("ss", "Secondes (00-59)"),
    ("%", "Un signe %"),
    ("a", "Nom abrégé du jour"),
    ("A", "Nom complet du jour"),
    ("b", "Nom abrégé du mois"),
    ("B", "Nom complet du mois"),
    ("d", "Jour du mois, avec zéros (01-31)"),
    ("H", "Heure en format 24h (00-23)"),
    ("I", "Heure en format 12h (00-23)"),
    ("m", "Mois en nombre (01-12)"),
    ("M", "Minutes (00-59)"),
    ("p", "AM ou PM"),
    ("s", "Temps en secondes depuis l'epoch UNIX"),
    ("S", "Secondes (00-59)"),
    ("y", "Année, 2 derniers chiffres (00-99)"),
    ("Y", "Année"),
    ("z", "Décalage du fuseau horaire depuis l'UTC au format ISO-8601"),
    ("Z", "Nom du fuseau horaire ou abréviation"),
    ("FPS", "Images par seconde"),
    ("CRES", "Résolution de base (canevas)"),
    ("ORES", "Résolution de sortie (mise à l'échelle)"),
    ("VF", "Format vidéo"),
];

/// `FilenameFormatting.completer`.
const FILENAME_COMPLETER: [&str; 15] = [
    "%CCYY-%MM-%DD %hh-%mm-%ss",
    "%YY-%MM-%DD %hh-%mm-%ss",
    "%Y-%m-%d %H-%M-%S",
    "%y-%m-%d %H-%M-%S",
    "%a %Y-%m-%d %H-%M-%S",
    "%A %Y-%m-%d %H-%M-%S",
    "%Y-%b-%d %H-%M-%S",
    "%Y-%B-%d %H-%M-%S",
    "%Y-%m-%d %I-%M-%S-%p",
    "%Y-%m-%d %H-%M-%S-%z",
    "%Y-%m-%d %H-%M-%S-%Z",
    "%FPS",
    "%CRES",
    "%ORES",
    "%VF",
];

const MONITOR_DEFAULT: &str = "Par défaut";
const RESTART: &str = "Le programme doit être redémarré pour que les paramètres prennent effet.";

/// Valeurs de la page, avec les défauts d'OBS (`InitGlobalConfigDefaults`,
/// `InitUserConfigDefaults`, `InitBasicConfigDefaults`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Advanced {
    // global.ini
    pub priority: String,
    pub renderer: String,
    pub browser_accel: bool,
    pub ducking_off: bool,
    // user.ini
    pub confirm_exit: bool,
    pub hotkey_focus: String,
    // basic.ini
    pub color_format: String,
    pub color_space: String,
    pub color_range: String,
    pub sdr_white: i64,
    pub hdr_peak: i64,
    pub monitor_id: String,
    pub monitor_name: String,
    pub filename: String,
    pub overwrite: bool,
    pub rb_prefix: String,
    pub rb_suffix: String,
    pub auto_remux: bool,
    pub delay: bool,
    pub delay_sec: i64,
    pub delay_preserve: bool,
    pub reconnect: bool,
    pub retry_delay: i64,
    pub max_retries: i64,
    pub bind_ip: String,
    pub ip_family: String,
    pub new_socket_loop: bool,
    pub low_latency: bool,
    pub dyn_bitrate: bool,
}

fn st(c: &Config, sec: &str, key: &str, def: &str) -> String {
    c.get_string(sec, key).unwrap_or(def).to_owned()
}

fn bo(c: &Config, sec: &str, key: &str, def: bool) -> bool {
    if c.has_user_value(sec, key) { c.get_bool(sec, key) } else { def }
}

fn int(c: &Config, sec: &str, key: &str, def: i64) -> i64 {
    if c.has_user_value(sec, key) { c.get_int(sec, key) } else { def }
}

/// `SetComboByValue` : valeur absente ⇒ premier élément.
fn in_list(v: String, list: &[(&str, &str)]) -> String {
    if list.iter().any(|(k, _)| *k == v) { v } else { list[0].0.to_owned() }
}

/// Mode de focus lu dans user.ini (`UpdateHotkeyFocusSetting`).
pub(crate) fn hotkey_focus(user: &Config) -> String {
    st(user, "General", "HotkeyFocusType", "NeverDisableHotkeys")
}

/// `ResetHotkeyState` : raccourcis actifs selon le focus de l'application.
pub(crate) fn hotkeys_enabled(focus_type: &str, in_focus: bool) -> bool {
    let in_ok = !focus_type.eq_ignore_ascii_case("DisableHotkeysInFocus");
    let out_ok = !focus_type.eq_ignore_ascii_case("DisableHotkeysOutOfFocus");
    (in_focus && in_ok) || (!in_focus && out_ok)
}

impl Advanced {
    pub fn load(app: &Config, user: &Config, basic: &Config) -> Self {
        let priority = st(app, "General", "ProcessPriority", "Normal");
        let priority = if PRIORITIES.iter().any(|(k, _)| *k == priority) { priority } else { "Normal".into() };
        // `LoadRendererList` : OpenGL n'est proposé que s'il est déjà choisi.
        let renderer = if app.get_string("Video", "Renderer") == Some("OpenGL") { "OpenGL" } else { "Direct3D 11" };
        let focus = hotkey_focus(user);
        Self {
            priority,
            renderer: renderer.to_owned(),
            browser_accel: bo(app, "General", "BrowserHWAccel", true),
            ducking_off: bo(app, "Audio", "DisableAudioDucking", true),
            confirm_exit: bo(user, "General", "ConfirmOnExit", true),
            hotkey_focus: if FOCUS_TYPES.iter().any(|(k, _)| *k == focus) {
                focus
            } else {
                FOCUS_TYPES[0].0.to_owned()
            },
            color_format: in_list(st(basic, "Video", "ColorFormat", "NV12"), &COLOR_FORMATS),
            color_space: in_list(st(basic, "Video", "ColorSpace", "709"), &COLOR_SPACES),
            color_range: in_list(st(basic, "Video", "ColorRange", "Partial"), &COLOR_RANGES),
            sdr_white: int(basic, "Video", "SdrWhiteLevel", 300).clamp(80, 480),
            hdr_peak: int(basic, "Video", "HdrNominalPeakLevel", 1000).clamp(400, 10000),
            monitor_id: st(basic, "Audio", "MonitoringDeviceId", "default"),
            monitor_name: st(basic, "Audio", "MonitoringDeviceName", MONITOR_DEFAULT),
            filename: st(basic, "Output", "FilenameFormatting", "%CCYY-%MM-%DD %hh-%mm-%ss"),
            overwrite: bo(basic, "Output", "OverwriteIfExists", false),
            rb_prefix: st(basic, "SimpleOutput", "RecRBPrefix", "Replay"),
            rb_suffix: st(basic, "SimpleOutput", "RecRBSuffix", ""),
            auto_remux: bo(basic, "Video", "AutoRemux", false),
            delay: bo(basic, "Output", "DelayEnable", false),
            delay_sec: int(basic, "Output", "DelaySec", 20).clamp(1, 1800),
            delay_preserve: bo(basic, "Output", "DelayPreserve", true),
            reconnect: bo(basic, "Output", "Reconnect", true),
            retry_delay: int(basic, "Output", "RetryDelay", 2).clamp(1, 30),
            max_retries: int(basic, "Output", "MaxRetries", 25).clamp(1, 10000),
            bind_ip: st(basic, "Output", "BindIP", "default"),
            ip_family: in_list(st(basic, "Output", "IPFamily", "IPv4+IPv6"), &IP_FAMILIES),
            new_socket_loop: bo(basic, "Output", "NewSocketLoopEnable", false),
            low_latency: bo(basic, "Output", "LowLatencyEnable", false),
            dyn_bitrate: bo(basic, "Output", "DynamicBitrate", false),
        }
    }
}

/// Le formulaire : listes du système, valeurs lues et affichées.
pub(crate) struct AdvancedForm {
    pub original: Advanced,
    pub now: Advanced,
    /// Sorties audio (`obs_enum_audio_monitoring_devices`) : nom, identifiant.
    pub monitors: Vec<(String, String)>,
    /// Adresses des cartes réseau (`netif_get_addrs`) : nom, adresse.
    pub addresses: Vec<(String, String)>,
    /// `AdvancedChangedRestart` : rendu ou accélération du navigateur touchés.
    pub restart: bool,
}

impl AdvancedForm {
    pub fn load(app: &Config, user: &Config, basic: &Config) -> Self {
        let original = Advanced::load(app, user, basic);
        let (monitors, addresses) = if cfg!(test) {
            (Vec::new(), Vec::new())
        } else {
            (crate::props::audio_devices(false), obs_platform::system::network_addresses())
        };
        Self { now: original.clone(), original, monitors, addresses, restart: false }
    }

    pub fn any(&self) -> bool {
        self.now != self.original
    }

    /// Liste de « Périphérique de Monitoring audio » ; un identifiant
    /// inconnu est ajouté en tête, grisé (`SetInvalidValue`).
    fn monitor_items(&self) -> Items {
        let mut v: Items = vec![("default".into(), MONITOR_DEFAULT.into(), true)];
        v.extend(self.monitors.iter().map(|(n, id)| (id.clone(), n.clone(), true)));
        if !v.iter().any(|(id, _, _)| *id == self.original.monitor_id) {
            v.insert(0, (self.original.monitor_id.clone(), self.original.monitor_name.clone(), false));
        }
        v
    }

    fn bind_items(&self) -> Items {
        let mut v: Items = vec![("default".into(), "Interface par défaut".into(), true)];
        v.extend(self.addresses.iter().map(|(n, a)| (a.clone(), n.clone(), true)));
        if !v.iter().any(|(a, _, _)| *a == self.original.bind_ip) {
            v.insert(0, (self.original.bind_ip.clone(), self.original.bind_ip.clone(), false));
        }
        v
    }

    /// `SaveAdvancedSettings` dans `global.ini` : priorité et accélération
    /// du navigateur toujours, le reste s'il a changé. Vrai si
    /// l'atténuation de Windows est à réappliquer.
    pub fn save_app(&self, app: &mut Config) -> bool {
        let (n, o) = (&self.now, &self.original);
        if n.renderer != o.renderer {
            app.set_string("Video", "Renderer", &n.renderer);
        }
        app.set_string("General", "ProcessPriority", &n.priority);
        app.set_bool("General", "BrowserHWAccel", n.browser_accel);
        if n.ducking_off != o.ducking_off {
            app.set_bool("Audio", "DisableAudioDucking", n.ducking_off);
            return true;
        }
        false
    }

    pub fn save_user(&self, user: &mut Config) {
        let (n, o) = (&self.now, &self.original);
        if n.hotkey_focus != o.hotkey_focus {
            user.set_string("General", "HotkeyFocusType", &n.hotkey_focus);
        }
        if n.confirm_exit != o.confirm_exit {
            user.set_bool("General", "ConfirmOnExit", n.confirm_exit);
        }
    }

    /// Partie profil : chaque réglage seulement s'il a changé
    /// (`SaveCheckBox`, `SaveComboData`, `SaveSpinBox`, `SaveEdit`).
    pub fn save_basic(&self, c: &mut Config) {
        let (n, o) = (&self.now, &self.original);
        macro_rules! b {
            ($f:ident, $s:expr, $k:expr) => {
                if n.$f != o.$f {
                    c.set_bool($s, $k, n.$f);
                }
            };
        }
        macro_rules! s {
            ($f:ident, $s:expr, $k:expr) => {
                if n.$f != o.$f {
                    c.set_string($s, $k, &n.$f);
                }
            };
        }
        macro_rules! i {
            ($f:ident, $s:expr, $k:expr) => {
                if n.$f != o.$f {
                    c.set_int($s, $k, n.$f);
                }
            };
        }
        b!(new_socket_loop, "Output", "NewSocketLoopEnable");
        b!(low_latency, "Output", "LowLatencyEnable");
        s!(color_format, "Video", "ColorFormat");
        s!(color_space, "Video", "ColorSpace");
        s!(color_range, "Video", "ColorRange");
        i!(sdr_white, "Video", "SdrWhiteLevel");
        i!(hdr_peak, "Video", "HdrNominalPeakLevel");
        if n.monitor_id != o.monitor_id {
            c.set_string("Audio", "MonitoringDeviceName", &n.monitor_name);
            c.set_string("Audio", "MonitoringDeviceId", &n.monitor_id);
        }
        s!(filename, "Output", "FilenameFormatting");
        s!(rb_prefix, "SimpleOutput", "RecRBPrefix");
        s!(rb_suffix, "SimpleOutput", "RecRBSuffix");
        b!(overwrite, "Output", "OverwriteIfExists");
        b!(delay, "Output", "DelayEnable");
        i!(delay_sec, "Output", "DelaySec");
        b!(delay_preserve, "Output", "DelayPreserve");
        b!(reconnect, "Output", "Reconnect");
        i!(retry_delay, "Output", "RetryDelay");
        i!(max_retries, "Output", "MaxRetries");
        s!(bind_ip, "Output", "BindIP");
        s!(ip_family, "Output", "IPFamily");
        b!(auto_remux, "Video", "AutoRemux");
        b!(dyn_bitrate, "Output", "DynamicBitrate");
    }

    /// `UpdateColorFormatSpaceWarning`.
    fn color_warning(&self) -> Option<&'static str> {
        let f = self.now.color_format.as_str();
        match self.now.color_space.as_str() {
            "2100PQ" | "2100HLG" => match f {
                "P010" | "P216" | "P416" => None,
                "I010" => Some(FORMAT_WARNING),
                _ => Some("Avertissement : Rec. 2100 devrait utiliser un format avec plus de précision."),
            },
            _ => match f {
                "NV12" => None,
                "I010" | "P010" | "P216" | "P416" => Some(
                    "Attention : les formats haute précision sont plus couramment utilisés avec les espaces colorimétriques HDR.",
                ),
                _ => Some(FORMAT_WARNING),
            },
        }
    }
}

const FORMAT_WARNING: &str = "Attention : les formats de couleur autres que NV12/P010 sont principalement destinés à \
                              l'enregistrement, et ne sont pas recommandés pour le streaming. Le streaming peut pâtir \
                              d'une utilisation élevée du CPU due à la conversion de format de couleur.";

// ---------------------------------------------------------------- interface

/// Liste déroulante ; l'élément choisi est affiché même grisé
/// (`SetInvalidValue`). Renvoie vrai quand le choix change.
fn list(ui: &mut egui::Ui, salt: &str, name: &str, current: &mut String, items: &Items, width: f32) -> bool {
    let shown = items.iter().find(|(v, _, _)| v == current).map_or(String::new(), |(_, l, _)| l.clone());
    let mut changed = false;
    let r = egui::ComboBox::from_id_salt(salt).selected_text(shown).width(width).height(360.0).show_ui(ui, |ui| {
        for (v, l, on) in items {
            let r = ui.add_enabled(*on, egui::Button::selectable(v == current, l.as_str()));
            if r.clicked() && v != current {
                v.clone_into(current);
                changed = true;
            }
        }
    });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    changed
}

fn fixed(list: &[(&str, &str)]) -> Items {
    list.iter().map(|(v, l)| ((*v).to_owned(), (*l).to_owned(), true)).collect()
}

/// Champ du format de nom : caractères interdits retirés
/// (`on_filenameFormatting_textEdited`), suggestions qui contiennent le
/// texte saisi (`QCompleter`, `MatchContains`), infobulle des codes.
fn filename_row(ui: &mut egui::Ui, v: &mut String) {
    let name = "Format du nom de fichier";
    let r = ui.add(egui::TextEdit::singleline(v).desired_width(360.0));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    if r.changed() {
        v.retain(|c| !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'));
    }
    let tip: String = FILENAME_CODES.iter().map(|(k, d)| format!("%{k}\t{d}\n")).collect();
    let r = r.on_hover_text(tip.trim_end());
    let id = egui::Id::unique("avance-nom-suggestions");
    let open_before = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let matches: Vec<&str> = if v.is_empty() {
        Vec::new()
    } else {
        FILENAME_COMPLETER.iter().copied().filter(|s| s.contains(v.as_str())).collect()
    };
    let show = !matches.is_empty() && (r.has_focus() || open_before) && !(matches.len() == 1 && matches[0] == v);
    let mut hovered = false;
    if show {
        let area = egui::Area::new(id.with("zone"))
            .order(egui::Order::Foreground)
            .fixed_pos(r.rect.left_bottom())
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(r.rect.width());
                    for s in &matches {
                        if ui.selectable_label(false, *s).clicked() {
                            (*s).clone_into(v);
                        }
                    }
                });
            });
        hovered = area.response.contains_pointer();
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, show && hovered));
}

/// Page Avancé. `protocol` : protocole du service (`UpdateAdvNetworkGroup`) ;
/// `delay_kbps` : débit vidéo + audio du stream (`UpdateStreamDelayEstimate`) ;
/// `remux_mkv` : l'enregistrement se fait en MP4 ou MOV.
pub(crate) fn advanced_page(ui: &mut egui::Ui, f: &mut AdvancedForm, protocol: &str, delay_kbps: i64, remux_mkv: bool) {
    let o = f.original.clone();
    let bind = f.bind_items();
    let n = &mut f.now;
    let mut restart = false;
    group(ui, "Général", |ui| {
        grid(ui, "avance-general", |ui| {
            label(ui, "Priorité du processus", n.priority != o.priority);
            list(ui, "avance-priorite", "Priorité du processus", &mut n.priority, &fixed(&PRIORITIES), 300.0);
            ui.end_row();
            ui.label("");
            check(
                ui,
                &mut n.confirm_exit,
                o.confirm_exit,
                "Afficher un avertissement sur les sorties actives lors de la fermeture",
            );
            ui.end_row();
        });
    });
    group(ui, "Vidéo", |ui| {
        grid(ui, "avance-video", |ui| {
            label(ui, "Rendu", n.renderer != o.renderer);
            let mut r: Items = vec![("Direct3D 11".into(), "Direct3D 11".into(), true)];
            if o.renderer == "OpenGL" {
                r.push(("OpenGL".into(), "OpenGL".into(), true));
            }
            restart |= list(ui, "avance-rendu", "Rendu", &mut n.renderer, &r, 300.0);
            ui.end_row();
            label(ui, "Format de couleur", n.color_format != o.color_format);
            list(ui, "avance-format", "Format de couleur", &mut n.color_format, &fixed(&COLOR_FORMATS), 300.0);
            ui.end_row();
            label(ui, "Espace de couleurs YUV", n.color_space != o.color_space);
            list(ui, "avance-espace", "Espace de couleurs YUV", &mut n.color_space, &fixed(&COLOR_SPACES), 300.0);
            ui.end_row();
            label(ui, "Gamme de couleurs YUV", n.color_range != o.color_range);
            list(ui, "avance-gamme", "Gamme de couleurs YUV", &mut n.color_range, &fixed(&COLOR_RANGES), 300.0);
            ui.end_row();
            label(ui, "Niveau de blanc SDR", n.sdr_white != o.sdr_white);
            spin(ui, "Niveau de blanc SDR", &mut n.sdr_white, 80..=480, " nits", 1.0);
            ui.end_row();
            label(ui, "Niveau de crête nominal HDR", n.hdr_peak != o.hdr_peak);
            spin(ui, "Niveau de crête nominal HDR", &mut n.hdr_peak, 400..=10000, " nits", 1.0);
            ui.end_row();
        });
    });
    group(ui, "Enregistrement", |ui| {
        grid(ui, "avance-enregistrement", |ui| {
            label(ui, "Format du nom de fichier", n.filename != o.filename);
            filename_row(ui, &mut n.filename);
            ui.end_row();
            ui.label("");
            check(ui, &mut n.overwrite, o.overwrite, "Écraser si le fichier existe");
            ui.end_row();
            label(ui, "Nom du fichier du tampon commençant par", n.rb_prefix != o.rb_prefix);
            ui.horizontal(|ui| {
                text(ui, "Nom du fichier du tampon commençant par", &mut n.rb_prefix, 140.0);
                label(ui, "Finissant par", n.rb_suffix != o.rb_suffix);
                text(ui, "Finissant par", &mut n.rb_suffix, 140.0);
            });
            ui.end_row();
            ui.label("");
            let t = if remux_mkv {
                "Convertir automatiquement en mp4 (enregistrer en MKV)"
            } else {
                "Convertir automatiquement en mp4"
            };
            check(ui, &mut n.auto_remux, o.auto_remux, t);
            ui.end_row();
        });
    });
    group(ui, "Retard du stream", |ui| {
        grid(ui, "avance-retard", |ui| {
            ui.label("");
            check(ui, &mut n.delay, o.delay, "Activer");
            ui.end_row();
            let on = n.delay;
            ui.add_enabled_ui(on, |ui| label(ui, "Durée", n.delay_sec != o.delay_sec));
            ui.add_enabled_ui(on, |ui| {
                ui.horizontal(|ui| {
                    spin(ui, "Durée", &mut n.delay_sec, 1..=1800, " s", 1.0);
                    // `MakeMemorySizeString`.
                    let mb = (delay_kbps * n.delay_sec) / 1000 / 8;
                    ui.label(RichText::new(format!("Utilisation estimée de la mémoire : {mb} Mo")).color(PARAGRAPH()));
                });
            });
            ui.end_row();
            ui.label("");
            ui.add_enabled_ui(on, |ui| {
                check(
                    ui,
                    &mut n.delay_preserve,
                    o.delay_preserve,
                    "Préserver le point de coupure (augmente le retard) lors d'une reconnexion",
                )
            });
            ui.end_row();
        });
    });
    group(ui, "Reconnexion automatique", |ui| {
        grid(ui, "avance-reconnexion", |ui| {
            ui.label("");
            check(ui, &mut n.reconnect, o.reconnect, "Activer");
            ui.end_row();
            label(ui, "Délai avant nouvelle tentative", n.retry_delay != o.retry_delay);
            spin(ui, "Délai avant nouvelle tentative", &mut n.retry_delay, 1..=30, " s", 1.0);
            ui.end_row();
            label(ui, "Nombres de tentatives maximales", n.max_retries != o.max_retries);
            spin(ui, "Nombres de tentatives maximales", &mut n.max_retries, 1..=10000, "", 1.0);
            ui.end_row();
        });
    });
    group(ui, "Carte réseau (adresse IP source du flux)", |ui| {
        if !protocol.contains("RTMP") {
            ui.label(
                RichText::new(
                    "Le protocole de streaming actuellement sélectionné ne prend pas en charge la modification des \
                     paramètres réseau.",
                )
                .color(PARAGRAPH()),
            );
            return;
        }
        grid(ui, "avance-reseau", |ui| {
            label(ui, "Famille d'IP", n.ip_family != o.ip_family);
            list(ui, "avance-famille", "Famille d'IP", &mut n.ip_family, &fixed(&IP_FAMILIES), 300.0);
            ui.end_row();
            label(ui, "Lier à :", n.bind_ip != o.bind_ip);
            list(ui, "avance-lier", "Lier à", &mut n.bind_ip, &bind, 360.0);
            ui.end_row();
            ui.label("");
            check(ui, &mut n.new_socket_loop, o.new_socket_loop, "Activer les optimisations réseau");
            ui.end_row();
            ui.label("");
            let on = n.new_socket_loop;
            ui.add_enabled_ui(on, |ui| {
                check(ui, &mut n.low_latency, o.low_latency, "Activer la régulation TCP").on_hover_text(
                    "Tente de rendre le flux RTMP plus coopératif avec les autres applications sensibles à la \
                     latence sur le réseau en régulant la vitesse de transmission.\nCela peut augmenter le risque \
                     d'images perdues sur les connexions instables.",
                )
            });
            ui.end_row();
            ui.label("");
            check(
                ui,
                &mut n.dyn_bitrate,
                o.dyn_bitrate,
                "Ajuster dynamiquement le débit de streaming en cas de congestion réseau (Beta)",
            )
            .on_hover_text(
                "Ajuste automatiquement le débit de streaming pour éviter les pertes d'images en cas de congestion \
                 ou de surcharge réseau.\n\nCela peut augmenter le délai entre vous et vos spectateurs si la \
                 congestion est significative.\nQuand le débit est réduit automatiquement, plusieurs minutes peuvent \
                 s'écouler avant qu'il ne revienne à la normale.\n\nN'est supporté que pour RTMP pour l'instant.",
            );
            ui.end_row();
        });
    });
    group(ui, "Sources", |ui| {
        let before = n.browser_accel;
        check(
            ui,
            &mut n.browser_accel,
            o.browser_accel,
            "Activer l’accélération matérielle de la source « navigateur »",
        );
        restart |= n.browser_accel != before;
    });
    group(ui, "Raccourcis clavier", |ui| {
        grid(ui, "avance-raccourcis", |ui| {
            label(ui, "Comportement selon le focus", n.hotkey_focus != o.hotkey_focus);
            list(ui, "avance-focus", "Comportement selon le focus", &mut n.hotkey_focus, &fixed(&FOCUS_TYPES), 560.0);
            ui.end_row();
        });
    });
    f.restart |= restart;
    // `advancedInfoFrame` : redémarrage, puis avertissement des couleurs.
    if f.restart {
        note(ui, RESTART, true);
    }
    if let Some(w) = f.color_warning() {
        note(ui, w, true);
    }
}

/// Groupe « Avancé » de la page Audio : périphérique d'écoute et
/// atténuation de Windows (le tampon faible latence est dessiné par la
/// page Audio, qui l'enregistre).
pub(crate) fn audio_group(ui: &mut egui::Ui, f: &mut AdvancedForm) {
    let o = f.original.clone();
    let items = f.monitor_items();
    let n = &mut f.now;
    let color = if n.monitor_id != o.monitor_id { WARNING() } else { PARAGRAPH() };
    crate::settings::form_label_colored(ui, "Périphérique de Monitoring audio", color);
    if list(ui, "audio-ecoute", "Périphérique de Monitoring audio", &mut n.monitor_id, &items, 420.0) {
        // `SaveCombo` : le nom affiché part avec l'identifiant.
        n.monitor_name =
            items.iter().find(|(v, _, _)| *v == n.monitor_id).map(|(_, l, _)| l.clone()).unwrap_or_default();
    }
    ui.end_row();
    crate::settings::form_label(ui, "");
    check(ui, &mut n.ducking_off, o.ducking_off, "Désactiver l'atténuation audio de Windows (ducking)");
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valeurs_par_defaut_et_ecriture() {
        let (app, user, basic) = (Config::parse(""), Config::parse(""), Config::parse("[Twitch]\nToken=x\n"));
        let mut f = AdvancedForm::load(&app, &user, &basic);
        let n = &f.now;
        assert_eq!((n.priority.as_str(), n.renderer.as_str()), ("Normal", "Direct3D 11"));
        assert!(n.browser_accel && n.ducking_off && n.confirm_exit && n.reconnect && n.delay_preserve);
        assert_eq!(
            (n.color_format.as_str(), n.color_space.as_str(), n.color_range.as_str()),
            ("NV12", "709", "Partial")
        );
        assert_eq!((n.sdr_white, n.hdr_peak, n.delay_sec, n.retry_delay, n.max_retries), (300, 1000, 20, 2, 25));
        assert_eq!((n.monitor_id.as_str(), n.monitor_name.as_str()), ("default", "Par défaut"));
        assert_eq!(n.filename, "%CCYY-%MM-%DD %hh-%mm-%ss");
        assert_eq!(
            (n.rb_prefix.as_str(), n.bind_ip.as_str(), n.ip_family.as_str()),
            ("Replay", "default", "IPv4+IPv6")
        );
        assert!(!f.any() && f.color_warning().is_none());

        // Rien de touché : seules la priorité et l'accélération vont dans global.ini.
        let (mut a, mut u, mut b) = (Config::parse(""), Config::parse(""), basic);
        assert!(!f.save_app(&mut a));
        f.save_user(&mut u);
        f.save_basic(&mut b);
        assert_eq!(a.get_string("General", "ProcessPriority"), Some("Normal"));
        assert!(a.get_bool("General", "BrowserHWAccel"));
        assert!(!a.has_user_value("Video", "Renderer") && !a.has_user_value("Audio", "DisableAudioDucking"));
        assert_eq!(u.section_names().count(), 0);
        assert_eq!(b.to_ini_string(), "[Twitch]\nToken=x\n");

        f.now.color_format = "I444".into();
        assert_eq!(f.color_warning(), Some(FORMAT_WARNING));
        f.now.color_space = "2100PQ".into();
        f.now.color_format = "P010".into();
        assert!(f.color_warning().is_none());
        f.now.delay = true;
        f.now.delay_sec = 60;
        f.now.ducking_off = false;
        f.now.hotkey_focus = "DisableHotkeysInFocus".into();
        f.now.monitor_id = "{0.0.0}.{x}".into();
        f.now.monitor_name = "Casque".into();
        assert!(f.save_app(&mut a));
        f.save_user(&mut u);
        f.save_basic(&mut b);
        assert!(!a.get_bool("Audio", "DisableAudioDucking"));
        assert_eq!(u.get_string("General", "HotkeyFocusType"), Some("DisableHotkeysInFocus"));
        assert!(!u.has_user_value("General", "ConfirmOnExit"));
        assert_eq!(b.get_string("Video", "ColorSpace"), Some("2100PQ"));
        assert_eq!(b.get_int("Output", "DelaySec"), 60);
        assert!(b.get_bool("Output", "DelayEnable"));
        assert_eq!(b.get_string("Audio", "MonitoringDeviceName"), Some("Casque"));
        assert!(!b.has_user_value("Output", "Reconnect"));
    }

    #[test]
    fn valeurs_inconnues_et_focus() {
        let app = Config::parse("[General]\nProcessPriority=Turbo\n[Video]\nRenderer=OpenGL\n");
        let basic = Config::parse(
            "[Video]\nColorSpace=xyz\nSdrWhiteLevel=9999\n[Audio]\nMonitoringDeviceId={disparu}\n\
             MonitoringDeviceName=Ancien casque\n[Output]\nBindIP=10.0.0.9\n",
        );
        let f = AdvancedForm::load(&app, &Config::parse(""), &basic);
        assert_eq!((f.now.priority.as_str(), f.now.renderer.as_str()), ("Normal", "OpenGL"));
        assert_eq!((f.now.color_space.as_str(), f.now.sdr_white), ("sRGB", 480));
        // Identifiants inconnus : gardés, affichés en tête et grisés.
        assert_eq!(f.monitor_items()[0], ("{disparu}".into(), "Ancien casque".into(), false));
        assert_eq!(f.bind_items()[0], ("10.0.0.9".into(), "10.0.0.9".into(), false));
        assert!(hotkeys_enabled("NeverDisableHotkeys", true) && hotkeys_enabled("NeverDisableHotkeys", false));
        assert!(!hotkeys_enabled("DisableHotkeysInFocus", true) && hotkeys_enabled("DisableHotkeysInFocus", false));
        assert!(
            hotkeys_enabled("DisableHotkeysOutOfFocus", true) && !hotkeys_enabled("DisableHotkeysOutOfFocus", false)
        );
    }
}
