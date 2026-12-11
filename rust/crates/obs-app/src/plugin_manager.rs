//! Outils > Gestionnaire de plugins (`PluginManager`, `PluginManagerWindow`,
//! `InstalledPluginRow` d'OBS 32).
//!
//! Ce programme n'exécute pas les plugins natifs d'OBS : il gère la liste
//! qu'OBS tient dans `plugin_manager/modules.json` (nom affiché, version et
//! types fournis, relevés par OBS au chargement de chaque plugin) et qu'il
//! relit à son lancement pour désactiver les plugins décochés
//! (`obs_add_disabled_module`). Comme dans OBS :
//! - un plugin dont la bibliothèque est trouvée aux emplacements d'OBS est
//!   « Installé », marqué « Ancien » s'il vient d'un emplacement hérité
//!   (`obs-plugins\64bit`, `plugins\<nom>\bin\64bit`) ;
//! - un plugin introuvable est « Manquant » et peut être retiré de la liste ;
//! - un plugin qui n'a pas pu s'ouvrir au dernier lancement d'OBS (journal
//!   « Module '…' not loaded » ou « compiled with newer libobs », entre les
//!   deux séparateurs du chargement des plugins) est en « Erreurs ».
//!
//! OBS n'a pas de traduction française pour la page (il affiche l'anglais) :
//! ses textes sont traduits ici.
//!
//! « Enregistrer » écrit le fichier comme `nlohmann::json` (`setw(4)`) ; si un
//! plugin a changé d'état, OBS doit redémarrer : s'il est ouvert, il est
//! fermé puis relancé à la demande.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Color32, Pos2, RichText, Sense, Stroke, Vec2};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};

/// `OBSPluginManagerPath`, `OBSPluginManagerModulesFile`
pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("plugin_manager").join("modules.json")
}

/// `OBS::ModuleInfo`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleInfo {
    pub display_name: String,
    pub module_name: String,
    pub id: String,
    pub version: String,
    pub enabled: bool,
    pub enabled_at_launch: bool,
    pub sources: Vec<String>,
    pub outputs: Vec<String>,
    pub encoders: Vec<String>,
    pub services: Vec<String>,
}

/// `loadModuleConfiguration_` : fichier illisible, liste vide ; entrée
/// incomplète, ignorée.
pub fn load(path: &Path) -> Vec<ModuleInfo> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&text) else {
        log::error!("Error loading modules config file");
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|it| {
            let s = |k: &str| it.get(k)?.as_str().map(str::to_owned);
            let list = |k: &str| -> Option<Vec<String>> {
                it.get(k)?.as_array()?.iter().map(|v| v.as_str().map(str::to_owned)).collect()
            };
            let enabled = it.get("enabled")?.as_bool()?;
            let m = ModuleInfo {
                display_name: s("display_name")?,
                module_name: s("module_name")?,
                id: s("id")?,
                version: s("version")?,
                enabled,
                enabled_at_launch: enabled,
                sources: list("sources")?,
                outputs: list("outputs")?,
                encoders: list("encoders")?,
                services: list("services")?,
            };
            Some(m)
        })
        .collect()
}

/// Chaîne JSON comme `nlohmann::json::dump` (UTF-8 gardé, `\uXXXX` en
/// minuscules pour les autres caractères de contrôle).
fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Clé et écriture de sa valeur.
type Field<'a> = (&'a str, &'a dyn Fn(&mut String));

