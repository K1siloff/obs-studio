//! Page Général des paramètres (`LoadGeneralSettings`,
//! `SaveGeneralSettings`) : les réglages de user.ini qui agissent dans ce
//! logiciel. Masquer les fenêtres aux captures, alignement magnétique des
//! sources, aperçu (débordement, zones sûres, guides d'espacement),
//! options du mode studio. Les autres (diffusion, enregistrement,
//! projecteurs, multivue, zone de notification) arriveront avec ces
//! fonctions.

use crate::settings::group;
use crate::theme::*;
use eframe::egui::{self, RichText};
use obs_config::{Config, OpenType};
use std::path::Path;

/// Valeurs par défaut d'`OBSApp::InitGlobalConfigDefaults`.
const DEFAULT_SNAP_DISTANCE: f64 = 5.0;

/// Options du mode studio lues dans user.ini.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StudioOptions {
    /// `TransitionOnDoubleClick`
    pub double_click: bool,
    /// `StudioModeLabels` (vrai par défaut)
    pub labels: bool,
    /// `StudioPortraitLayout` : aperçu au-dessus du programme.
    pub portrait: bool,
}

impl Default for StudioOptions {
    fn default() -> Self {
        Self { double_click: false, labels: true, portrait: false }
    }
}

/// Groupe « Aperçu » : débordement, zones sûres, guides d'espacement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewOptions {
    /// `OverflowHidden` : pas de motif hors du canevas.
    pub overflow_hidden: bool,
    /// `OverflowAlwaysVisible` : pour toutes les sources, pas seulement
    /// celle qui est choisie.
    pub overflow_always: bool,
    /// `OverflowSelectionHidden` : même pour une source masquée.
    pub overflow_invisible: bool,
    /// `ShowSafeAreas` (EBU R 95).
    pub safe_areas: bool,
    /// `SpacingHelpersEnabled` (vrai par défaut).
    pub spacing: bool,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            overflow_hidden: false,
            overflow_always: false,
            overflow_invisible: false,
            safe_areas: false,
            spacing: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct General {
    pub hide_capture: bool,
    pub snapping: bool,
    pub screen: bool,
    pub center: bool,
    pub sources: bool,
    pub distance: f64,
    pub studio: StudioOptions,
    pub preview: PreviewOptions,
    /// `[General] AutomaticCollectionSearch` (importateur).
    pub auto_search: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            hide_capture: false,
            snapping: true,
            screen: true,
            center: false,
            sources: true,
            distance: DEFAULT_SNAP_DISTANCE,
            studio: StudioOptions::default(),
            preview: PreviewOptions::default(),
            auto_search: false,
        }
    }
}

const SECTION: &str = "BasicWindow";

impl General {
    /// Lit user.ini, avec les valeurs par défaut d'OBS pour ce qui manque.
    pub fn from_config(c: &Config) -> Self {
        let d = Self::default();
        let b = |k: &str, def: bool| if c.get_string(SECTION, k).is_some() { c.get_bool(SECTION, k) } else { def };
        let distance = if c.get_string(SECTION, "SnapDistance").is_some() {
            c.get_double(SECTION, "SnapDistance")
        } else {
            d.distance
        };
        Self {
            hide_capture: b("HideOBSWindowsFromCapture", d.hide_capture),
            snapping: b("SnappingEnabled", d.snapping),
            screen: b("ScreenSnapping", d.screen),
            center: b("CenterSnapping", d.center),
            sources: b("SourceSnapping", d.sources),
            distance,
            studio: StudioOptions {
                double_click: b("TransitionOnDoubleClick", d.studio.double_click),
                labels: b("StudioModeLabels", d.studio.labels),
                portrait: b("StudioPortraitLayout", d.studio.portrait),
            },
            preview: PreviewOptions {
                overflow_hidden: b("OverflowHidden", d.preview.overflow_hidden),
                overflow_always: b("OverflowAlwaysVisible", d.preview.overflow_always),
                overflow_invisible: b("OverflowSelectionHidden", d.preview.overflow_invisible),
                safe_areas: b("ShowSafeAreas", d.preview.safe_areas),
                spacing: b("SpacingHelpersEnabled", d.preview.spacing),
            },
            auto_search: c.get_bool("General", "AutomaticCollectionSearch"),
        }
    }

