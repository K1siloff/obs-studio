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

/// Le formulaire : valeurs affichées et valeurs lues (une case modifiée
/// est écrite, comme `WidgetChanged`).
#[derive(Clone, Debug, Default)]
pub(crate) struct GeneralForm {
    pub now: General,
    pub original: General,
}

impl GeneralForm {
    pub fn load(u: &Config) -> Self {
        let g = General::from_config(u);
        Self { now: g, original: g }
    }

    pub fn any(&self) -> bool {
        self.now != self.original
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

pub(crate) fn general_page(ui: &mut egui::Ui, f: &mut GeneralForm) {
    let o = f.original;
    let n = &mut f.now;
    group(ui, "Général", |ui| {
        check(ui, &mut n.hide_capture, o.hide_capture, "Masquer les fenêtre d'OBS sur la capture d'écran")
            .on_hover_text(HIDE_TIP);
        if n.hide_capture && !o.hide_capture {
            ui.label(RichText::new(HIDE_MSG).small().color(ICON()));
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valeurs_par_defaut_et_ecriture_des_seuls_changements() {
        let c = Config::parse("[BasicWindow]\nSnapDistance=10\nCenterSnapping=true\n");
        let mut f = GeneralForm::load(&c);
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
}