/// `saveModules_` : `outFile << std::setw(4) << data << std::endl`, clés
/// dans l'ordre de `std::map`.
pub fn to_json(modules: &[ModuleInfo]) -> String {
    if modules.is_empty() {
        return "[]\n".to_owned();
    }
    let list = |out: &mut String, v: &[String]| {
        if v.is_empty() {
            out.push_str("[]");
            return;
        }
        out.push_str("[\n");
        for (i, s) in v.iter().enumerate() {
            out.push_str("            ");
            json_str(out, s);
            out.push_str(if i + 1 < v.len() { ",\n" } else { "\n" });
        }
        out.push_str("        ]");
    };
    let mut out = String::from("[\n");
    for (i, m) in modules.iter().enumerate() {
        out.push_str("    {\n");
        let fields: [Field; 9] = [
            ("display_name", &|o| json_str(o, &m.display_name)),
            ("enabled", &|o| o.push_str(if m.enabled { "true" } else { "false" })),
            ("encoders", &|o| list(o, &m.encoders)),
            ("id", &|o| json_str(o, &m.id)),
            ("module_name", &|o| json_str(o, &m.module_name)),
            ("outputs", &|o| list(o, &m.outputs)),
            ("services", &|o| list(o, &m.services)),
            ("sources", &|o| list(o, &m.sources)),
            ("version", &|o| json_str(o, &m.version)),
        ];
        for (k, (key, write)) in fields.iter().enumerate() {
            out.push_str("        ");
            json_str(&mut out, key);
            out.push_str(": ");
            write(&mut out);
            out.push_str(if k + 1 < fields.len() { ",\n" } else { "\n" });
        }
        out.push_str(if i + 1 < modules.len() { "    },\n" } else { "    }\n" });
    }
    out.push_str("]\n");
    out
}

/// Contenu du fichier : `std::ofstream` en mode texte, donc fins de ligne
/// CRLF sous Windows (les sauts de ligne des chaînes sont échappés).
pub fn file_text(modules: &[ModuleInfo]) -> String {
    let text = to_json(modules);
    if cfg!(windows) { text.replace('\n', "\r\n") } else { text }
}

/// Où chercher les plugins, dans l'ordre de chargement d'OBS
/// (`loadPlugins`, puis `loadLegacyPlugins`).
#[derive(Clone, Debug, Default)]
pub struct Locations {
    /// `OBS_PLUGINS_PATH`
    pub user: Option<PathBuf>,
    /// `%ProgramData%\obs-studio\plugins`
    pub program_data: Option<PathBuf>,
    /// `OBS_LEGACY_PLUGINS_PATH` (les données, `OBS_LEGACY_PLUGINS_DATA_PATH`,
    /// ne décident pas de la présence)
    pub legacy_user: Option<PathBuf>,
    /// `obs-plugins\64bit` de l'installation (`../../obs-plugins/64bit/`
    /// depuis `bin\64bit`).
    pub legacy_install: Option<PathBuf>,
}

impl Locations {
    /// Emplacements de cet ordinateur.
    pub fn system() -> Self {
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let legacy_user = match (env("OBS_LEGACY_PLUGINS_PATH"), env("OBS_LEGACY_PLUGINS_DATA_PATH")) {
            (Some(b), Some(_)) => Some(b),
            _ => None,
        };
        Self {
            user: env("OBS_PLUGINS_PATH"),
            program_data: env("ProgramData").map(|p| p.join("obs-studio").join("plugins")),
            legacy_user,
            legacy_install: crate::encoder_props::installed_obs_bin_dir()
                .and_then(|b| b.parent()?.parent().map(|r| r.join("obs-plugins").join("64bit"))),
        }
    }

    /// Le plugin `name` est-il trouvé, et à un emplacement hérité ?
    /// (`find_modules_in_path` : `<dossier>/<nom>/<nom>.dll` pour les
    /// emplacements à `%module%`, la bibliothèque seule sinon ; le premier
    /// trouvé est chargé, les autres ignorés.)
    pub fn find(&self, name: &str) -> Option<bool> {
        let dll = format!("{name}.dll");
        let in_dir = |root: &Option<PathBuf>, sub: &[&str]| {
            root.as_ref().is_some_and(|r| {
                let mut p = r.join(name);
                for s in sub {
                    p = p.join(s);
                }
                p.join(&dll).is_file()
            })
        };
        if in_dir(&self.user, &[]) || in_dir(&self.program_data, &[]) {
            return Some(false);
        }
        let flat = |root: &Option<PathBuf>| root.as_ref().is_some_and(|r| r.join(&dll).is_file());
        if flat(&self.legacy_user) || flat(&self.legacy_install) || in_dir(&self.program_data, &["bin", "64bit"]) {
            return Some(true);
        }
        None
    }
}