    pub fn read(dir: Option<&Path>) -> Self {
        dir.and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok())
            .map_or_else(Self::default, |c| Self::from_config(&c))
    }
}

/// Réglages de la page qui servent à OBS (langue, mises à jour, sorties,
/// projecteurs, zone de notification, multiview) : lus et écrits comme
/// `LoadGeneralSettings` / `SaveGeneralSettings`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Extra {
    /// `[General] Language` de user.ini (langue choisie au chargement).
    pub language: String,
    /// global.ini : `EnableAutoUpdates`, `UpdateBranch`.
    pub auto_updates: bool,
    pub branch: String,
    /// basic.ini : `[General] OpenStatsOnStartup`.
    pub open_stats: bool,
    pub warn_start: bool,
    pub warn_stop: bool,
    pub warn_rec_stop: bool,
    pub record_streaming: bool,
    pub keep_record: bool,
    pub replay_streaming: bool,
    pub keep_replay: bool,
    pub tray: bool,
    pub tray_started: bool,
    pub tray_always: bool,
    pub projector_cursor: bool,
    pub projector_top: bool,
    pub save_projectors: bool,
    pub close_projectors: bool,
    pub mv_mouse: bool,
    pub mv_names: bool,
    pub mv_areas: bool,
    /// `MultiviewLayout` (valeur de `MultiviewLayout`, pas l'index).
    pub mv_layout: i64,
}

/// Dossier `data/obs-studio` de l'OBS installé.
pub(crate) fn obs_data_dir() -> Option<std::path::PathBuf> {
    let d = crate::encoder_props::obs_bin_dir()?.parent()?.parent()?.join("data").join("obs-studio");
    d.is_dir().then_some(d)
}

/// `GetLocaleNames` : sections de locale.ini (étiquette, nom).
pub(crate) fn locale_names(data: &Path) -> Vec<(String, String)> {
    let Ok(c) = Config::open(data.join("locale.ini"), OpenType::Existing) else { return Vec::new() };
    c.section_names().map(|t| (t.to_owned(), c.get_string(t, "Name").unwrap_or("").to_owned())).collect()
}

/// `GetPreferredLocales` : langues de Windows ramenées à celles d'OBS.
fn preferred_locales(windows: &[String], obs: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in windows {
        let mut lang_match = String::new();
        let mut found = None;
        for (l, _) in obs {
            if w.get(..l.len()) == Some(l.as_str()) {
                found = Some(l.clone());
                break;
            }
            if lang_match.is_empty() && l.get(..2) == w.get(..2) {
                lang_match.clone_from(l);
            }
        }
        let m = found.unwrap_or(lang_match);
        if !m.is_empty() && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// `OBSApp::InitLocale` : langue choisie, sinon la première langue de
/// Windows qu'OBS sait afficher, sinon l'anglais.
/// `data` : dossier d'OBS installé, `None` pour les langues livrées ici.
pub(crate) fn current_locale(
    user: &Config,
    obs: &[(String, String)],
    windows: &[String],
    data: Option<&Path>,
) -> String {
    const DEFAULT: &str = "en-US";
    if user.has_user_value("General", "Language")
        && let Some(l) = user.get_string("General", "Language")
        && !l.is_empty()
    {
        return l.to_owned();
    }
    for l in preferred_locales(windows, obs) {
        if l == DEFAULT {
            break;
        }
        if data.is_none_or(|d| d.join("locale").join(format!("{l}.ini")).is_file()) {
            return l;
        }
    }
    DEFAULT.to_owned()
}

/// Un canal de mise à jour (`UpdateBranch`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Branch {
    pub name: String,
    pub display: String,
    pub description: String,
    pub enabled: bool,
    pub visible: bool,
}

/// `OBSApp::GetBranches` : « stable » puis ceux de `updates/branches.json`
/// pour Windows.
pub(crate) fn branches(obs_dir: Option<&Path>) -> Vec<Branch> {
    let mut out = vec![Branch {
        name: "stable".into(),
        display: String::new(),
        description: String::new(),
        enabled: true,
        visible: true,
    }];
    let Some(text) = obs_dir.and_then(|d| std::fs::read_to_string(d.join("updates/branches.json")).ok()) else {
        return out;
    };
    if let Ok(serde_json::Value::Array(list)) = serde_json::from_str::<serde_json::Value>(&text) {
        for b in list {
            let s = |k: &str| b.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
            let f = |k: &str| b.get(k).and_then(serde_json::Value::as_bool).unwrap_or(false);
            if !f("windows") {
                continue;
            }
            out.push(Branch {
                name: s("name"),
                display: s("display_name"),
                description: s("description"),
                enabled: f("enabled"),
                visible: f("visible"),
            });
        }
    }
    out
}

/// `LoadBranchesList` : (valeur, libellé, actif), et le canal affiché.
pub(crate) fn branch_items(list: &[Branch], config: &str) -> (Vec<(String, String, bool)>, String) {
    let mut items = Vec::new();
    let mut removed = true;
    for b in list {
        if b.name == config {
            removed = false;
        }
        if !b.visible && b.name != config {
            continue;
        }
        // `TranslateBranchInfo` : textes d'OBS pour les canaux connus.
        let (name, desc) = match b.name.as_str() {
            "stable" => ("Stable".to_owned(), "Dernière version stable".to_owned()),
            "beta" => {
                ("Bêtas / Versions de pré-sortie".to_owned(), "Pré-versions potentiellement instables".to_owned())
            }
            _ => (b.display.clone(), b.description.clone()),
        };
        let mut t = format!("{name} - {desc}");
        if !b.enabled {
            t = format!("(Désactivé) {t}");
        } else if b.name == "stable" {
            t.push_str(" (par défaut)");
        }
        items.push((b.name.clone(), t, b.enabled));
    }
    let cur = if config.is_empty() || removed { "stable".to_owned() } else { config.to_owned() };
    (items, cur)
}

/// `MultiviewLayout`, dans l'ordre de la liste d'OBS.
pub(crate) const MULTIVIEW_LAYOUTS: [(i64, &str); 10] = [
    (0, "Horizontal, Haut (8 Scènes)"),
    (1, "Horizontal, Bas (8 Scènes)"),
    (2, "Vertical, Gauche (8 Scènes)"),
    (3, "Vertical, Droite (8 Scènes)"),
    (5, "Horizontal, Haut (18 Scènes)"),
    (4, "Horizontal, Haut (24 Scènes)"),
    (6, "Scènes seulement (4 Scènes)"),
    (7, "Scènes seulement (9 Scènes)"),
    (8, "Scènes seulement (16 Scènes)"),
    (9, "Scènes seulement (25 Scènes)"),
];

impl Extra {
    /// `app` : global.ini ; `user` : user.ini ; `basic` : basic.ini du profil.
    pub fn load(app: &Config, user: &Config, basic: &Config, language: String, branch: String) -> Self {
        let b = |c: &Config, sec: &str, k: &str, d: bool| if c.has_user_value(sec, k) { c.get_bool(sec, k) } else { d };
        let w = |k: &str, d: bool| b(user, SECTION, k, d);
        Self {
            language,
            auto_updates: b(app, "General", "EnableAutoUpdates", true),
            branch,
            open_stats: b(basic, "General", "OpenStatsOnStartup", false),
            warn_start: w("WarnBeforeStartingStream", false),
            warn_stop: w("WarnBeforeStoppingStream", false),
            warn_rec_stop: w("WarnBeforeStoppingRecord", false),
            record_streaming: w("RecordWhenStreaming", false),
            keep_record: w("KeepRecordingWhenStreamStops", false),
            replay_streaming: w("ReplayBufferWhileStreaming", false),
            keep_replay: w("KeepReplayBufferStreamStops", false),
            tray: w("SysTrayEnabled", true),
            tray_started: w("SysTrayWhenStarted", false),
            tray_always: w("SysTrayMinimizeToTray", false),
            projector_cursor: w("HideProjectorCursor", false),
            projector_top: w("ProjectorAlwaysOnTop", false),
            save_projectors: w("SaveProjectors", false),
            close_projectors: w("CloseExistingProjectors", false),
            mv_mouse: w("MultiviewMouseSwitch", true),
            mv_names: w("MultiviewDrawNames", true),
            mv_areas: w("MultiviewDrawAreas", true),
            mv_layout: user.get_int(SECTION, "MultiviewLayout"),
        }
    }
}

/// Le formulaire : valeurs affichées et valeurs lues (une case modifiée
/// est écrite, comme `WidgetChanged`).
#[derive(Clone, Debug, Default)]
pub(crate) struct GeneralForm {
    pub now: General,
    pub original: General,
    pub extra: Extra,
    pub extra_original: Extra,
    /// Langues d'OBS (étiquette, nom), triées par nom comme sa liste.
    pub languages: Vec<(String, String)>,
    /// Canaux de mise à jour proposés (valeur, libellé, actif).
    pub branches: Vec<(String, String, bool)>,
}

impl GeneralForm {
    pub fn load(u: &Config, app: &Config, basic: &Config, obs_dir: Option<&Path>) -> Self {
        let g = General::from_config(u);
        let (data, windows) = if cfg!(test) {
            (None, Vec::new())
        } else {
            (obs_data_dir(), obs_platform::system::preferred_ui_languages())
        };
        let mut languages = match &data {
            Some(d) => locale_names(d),
            None if cfg!(test) => Vec::new(),
            // Sans OBS installé : les langues livrées ici.
            None => crate::langue::names(),
        };
        let language = match &data {
            _ if !languages.is_empty() => current_locale(u, &languages, &windows, data.as_deref()),
            _ => u.get_string("General", "Language").unwrap_or("en-US").to_owned(),
        };
        // `SetCurrentIndex` sans correspondance : le premier élément ajouté.
        let language = if languages.is_empty() || languages.iter().any(|(t, _)| *t == language) {
            language
        } else {
            languages[0].0.clone()
        };
        languages.sort_by(|a, b| a.1.cmp(&b.1));
        let (branches, branch) =
            branch_items(&branches(obs_dir), app.get_string("General", "UpdateBranch").unwrap_or(""));
        let extra = Extra::load(app, u, basic, language, branch);
        Self { now: g, original: g, extra_original: extra.clone(), extra, languages, branches }
    }

    pub fn any(&self) -> bool {
        self.now != self.original || self.extra != self.extra_original
    }

    /// Partie global.ini (mises à jour) : vrai s'il y a quelque chose à écrire.
    pub fn app_changed(&self) -> bool {
        let (n, o) = (&self.extra, &self.extra_original);
        n.auto_updates != o.auto_updates || n.branch != o.branch
    }

    pub fn save_app(&self, app: &mut Config) {
        let (n, o) = (&self.extra, &self.extra_original);
        if n.auto_updates != o.auto_updates {
            app.set_bool("General", "EnableAutoUpdates", n.auto_updates);
        }
        if n.branch != o.branch {
            app.set_string("General", "UpdateBranch", &n.branch);
        }
    }

    /// Partie basic.ini : statistiques au démarrage.
    pub fn save_basic(&self, c: &mut Config) {
        if self.extra.open_stats != self.extra_original.open_stats {
            c.set_bool("General", "OpenStatsOnStartup", self.extra.open_stats);
        }
    }

    /// `SaveGeneralSettings` : seulement ce qui a changé.
    pub fn save(&self, u: &mut Config) {
        let (n, o) = (&self.now, &self.original);
        let mut b = |k: &str, a: bool, b: bool| {
            if a != b {
                u.set_bool(SECTION, k, a);
            }
        };
        b("HideOBSWindowsFromCapture", n.hide_capture, o.hide_capture);
        b("SnappingEnabled", n.snapping, o.snapping);
        b("ScreenSnapping", n.screen, o.screen);
        b("CenterSnapping", n.center, o.center);
        b("SourceSnapping", n.sources, o.sources);
        b("TransitionOnDoubleClick", n.studio.double_click, o.studio.double_click);
        b("StudioModeLabels", n.studio.labels, o.studio.labels);
        b("StudioPortraitLayout", n.studio.portrait, o.studio.portrait);
        let (np, op) = (n.preview, o.preview);
        b("OverflowHidden", np.overflow_hidden, op.overflow_hidden);
        b("OverflowAlwaysVisible", np.overflow_always, op.overflow_always);
        b("OverflowSelectionHidden", np.overflow_invisible, op.overflow_invisible);
        b("ShowSafeAreas", np.safe_areas, op.safe_areas);
        b("SpacingHelpersEnabled", np.spacing, op.spacing);
        if n.auto_search != o.auto_search {
            u.set_bool("General", "AutomaticCollectionSearch", n.auto_search);
        }
        if n.distance != o.distance {
            u.set_double(SECTION, "SnapDistance", n.distance);
        }
        let (n, o) = (&self.extra, &self.extra_original);
        if n.language != o.language {
            u.set_string("General", "Language", &n.language);
        }
        // Toujours réécrits, comme OBS.
        u.set_bool(SECTION, "WarnBeforeStartingStream", n.warn_start);
        u.set_bool(SECTION, "WarnBeforeStoppingStream", n.warn_stop);
        u.set_bool(SECTION, "WarnBeforeStoppingRecord", n.warn_rec_stop);
        let mut b = |k: &str, a: bool, b: bool| {
            if a != b {
                u.set_bool(SECTION, k, a);
            }
        };
        b("HideProjectorCursor", n.projector_cursor, o.projector_cursor);
        b("ProjectorAlwaysOnTop", n.projector_top, o.projector_top);
        b("RecordWhenStreaming", n.record_streaming, o.record_streaming);
        b("KeepRecordingWhenStreamStops", n.keep_record, o.keep_record);
        b("ReplayBufferWhileStreaming", n.replay_streaming, o.replay_streaming);
        b("KeepReplayBufferStreamStops", n.keep_replay, o.keep_replay);
        b("SysTrayEnabled", n.tray, o.tray);
        b("SysTrayWhenStarted", n.tray_started, o.tray_started);
        b("SysTrayMinimizeToTray", n.tray_always, o.tray_always);
        b("SaveProjectors", n.save_projectors, o.save_projectors);
        b("CloseExistingProjectors", n.close_projectors, o.close_projectors);
        b("MultiviewMouseSwitch", n.mv_mouse, o.mv_mouse);
        b("MultiviewDrawNames", n.mv_names, o.mv_names);
        b("MultiviewDrawAreas", n.mv_areas, o.mv_areas);
        if n.mv_layout != o.mv_layout {
            u.set_int(SECTION, "MultiviewLayout", n.mv_layout);
        }
    }
}

const HIDE_TIP: &str = "Ce paramètre masquera toutes les fenêtres d'OBS Studio qui ne sont pas des projecteurs, empêchant \
                        ainsi la capture par OBS et affectera\nd'autres applications comme les logiciels de \
                        visio-conférence, de partage d'écran, de dépannage à distance, de capture d'écran et autres \
                        types de capture.";
const HIDE_MSG: &str = "L'activation de ce paramètre option permet de masquer toutes les fenêtres d'OBS Studio qui ne \
                        sont pas sur un projecteur afin qu'elles ne soient pas capturées par OBS et affectent \
                        d'autres applications, telles que les visio-conférences, le partage d'écran, l'assistance à \
                        distance, les captures d'écran et d'autres logiciels de capture.";

/// Case cochée, en orange quand elle diffère de ce qui est enregistré.
pub(crate) fn check(ui: &mut egui::Ui, v: &mut bool, original: bool, text: &str) -> egui::Response {
    let color = if *v != original { WARNING() } else { PARAGRAPH() };
    ui.checkbox(v, RichText::new(text).color(color))
}

/// `rb_on` : tampon de relecture coché sur la page Sortie
/// (`UpdateAutomaticReplayBufferCheckboxes`).
pub(crate) fn general_page(ui: &mut egui::Ui, f: &mut GeneralForm, rb_on: bool) {
    use crate::settings_output::{combo, grid, label};
    let o = f.original;
    let (x, xo) = (&mut f.extra, f.extra_original.clone());
    let n = &mut f.now;
    group(ui, "Général", |ui| {
        grid(ui, "general-langue", |ui| {
            label(ui, "Langue", x.language != xo.language);
            // Sans OBS installé (pas de locale.ini) : la langue enregistrée.
            let items: Vec<(String, String, bool)> = if f.languages.is_empty() {
                vec![(x.language.clone(), x.language.clone(), true)]
            } else {
                f.languages.iter().map(|(t, n)| (t.clone(), n.clone(), true)).collect()
            };
            if let Some(v) = combo(ui, "general-langue-liste", "Langue", &x.language, &items, "", 260.0) {
                x.language = v;
            }
            ui.end_row();
        });
        ui.label(
            RichText::new(
                "Ce logiciel change de langue aussitôt. Ses propres textes existent en français et en anglais.",
            )
            .small()
            .color(ICON()),
        );
        check(ui, &mut x.open_stats, xo.open_stats, "Ouvrir la boîte de dialogue des statistiques au démarrage");
        check(ui, &mut n.hide_capture, o.hide_capture, "Masquer les fenêtre d'OBS sur la capture d'écran")
            .on_hover_text(HIDE_TIP);
        if n.hide_capture && !o.hide_capture {
            ui.label(RichText::new(HIDE_MSG).small().color(ICON()));
        }
    });
    group(ui, "Mises à jour", |ui| {
        grid(ui, "general-maj", |ui| {
            label(ui, "Canal de mise à jour", x.branch != xo.branch);
            if let Some(v) = combo(ui, "general-canal", "Canal de mise à jour", &x.branch, &f.branches, "", 460.0) {
                x.branch = v;
            }
            ui.end_row();
        });
        check(ui, &mut x.auto_updates, xo.auto_updates, "Vérifier automatiquement les mises à jour au démarrage");
    });
    group(ui, "Sortie", |ui| {
        check(
            ui,
            &mut x.warn_start,
            xo.warn_start,
            "Afficher une boîte de dialogue de confirmation au démarrage d'un stream",
        );
        check(
            ui,
            &mut x.warn_stop,
            xo.warn_stop,
            "Afficher une boîte de dialogue de confirmation à l'arrêt d'un stream",
        );
        check(ui, &mut x.warn_rec_stop, xo.warn_rec_stop, "Demander confirmation avant d'arrêter un enregistrement");
        check(ui, &mut x.record_streaming, xo.record_streaming, "Enregistrer automatiquement lors d'un stream");
        let on = x.record_streaming;
        ui.add_enabled_ui(on, |ui| {
            check(ui, &mut x.keep_record, xo.keep_record, "Continuer à enregistrer lorsque le stream s’arrête")
        });
        ui.add_enabled_ui(rb_on, |ui| {
            check(
                ui,
                &mut x.replay_streaming,
                xo.replay_streaming,
                "Démarrer automatiquement le tampon de relecture lors d'un stream",
            )
        });
        let on = rb_on && x.replay_streaming;
        ui.add_enabled_ui(on, |ui| {
            check(
                ui,
                &mut x.keep_replay,
                xo.keep_replay,
                "Garder le tampon de relecture actif lors de l'arrêt du stream",
            )
        });
    });
    group(ui, "Déclenchement d'alignement des sources", |ui| {
        check(ui, &mut n.snapping, o.snapping, "Activer");
        ui.add_enabled_ui(n.snapping, |ui| {
            ui.horizontal(|ui| {
                let color = if n.distance != o.distance { WARNING() } else { PARAGRAPH() };
                ui.label(RichText::new("Sensibilité du déclenchement").color(color));
                let r = ui.add(
                    egui::DragValue::new(&mut n.distance)
                        .range(0.0..=99.99)
                        .speed(0.5)
                        .fixed_decimals(1)
                        .custom_formatter(|v, _| format!("{v:.1}").replace('.', ",")),
                );
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Sensibilité du déclenchement")
                });
            });
            check(ui, &mut n.screen, o.screen, "Déclencher avec les bords de l'écran");
            check(ui, &mut n.sources, o.sources, "Déclencher avec d'autres sources");
            check(ui, &mut n.center, o.center, "Déclencher avec le centre de l'écran");
        });
    });
    group(ui, "Projecteurs", |ui| {
        check(ui, &mut x.projector_cursor, xo.projector_cursor, "Cacher le curseur sur les projecteurs");
        check(ui, &mut x.projector_top, xo.projector_top, "Projecteurs toujours au premier plan");
        check(ui, &mut x.save_projectors, xo.save_projectors, "Enregistrer les projecteurs en quittant");
        check(ui, &mut x.close_projectors, xo.close_projectors, "Limiter à un projecteur plein écran par écran");
    });
    group(ui, "Zone de notifications", |ui| {
        check(ui, &mut x.tray, xo.tray, "Activer");
        let on = x.tray;
        ui.add_enabled_ui(on, |ui| {
            check(ui, &mut x.tray_started, xo.tray_started, "Réduire dans la zone de notification dès le démarrage")
        });
        ui.add_enabled_ui(on, |ui| {
            check(
                ui,
                &mut x.tray_always,
                xo.tray_always,
                "Toujours réduire dans la zone de notification au lieu de la barre des tâches",
            )
        });
    });
    group(ui, "Aperçu", |ui| {
        let (p, op) = (&mut n.preview, o.preview);
        check(ui, &mut p.overflow_hidden, op.overflow_hidden, "Masquer le débordement");
        check(ui, &mut p.overflow_always, op.overflow_always, "Débordement toujours visible");
        check(
            ui,
            &mut p.overflow_invisible,
            op.overflow_invisible,
            "Afficher le débordement même si la source est invisible",
        );
        check(ui, &mut p.safe_areas, op.safe_areas, "Afficher les zones sûres (EBU R 95)");
        check(ui, &mut p.spacing, op.spacing, "Afficher les guides d'alignement des pixels");
    });
    group(ui, "Importateurs", |ui| {
        check(
            ui,
            &mut n.auto_search,
            o.auto_search,
            "Rechercher des collections de scènes dans les emplacements connus",
        );
    });
    group(ui, "Mode studio", |ui| {
        check(
            ui,
            &mut n.studio.double_click,
            o.studio.double_click,
            "Effectuer la transition vers la scène en cas de double clic",
        );
        check(ui, &mut n.studio.portrait, o.studio.portrait, "Activer la mise en page portrait/verticale");
        check(ui, &mut n.studio.labels, o.studio.labels, "Afficher les étiquettes d'aperçu ou de programme");
    });
    group(ui, "Multiview", |ui| {
        check(ui, &mut x.mv_mouse, xo.mv_mouse, "Cliquez pour changer de scène");
        check(ui, &mut x.mv_names, xo.mv_names, "Montrer les noms des scènes");
        check(ui, &mut x.mv_areas, xo.mv_areas, "Afficher les zones sûres (EBU R 95)");
        grid(ui, "general-multiview", |ui| {
            label(ui, "Disposition du multiview", x.mv_layout != xo.mv_layout);
            let items: Vec<(String, String, bool)> =
                MULTIVIEW_LAYOUTS.iter().map(|(v, l)| (v.to_string(), (*l).to_owned(), true)).collect();
            let cur = x.mv_layout.to_string();
            if let Some(v) = combo(ui, "general-multiview-liste", "Disposition du multiview", &cur, &items, "", 300.0)
                && let Ok(v) = v.parse()
            {
                x.mv_layout = v;
            }
            ui.end_row();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valeurs_par_defaut_et_ecriture_des_seuls_changements() {
        let c = Config::parse("[BasicWindow]\nSnapDistance=10\nCenterSnapping=true\n");
        let e = Config::parse("");
        let mut f = GeneralForm::load(&c, &e, &e, None);
        assert_eq!(f.now.distance, 10.0);
        assert!(f.now.center && f.now.snapping && f.now.screen && f.now.sources);
        assert!(f.now.studio.labels && !f.now.studio.double_click && !f.now.studio.portrait);
        assert!(!f.any());
        f.now.studio.double_click = true;
        f.now.distance = 7.5;
        assert!(f.any());
        let mut out = Config::parse("");
        f.save(&mut out);
        assert!(out.get_bool(SECTION, "TransitionOnDoubleClick"));
        assert_eq!(out.get_double(SECTION, "SnapDistance"), 7.5);
        // Le reste n'est pas écrit.
        assert_eq!(out.get_string(SECTION, "SnappingEnabled"), None);
        assert_eq!(out.get_string(SECTION, "StudioModeLabels"), None);
        assert!(General::from_config(&out).studio.double_click);
        // Groupe Aperçu : guides d'espacement allumés par défaut.
        assert!(f.now.preview.spacing && !f.now.preview.safe_areas);
        f.original = f.now;
        f.now.preview.safe_areas = true;
        f.now.preview.spacing = false;
        let mut out = Config::parse("");
        f.save(&mut out);
        assert!(out.get_bool(SECTION, "ShowSafeAreas"));
        assert!(!out.get_bool(SECTION, "SpacingHelpersEnabled"));
        assert_eq!(out.get_string(SECTION, "OverflowHidden"), None);
    }

    #[test]
    fn langue_canaux_et_reglages_pour_obs() {
        let obs = vec![
            ("de-DE".to_owned(), "Deutsch".to_owned()),
            ("en-GB".to_owned(), "English (UK)".to_owned()),
            ("en-US".to_owned(), "English".to_owned()),
            ("fr-FR".to_owned(), "Français".to_owned()),
        ];
        // Windows « fr-CA » : même langue, « fr-FR » ; doublons retirés.
        let win = vec!["fr-CA".to_owned(), "fr-FR".to_owned(), "de-DE".to_owned()];
        assert_eq!(preferred_locales(&win, &obs), ["fr-FR", "de-DE"]);
        let dir = std::env::temp_dir().join(format!("obs-rs-locale-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("locale")).unwrap();
        std::fs::write(dir.join("locale/fr-FR.ini"), "").unwrap();
        let empty = Config::parse("");
        assert_eq!(current_locale(&empty, &obs, &win, Some(&dir)), "fr-FR");
        assert_eq!(current_locale(&empty, &obs, &["de-DE".to_owned()], Some(&dir)), "en-US");
        let chosen = Config::parse("[General]\nLanguage=en-GB\n");
        assert_eq!(current_locale(&chosen, &obs, &win, Some(&dir)), "en-GB");
        std::fs::create_dir_all(dir.join("updates")).unwrap();
        std::fs::write(
            dir.join("updates/branches.json"),
            r#"[{"name":"beta","display_name":"Beta","description":"Pre","visible":true,"enabled":true,"windows":true},
                {"name":"mac","display_name":"M","description":"","visible":true,"enabled":true,"windows":false},
                {"name":"old","display_name":"Old","description":"Ancien","visible":false,"enabled":false,"windows":true}]"#,
        )
        .unwrap();
        let list = branches(Some(&dir));
        assert_eq!(list.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["stable", "beta", "old"]);
        let (items, cur) = branch_items(&list, "");
        assert_eq!(cur, "stable");
        assert_eq!(items[0].1, "Stable - Dernière version stable (par défaut)");
        assert_eq!(items[1].1, "Bêtas / Versions de pré-sortie - Pré-versions potentiellement instables");
        assert_eq!(items.len(), 2);
        // Canal caché mais choisi : affiché, grisé, « (Désactivé) ».
        let (items, cur) = branch_items(&list, "old");
        assert_eq!(cur, "old");
        assert_eq!(items[2], ("old".to_owned(), "(Désactivé) Old - Ancien".to_owned(), false));
        assert_eq!(branch_items(&list, "disparu").1, "stable");
        std::fs::remove_dir_all(&dir).ok();

        // Défauts d'OBS et écriture.
        let mut f = GeneralForm::load(&empty, &empty, &empty, None);
        let x = &f.extra;
        assert!(x.auto_updates && x.tray && x.mv_mouse && x.mv_names && x.mv_areas);
        assert!(!x.open_stats && !x.warn_start && !x.record_streaming && x.mv_layout == 0);
        f.extra.open_stats = true;
        f.extra.branch = "beta".into();
        f.extra.mv_layout = 5;
        f.extra.tray = false;
        let (mut u, mut a, mut b) = (Config::parse(""), Config::parse(""), Config::parse(""));
        f.save(&mut u);
        assert!(f.app_changed());
        f.save_app(&mut a);
        f.save_basic(&mut b);
        assert!(b.get_bool("General", "OpenStatsOnStartup"));
        assert_eq!(a.get_string("General", "UpdateBranch"), Some("beta"));
        assert!(!a.has_user_value("General", "EnableAutoUpdates"));
        assert_eq!(u.get_int(SECTION, "MultiviewLayout"), 5);
        assert!(!u.get_bool(SECTION, "SysTrayEnabled"));
        // Avertissements toujours réécrits ; le reste seulement s'il change.
        assert!(u.has_user_value(SECTION, "WarnBeforeStartingStream"));
        assert!(!u.has_user_value(SECTION, "SaveProjectors"));
        assert!(!u.has_user_value("General", "Language"));
    }

    /// Sur une machine où OBS est installé : langue déduite comme OBS.
    #[test]
    #[ignore]
    fn langue_reelle() {
        let data = obs_data_dir().expect("OBS installé");
        let names = locale_names(&data);
        let win = obs_platform::system::preferred_ui_languages();
        let user = Config::parse("");
        let l = current_locale(&user, &names, &win, Some(&data));
        println!("{} langues, Windows {:?} => {l}", names.len(), win);
        assert!(names.iter().any(|(t, _)| *t == l));
    }
}