/// Dernier journal d'OBS (`logs\AAAA-MM-JJ HH-MM-SS.txt`).
pub fn latest_obs_log(dir: &Path) -> Option<PathBuf> {
    let mut logs: Vec<PathBuf> = std::fs::read_dir(dir.join("logs"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")))
        .collect();
    logs.sort();
    logs.pop()
}

/// `failedModules_` du lancement que décrit ce journal : plugins qui n'ont
/// pas pu s'ouvrir (`MODULE_FAILED_TO_OPEN`, `MODULE_INCOMPATIBLE_VER`),
/// entre le séparateur qui suit les modules de base et celui qui précède
/// « Loaded Modules: ».
pub fn failed_modules(log: &str) -> Vec<String> {
    const SEP: &str = "---------------------------------";
    // Message sans l'heure (`HH:MM:SS.mmm: `).
    let msg = |l: &str| -> String {
        let l = l.trim_end_matches(['\r', '\n']);
        match l.split_once(": ") {
            Some((t, m)) if t.len() <= 12 && t.chars().all(|c| c.is_ascii_digit() || c == ':' || c == '.') => {
                m.to_owned()
            }
            _ => l.to_owned(),
        }
    };
    let lines: Vec<String> = log.lines().map(msg).collect();
    let Some(loaded) = lines.iter().rposition(|l| l == "  Loaded Modules:") else { return Vec::new() };
    let Some(end) = lines[..loaded].iter().rposition(|l| l == SEP) else { return Vec::new() };
    let Some(start) = lines[..end].iter().rposition(|l| l == SEP) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for l in &lines[start + 1..end] {
        let Some(rest) = l.strip_prefix("Module '") else { continue };
        let Some((path, tail)) = rest.rsplit_once('\'') else { continue };
        if tail != " not loaded" && !tail.starts_with(" compiled with newer libobs ") {
            continue;
        }
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let name = file.rsplit_once('.').map_or(file, |(n, _)| n).to_owned();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// `PluginManagerWindow::Category`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Installed,
    Error,
    Missing,
}

/// `PluginManagerWindow::Entry`
#[derive(Clone, Debug)]
pub struct Entry {
    pub module: ModuleInfo,
    pub name: String,
    pub category: Category,
    pub legacy: bool,
    pub loaded_before: bool,
    /// Retiré par la corbeille (ligne grisée).
    pub removed: bool,
}

/// `setupInstalledPage` : catégories, puis tri par catégorie et par nom
/// sans la casse.
pub fn entries(modules: &[ModuleInfo], failed: &[String], find: impl Fn(&str) -> Option<bool>) -> Vec<Entry> {
    let mut failed: Vec<String> = failed.to_vec();
    let mut out = Vec::new();
    for m in modules {
        let found = find(&m.module_name);
        let category = match found {
            None => Category::Missing,
            Some(_) => {
                if let Some(i) = failed.iter().position(|f| *f == m.module_name) {
                    failed.remove(i);
                    Category::Error
                } else {
                    Category::Installed
                }
            }
        };
        let name = if m.display_name.is_empty() { m.module_name.clone() } else { m.display_name.clone() };
        out.push(Entry {
            module: m.clone(),
            name,
            category,
            legacy: found == Some(true),
            loaded_before: true,
            removed: false,
        });
    }
    // Jamais chargés avec succès : entrée sans interrupteur.
    for f in failed {
        out.push(Entry {
            module: ModuleInfo {
                display_name: String::new(),
                module_name: f.clone(),
                id: String::new(),
                version: String::new(),
                enabled: false,
                enabled_at_launch: false,
                sources: Vec::new(),
                outputs: Vec::new(),
                encoders: Vec::new(),
                services: Vec::new(),
            },
            name: f,
            category: Category::Error,
            legacy: false,
            loaded_before: false,
            removed: false,
        });
    }
    let order = |c: Category| match c {
        Category::Installed => 0,
        Category::Error => 1,
        Category::Missing => 2,
    };
    out.sort_by(|a, b| {
        order(a.category).cmp(&order(b.category)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// `isEnabledPluginsChanged`
pub fn changed(entries: &[Entry]) -> bool {
    entries.iter().any(|e| e.category == Category::Installed && e.module.enabled_at_launch != e.module.enabled)
}

/// Fenêtre ouverte.
pub struct PluginWindow {
    pub modules: Vec<ModuleInfo>,
    pub entries: Vec<Entry>,
    path: PathBuf,
    /// Question « redémarrer OBS » après l'enregistrement.
    pub ask_restart: bool,
}

/// `kLegacyPluginInfoLink`
const LEGACY_LINK: &str = "https://obsproject.com/go/legacy-plugin-locations";

impl App {
    /// Outils > Gestionnaire de plugins (`PluginManager::open`).
    pub(crate) fn open_plugin_manager(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let path = config_path(&dir);
        let modules = load(&path);
        let failed = latest_obs_log(&dir)
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| failed_modules(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        let locations = self.plugin_locations.clone().unwrap_or_else(Locations::system);
        let entries = entries(&modules, &failed, |n| locations.find(n));
        self.plugins = Some(PluginWindow { modules, entries, path, ask_restart: false });
    }

    pub(crate) fn plugin_manager_window(&mut self, ctx: &egui::Context) {
        let Some(w) = self.plugins.as_mut() else { return };
        if w.ask_restart {
            let mut answer = None;
            egui::Modal::new(egui::Id::unique("redemarrer-obs")).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new("Redémarrage").font(medium(15.0)).color(TITLE()));
                ui.add_space(8.0);
                ui.label("OBS Studio doit être redémarré. Voulez-vous le redémarrer maintenant ?");
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Non").clicked() {
                        answer = Some(false);
                    }
                    if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY())).clicked() {
                        answer = Some(true);
                    }
                });
            });
            if let Some(yes) = answer {
                self.plugins = None;
                if yes {
                    self.restart_obs = true;
                    self.close_obs_and_continue();
                }
            }
            return;
        }
        let mut close = false;
        let mut save = false;
        let restart_needed = changed(&w.entries);
        egui::Modal::new(egui::Id::unique("gestionnaire-de-plugins")).show(ctx, |ui| {
            ui.set_width(800.0);
            ui.set_height(520.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Gestionnaire de plugins").font(medium(15.0)).color(TITLE()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::icon_button(ui, icon::X, ICON(), "Fermer").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(6.0);
            let body_h = ui.available_height() - 40.0;
            ui.horizontal_top(|ui| {
                // Barre latérale (`sectionList`) : seule « Installé » est
                // active, comme dans OBS.
                ui.allocate_ui_with_layout(Vec2::new(180.0, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    egui::Frame::new()
                        .fill(SECTION())
                        .stroke(Stroke::new(1.0, BORDER()))
                        .corner_radius(4.0)
                        .inner_margin(4.0)
                        .show(ui, |ui| {
                            ui.set_width(170.0);
                            ui.set_height(body_h - 10.0);
                            section(ui, "Parcourir", false, false);
                            section(ui, "Installé", true, true);
                            section(ui, "Mises à jour", false, false);
                        });
                });
                let right_w = ui.available_width();
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, body_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::new()
                            .fill(SECTION())
                            .stroke(Stroke::new(1.0, BORDER()))
                            .corner_radius(4.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_width(right_w - 18.0);
                                ui.set_height(body_h - 18.0);
                                let list_h = body_h - 18.0 - if restart_needed { 40.0 } else { 0.0 };
                                egui::ScrollArea::vertical().id_salt("plugins").max_height(list_h).show(ui, |ui| {
                                    installed_page(ui, &mut w.entries);
                                });
                                if restart_needed {
                                    ui.add_space(6.0);
                                    notice(
                                        ui,
                                        "OBS Studio doit être redémarré pour appliquer les modifications de plugin",
                                    );
                                }
                            });
                    },
                );
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Enregistrer").color(TITLE())).fill(PRIMARY())).clicked() {
                    save = true;
                }
                if ui.button("Ignorer les modifications").clicked() {
                    close = true;
                }
            });
        });
        if save {
            // `modules_ = getModules()` : états cochés, plugins retirés en moins.
            let removed: Vec<&str> =
                w.entries.iter().filter(|e| e.removed).map(|e| e.module.module_name.as_str()).collect();
            let mut modules: Vec<ModuleInfo> =
                w.modules.iter().filter(|m| !removed.contains(&m.module_name.as_str())).cloned().collect();
            for m in &mut modules {
                if let Some(e) = w.entries.iter().find(|e| e.module.module_name == m.module_name) {
                    m.enabled = e.module.enabled;
                }
            }
            if let Some(parent) = w.path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(&w.path, file_text(&modules)) {
                Ok(()) => {
                    for m in &modules {
                        if m.enabled != m.enabled_at_launch {
                            log::info!(
                                "User {} plugin '{}'",
                                if m.enabled { "enabled" } else { "disabled" },
                                m.module_name
                            );
                        }
                    }
                    if restart_needed {
                        if self.obs_open {
                            w.ask_restart = true;
                            return;
                        }
                        self.notify("Plugins enregistrés : ils seront appliqués au prochain lancement d'OBS.");
                    }
                    self.plugins = None;
                }
                Err(e) => self.notify(format!("Impossible d'écrire la liste des plugins : {e}")),
            }
        } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.plugins = None;
        }
    }
}

/// Ligne de la barre latérale.
fn section(ui: &mut egui::Ui, text: &str, enabled: bool, selected: bool) {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, enabled, selected, text));
    if selected {
        ui.painter().rect_filled(r, 3.0, PRIMARY());
    }
    let color = if selected {
        TITLE()
    } else if enabled {
        PARAGRAPH()
    } else {
        ICON().gamma_multiply(0.6)
    };
    ui.painter().text(r.left_center() + Vec2::new(8.0, 0.0), egui::Align2::LEFT_CENTER, text, text_font(13.0), color);
    if !enabled {
        // `setToolTip(QTStr("ComingSoon"))`
        resp.on_hover_text("Disponible prochainement");
    }
}

/// `frame-notice`
pub(crate) fn notice(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new().fill(BLUE6()).stroke(Stroke::new(1.0, BLUE5())).corner_radius(4.0).inner_margin(8.0).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| ui.label(RichText::new(text).color(PARAGRAPH())));
        },
    );
}

/// `InfoChip` : petite étiquette colorée.
fn chip(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), text_font(11.0), fg);
    let (r, resp) = ui.allocate_exact_size(galley.size() + Vec2::new(12.0, 4.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().rect_filled(r, r.height() / 2.0, bg);
    ui.painter().galley(r.min + Vec2::new(6.0, 2.0), galley, fg);
}

/// `idian::ToggleSwitch`
fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let (r, mut resp) = ui.allocate_exact_size(Vec2::new(40.0, 20.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, *on, label));
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = if *on { PRIMARY() } else { BUTTON_BG() };
    ui.painter().rect(r, r.height() / 2.0, bg, Stroke::new(1.0, BUTTON()), egui::StrokeKind::Inside);
    let x = egui::lerp(r.left() + 10.0..=r.right() - 10.0, t);
    ui.painter().circle_filled(Pos2::new(x, r.center().y), 7.0, TITLE());
    resp
}

/// Page « Installé » : trois listes (installés, erreurs, manquants), chacune
/// avec son titre et sa description ; les deux dernières cachées si vides.
fn installed_page(ui: &mut egui::Ui, entries: &mut [Entry]) {
    let groups = [
        (Category::Installed, "Installé", "Gérez vos plugins actuellement installés."),
        (
            Category::Error,
            "Erreurs",
            "Ces plugins n'ont pas pu être chargés. Vérifiez qu'ils sont à jour et compatibles avec cette version d'OBS Studio.",
        ),
        (Category::Missing, "Manquants", "Ces plugins étaient installés mais sont introuvables."),
    ];
    for (cat, title, desc) in groups {
        let count = entries.iter().filter(|e| e.category == cat).count();
        if count == 0 && cat != Category::Installed {
            continue;
        }
        ui.label(RichText::new(title).font(medium(14.0)).color(TITLE()));
        let desc = if count == 0 { "Aucun plugin trouvé." } else { desc };
        ui.label(RichText::new(desc).font(text_font(11.0)).color(ICON()));
        ui.add_space(4.0);
        for e in entries.iter_mut().filter(|e| e.category == cat) {
            plugin_row(ui, e);
        }
        ui.add_space(12.0);
    }
}

/// `InstalledPluginRow`
fn plugin_row(ui: &mut egui::Ui, e: &mut Entry) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(TITLE_BAR())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            // Marges, bord et place de la barre de défilement.
            ui.set_width(width - 34.0);
            if e.removed {
                ui.disable();
            }
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let muted = !e.module.enabled_at_launch || e.category != Category::Installed;
                        if e.category == Category::Installed && e.legacy {
                            chip(ui, "Ancien", PRIMARY(), TITLE());
                        }
                        let color = if muted { ICON() } else { TITLE() };
                        ui.label(RichText::new(&e.name).font(medium(13.0)).color(color));
                        if !e.module.version.is_empty() {
                            ui.label(RichText::new(&e.module.version).font(text_font(11.0)).color(ICON()));
                        }
                        match e.category {
                            Category::Error => chip(ui, "Erreur", WARNING().gamma_multiply(0.3), INFO()),
                            Category::Missing => chip(ui, "Manquant", WARNING().gamma_multiply(0.3), WARNING()),
                            Category::Installed if !e.module.enabled_at_launch => {
                                chip(ui, "Désactivé", BLUE6(), ICON())
                            }
                            Category::Installed => {}
                        }
                    });
                    if e.category == Category::Installed && e.legacy {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.label(
                                RichText::new(
                                    "Ce plugin est installé à un emplacement qui cessera de fonctionner à l'avenir. ",
                                )
                                .font(text_font(11.0))
                                .color(ICON()),
                            );
                            ui.hyperlink_to(RichText::new("En savoir plus").font(text_font(11.0)), LEGACY_LINK);
                        });
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if e.category == Category::Missing
                        && crate::widgets::icon_button(ui, icon::TRASH, ICON(), "Supprimer").clicked()
                    {
                        e.removed = true;
                    }
                    if e.loaded_before {
                        let label = format!("Activer le plugin {}", e.name);
                        toggle(ui, &mut e.module.enabled, &label);
                    }
                });
            });
        });
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(name: &str, enabled: bool) -> ModuleInfo {
        ModuleInfo {
            display_name: String::new(),
            module_name: name.into(),
            id: String::new(),
            version: String::new(),
            enabled,
            enabled_at_launch: enabled,
            sources: Vec::new(),
            outputs: Vec::new(),
            encoders: Vec::new(),
            services: Vec::new(),
        }
    }

    /// Écrit par OBS 32.0 (`nlohmann::json`, `setw(4)`).
    const OBS_FILE: &str = "[\n    {\n        \"display_name\": \"Shader \\\"Filter\\\"\",\n        \"enabled\": true,\n        \"encoders\": [],\n        \"id\": \"\",\n        \"module_name\": \"obs-shaderfilter\",\n        \"outputs\": [],\n        \"services\": [],\n        \"sources\": [\n            \"shader_filter\",\n            \"shader_source\"\n        ],\n        \"version\": \"2.6.1\"\n    },\n    {\n        \"display_name\": \"Éditeur\",\n        \"enabled\": false,\n        \"encoders\": [],\n        \"id\": \"com.exemple\",\n        \"module_name\": \"exemple\",\n        \"outputs\": [],\n        \"services\": [],\n        \"sources\": [],\n        \"version\": \"\"\n    }\n]\n";

    #[test]
    fn modules_json_relu_et_reecrit_a_l_octet_pres() {
        let dir = std::env::temp_dir().join(format!("obs-rs-plugins-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("modules.json");
        std::fs::write(&p, OBS_FILE).unwrap();
        let m = load(&p);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].display_name, "Shader \"Filter\"");
        assert_eq!(m[0].sources, ["shader_filter", "shader_source"]);
        assert!(!m[1].enabled && !m[1].enabled_at_launch);
        assert_eq!(to_json(&m), OBS_FILE);
        assert_eq!(to_json(&[]), "[]\n");
        // Entrée incomplète ignorée, fichier cassé : liste vide.
        std::fs::write(&p, r#"[{"module_name": "x"}, {"display_name": "", "module_name": "y", "id": "", "version": "", "enabled": true, "sources": [], "outputs": [], "encoders": [], "services": []}]"#).unwrap();
        assert_eq!(load(&p).iter().map(|m| m.module_name.as_str()).collect::<Vec<_>>(), ["y"]);
        std::fs::write(&p, "[{").unwrap();
        assert!(load(&p).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Un vrai fichier d'OBS (`OBS_RS_MODULES_JSON`) relu puis réécrit à
    /// l'octet près, en mémoire seulement.
    #[test]
    fn fichier_d_obs_reecrit_a_l_identique() {
        let Some(p) = std::env::var_os("OBS_RS_MODULES_JSON") else { return };
        let text = std::fs::read_to_string(&p).unwrap();
        let m = load(Path::new(&p));
        assert!(!m.is_empty());
        assert!(file_text(&m) == text, "écriture différente de celle d'OBS");
    }

    #[test]
    fn echecs_du_dernier_lancement() {
        let log = "\
10:00:00.000: Module 'C:/Program Files/obs-studio/obs-plugins/64bit/win-capture.dll' not loaded
10:00:00.001: ---------------------------------
10:00:00.002: Module 'C:/ProgramData/obs-studio/plugins/vieux/bin/64bit/vieux.dll' not loaded
10:00:00.003: Module 'C:/Program Files/obs-studio/obs-plugins/64bit/neuf.dll' compiled with newer libobs 33.0
10:00:00.004: Skipping module 'autre', is disabled
10:00:00.005: ---------------------------------
10:00:00.006:   Loaded Modules:
10:00:00.007:     obs-filters.dll
";
        // Le module de base en échec (avant le premier séparateur) n'est pas
        // un plugin.
        assert_eq!(failed_modules(log), ["vieux", "neuf"]);
        assert!(failed_modules("rien").is_empty());
    }

    #[test]
    fn categories_et_tri_comme_obs() {
        let modules = vec![module("zeta", true), module("Alpha", false), module("perdu", true), module("casse", true)];
        let failed = vec!["casse".to_owned(), "jamais".to_owned()];
        let find = |n: &str| match n {
            "zeta" => Some(false),
            "Alpha" => Some(true),
            "casse" => Some(false),
            _ => None,
        };
        let e = entries(&modules, &failed, find);
        let got: Vec<(&str, Category, bool, bool)> =
            e.iter().map(|e| (e.name.as_str(), e.category, e.legacy, e.loaded_before)).collect();
        assert_eq!(
            got,
            [
                ("Alpha", Category::Installed, true, true),
                ("zeta", Category::Installed, false, true),
                ("casse", Category::Error, false, true),
                ("jamais", Category::Error, false, false),
                ("perdu", Category::Missing, false, true),
            ]
        );
        let mut e = e;
        assert!(!changed(&e));
        e[0].module.enabled = true;
        assert!(changed(&e));
    }

    #[test]
    fn emplacements_des_plugins() {
        let root = std::env::temp_dir().join(format!("obs-rs-emplacements-{}", std::process::id()));
        let pd = root.join("ProgramData/obs-studio/plugins");
        let inst = root.join("obs-studio/obs-plugins/64bit");
        for d in [pd.join("neuf"), pd.join("vieux/bin/64bit"), inst.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(pd.join("neuf/neuf.dll"), b"").unwrap();
        std::fs::write(pd.join("vieux/bin/64bit/vieux.dll"), b"").unwrap();
        std::fs::write(inst.join("ancien.dll"), b"").unwrap();
        let l = Locations { program_data: Some(pd), legacy_install: Some(inst), ..Default::default() };
        assert_eq!(l.find("neuf"), Some(false));
        assert_eq!(l.find("vieux"), Some(true));
        assert_eq!(l.find("ancien"), Some(true));
        assert_eq!(l.find("absent"), None);
        std::fs::remove_dir_all(&root).ok();
    }
}
