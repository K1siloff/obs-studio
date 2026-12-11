//! Transition Table 0.3.1 d'Exeldro (`transition-table.cpp`) : une table
//! « de telle scène vers telle scène, telle transition et telle durée »,
//! par canevas, avec « Any » (n'importe laquelle) des deux côtés.
//!
//! Comme le module, la table agit par la transition forcée de chaque scène
//! (`private_settings` : `transition`, `transition_duration`) : à chaque
//! changement de scène, les scènes du canevas reçoivent la transition qui
//! mène de la scène actuelle vers elles (`set_transition_overrides`). Elle
//! est rangée dans `modules` de la collection (`frontend_save_load`), avec
//! la taille de la fenêtre et les raccourcis « activer » / « désactiver ».

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_data::{Data, DataArray};
use std::collections::BTreeMap;

/// Clé de `modules` (`frontend_save_load`).
pub(crate) const MODULE: &str = "transition-table";
/// Ancien module « Transition Matrix » (`load_transition_matrix`).
const LEGACY: &str = "obs-transition-matrix";
/// Scène joker de la table.
pub(crate) const ANY: &str = "Any";
/// `Any` de la traduction.
const ANY_LABEL: &str = "N'importe laquelle";
/// `MAIN_CANVAS_NAME` de libobs.
pub(crate) const MAIN: &str = "Main";
const PLUGIN_INFO: &str = "Transition Table (0.3.1) by Exeldro";
const PLUGIN_URL: &str = "https://obsproject.com/forum/resources/transition-table.1174/";
/// Raccourcis (`obs_hotkey_pair_register_frontend`).
pub(crate) const HOTKEYS: [&str; 2] = ["transition-table.enable", "transition-table.disable"];
const HOTKEY_TEXTS: [&str; 2] = ["Activer la table des transitions", "Désactiver la table des transitions"];

/// `struct transition_info`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Info {
    pub transition: String,
    /// `int duration`
    pub duration: i32,
}

/// `transition_table` : canevas → scène de départ → scène d'arrivée
/// (`std::map`, triés octet par octet comme `BTreeMap`).
pub(crate) type Table = BTreeMap<String, BTreeMap<String, BTreeMap<String, Info>>>;

/// Ce que le module range dans la collection.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stored {
    pub table: Table,
    /// Taille de la fenêtre (`dialog_width`, `dialog_height`).
    pub size: (i64, i64),
    pub enable_hotkey: Option<DataArray>,
    pub disable_hotkey: Option<DataArray>,
}

/// `load_transitions` : entrées de `transitions` (le canevas vide est
/// `canvas_name`).
pub(crate) fn load_transitions(t: &mut Table, obj: &Data, canvas_name: &str) {
    let Some(arr) = obj.get_array("transitions") else { return };
    for tr in arr.iter() {
        let mut canvas = tr.get_string("canvas").to_owned();
        if canvas.is_empty() {
            canvas = canvas_name.to_owned();
        }
        let from = tr.get_string("from_scene").to_owned();
        let to = tr.get_string("to_scene").to_owned();
        // `const uint32_t duration = obs_data_get_int(…)`, rangé dans un `int`.
        let duration = tr.get_int("duration") as u32 as i32;
        t.entry(canvas)
            .or_default()
            .entry(from)
            .or_default()
            .insert(to, Info { transition: tr.get_string("transition").to_owned(), duration });
    }
}

/// `load_transition_matrix` : `matrix` de l'ancien module, sur le canevas
/// principal.
fn load_matrix(t: &mut Table, obj: &Data) {
    let Some(arr) = obj.get_array("matrix") else { return };
    for tr in arr.iter() {
        let from = tr.get_string("scene").to_owned();
        for to_obj in tr.get_array("data").into_iter().flat_map(|a| a.iter()) {
            let to = to_obj.get_string("to").to_owned();
            if !from.is_empty() && !to.is_empty() {
                let info = Info {
                    transition: to_obj.get_string("transition").to_owned(),
                    duration: to_obj.get_int("duration") as i32,
                };
                t.entry(MAIN.to_owned()).or_default().entry(from.clone()).or_default().insert(to, info);
            }
        }
    }
}

impl Stored {
    /// `frontend_save_load` au chargement : `modules` de la collection et
    /// les transitions forcées des scènes du canevas principal (`scenes` :
    /// nom, transition, durée) reprises seulement depuis l'ancien module.
    pub(crate) fn load(modules: Option<&Data>, scenes: &[(String, String, i64)]) -> (Self, bool) {
        let mut s = Self::default();
        if let Some(obj) = modules.and_then(|m| m.get_obj(MODULE)) {
            s.size = (obj.get_int("dialog_width"), obj.get_int("dialog_height"));
            s.enable_hotkey = obj.get_array("enable_hotkey").cloned();
            s.disable_hotkey = obj.get_array("disable_hotkey").cloned();
            load_transitions(&mut s.table, obj, MAIN);
            return (s, false);
        }
        let Some(obj) = modules.and_then(|m| m.get_obj(LEGACY)) else { return (s, false) };
        load_matrix(&mut s.table, obj);
        s.import_scene_overrides(scenes);
        (s, true)
    }

    /// Transitions forcées des scènes du canevas principal, en « Any » vers
    /// la scène (`frontend_save_load` sans table).
    pub(crate) fn import_scene_overrides(&mut self, scenes: &[(String, String, i64)]) {
        for (name, transition, duration) in scenes.iter().filter(|(_, t, _)| !t.is_empty()) {
            let info = Info { transition: transition.clone(), duration: *duration as i32 };
            self.table
                .entry(MAIN.to_owned())
                .or_default()
                .entry(ANY.to_owned())
                .or_default()
                .insert(name.clone(), info);
        }
    }

    /// `frontend_save_load` à l'enregistrement.
    pub(crate) fn to_data(&self) -> Data {
        let mut obj = Data::new();
        let mut arr = DataArray::new();
        for (canvas, froms) in &self.table {
            for (from, tos) in froms {
                for (to, info) in tos {
                    let mut d = Data::new();
                    d.set_string("canvas", canvas);
                    d.set_string("from_scene", from);
                    d.set_string("to_scene", to);
                    d.set_string("transition", &info.transition);
                    d.set_int("duration", i64::from(info.duration));
                    arr.push(d);
                }
            }
        }
        obj.set_array("transitions", arr);
        if self.size.0 > 500 && self.size.1 > 300 {
            obj.set_int("dialog_width", self.size.0);
            obj.set_int("dialog_height", self.size.1);
        }
        if let Some(a) = &self.enable_hotkey {
            obj.set_array("enable_hotkey", a.clone());
        }
        if let Some(a) = &self.disable_hotkey {
            obj.set_array("disable_hotkey", a.clone());
        }
        obj
    }
}

/// `source_rename` : la scène renommée dans les clés de son canevas.
pub(crate) fn rename(t: &mut Table, canvas: &str, prev: &str, new: &str) -> bool {
    let Some(c) = t.get_mut(canvas) else { return false };
    let mut changed = false;
    if let Some(v) = c.remove(prev) {
        c.insert(new.to_owned(), v);
        changed = true;
    }
    for tos in c.values_mut() {
        if let Some(v) = tos.remove(prev) {
            tos.insert(new.to_owned(), v);
            changed = true;
        }
    }
    changed
}

/// `get_transition` : de `from` vers `to`, puis de `from` vers « Any »,
/// puis de « Any » vers `to` et vers « Any ».
pub(crate) fn get_transition(t: &Table, canvas: &str, from: &str, to: &str) -> (String, i32) {
    lookup(t, canvas, Some(from), to)
}

/// `from` absent : seulement « Any » (scène actuelle inconnue).
fn lookup(t: &Table, canvas: &str, from: Option<&str>, to: &str) -> (String, i32) {
    let Some(c) = t.get(canvas) else { return (String::new(), 0) };
    let mut out = (String::new(), 0);
    let pick =
        |m: &BTreeMap<String, Info>| m.get(to).or_else(|| m.get(ANY)).map(|i| (i.transition.clone(), i.duration));
    if let Some(r) = from.and_then(|f| c.get(f)).and_then(pick) {
        out = r;
    }
    if out.0.is_empty()
        && let Some(r) = c.get(ANY).and_then(pick)
    {
        out = r;
    }
    out
}

/// `set_transition_overrides_queued` : pour chaque scène du canevas, la
/// transition qui y mène depuis `from` (`None` : retirée). `None` si le
/// canevas n'a pas de table.
pub(crate) fn overrides(t: &Table, canvas: &str, from: &str, scenes: &[String]) -> Option<Vec<Option<(String, i32)>>> {
    t.get(canvas)?;
    Some(
        scenes
            .iter()
            .map(|to| {
                // `fromScene` vide : seulement « Any ».
                let (tr, ms) = lookup(t, canvas, (!from.is_empty()).then_some(from), to);
                (!tr.is_empty()).then_some((tr, ms))
            })
            .collect(),
    )
}

/// `vendor_set_transition` : entrée posée, ou retirée sans transition.
pub(crate) fn vendor_set(t: &mut Table, req: &Data) -> Result<(), &'static str> {
    let mut canvas = req.get_string("canvas").to_owned();
    if canvas.is_empty() {
        canvas = MAIN.to_owned();
    }
    let from = req.get_string("from_scene");
    if from.is_empty() {
        return Err("'from_scene' not set");
    }
    let to = req.get_string("to_scene");
    if to.is_empty() {
        return Err("'to_scene' not set");
    }
    let transition = req.get_string("transition");
    if transition.is_empty() {
        let c = t.get_mut(&canvas).ok_or("Canvas not found in table")?;
        let f = c.get_mut(from).ok_or("'from_scene' not found in table")?;
        f.remove(to).ok_or("'to_scene' not found for this 'from_scene'")?;
    } else {
        let info = Info { transition: transition.to_owned(), duration: req.get_int("duration") as i32 };
        t.entry(canvas).or_default().entry(from.to_owned()).or_default().insert(to.to_owned(), info);
    }
    Ok(())
}

/// `vendor_get_table`
pub(crate) fn table_json(t: &Table) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for (canvas, froms) in t {
        for (from, tos) in froms {
            for (to, info) in tos {
                out.push(serde_json::json!({"canvas": canvas, "from_scene": from, "to_scene": to,
                    "transition": info.transition, "duration": info.duration}));
            }
        }
    }
    out
}

/// État de l'outil dans l'application.
#[derive(Default)]
pub(crate) struct TransitionTable {
    pub stored: Stored,
    /// `transition_table_enabled` (global, `true` au lancement).
    pub disabled: bool,
    /// Paire de raccourcis, inscrite une fois.
    pub hotkeys: Option<obs_hotkey::PairId>,
    pub enabled_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Scène actuelle de chaque canevas lors du dernier calcul.
    seen: Vec<(String, String)>,
    /// Calcul à refaire (table changée, outil réactivé, chargement).
    pub pending: bool,
    pub dialog: Option<Dialog>,
}

/// Fenêtre « Table des transitions ».
#[derive(Default)]
pub(crate) struct Dialog {
    canvas: String,
    from: String,
    to: String,
    transition: String,
    duration: i32,
    /// Lignes cochées : (départ, arrivée).
    checked: Vec<(String, String)>,
    select_all: bool,
    matrix: bool,
}

/// Nom affiché d'une scène de la table.
fn label(s: &str) -> &str {
    if s == ANY { ANY_LABEL } else { s }
}

/// Texte saisi vers la clé : « N'importe laquelle » devient « Any ».
fn key(s: &str) -> String {
    if s == ANY_LABEL { ANY.to_owned() } else { s.to_owned() }
}

impl App {
    /// Canevas nommés (`obs_enum_canvases`) : le principal et les canevas
    /// non privés, avec leurs scènes et la scène qu'ils montrent.
    fn tt_canvases(&self) -> Vec<(String, Vec<String>, String)> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        let extra: Vec<&String> = l.canvases.iter().flat_map(|(_, n)| n).collect();
        let main: Vec<String> =
            l.scenes.iter().filter(|(s, _)| !extra.contains(&&s.name)).map(|(s, _)| s.name.clone()).collect();
        let mut out = vec![(MAIN.to_owned(), main, self.program.clone())];
        for (info, names) in l.canvases.iter().filter(|(i, _)| !i.private) {
            out.push((info.name.clone(), names.clone(), info.current_scene.clone()));
        }
        out
    }

    /// Chargement de la collection : table relue, raccourcis rechargés,
    /// transitions forcées recalculées (`channel_change`).
    pub(crate) fn load_transition_table(&mut self) {
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned());
        let scenes = self.main_scene_overrides();
        let (stored, migrated) = Stored::load(modules.as_ref(), &scenes);
        self.ttable.stored = stored;
        self.ttable.seen.clear();
        self.ttable.pending = true;
        let pair = *self.ttable.hotkeys.get_or_insert_with(|| {
            let flag = self.ttable.enabled_flag.clone();
            flag.store(!self.ttable.disabled, std::sync::atomic::Ordering::SeqCst);
            let q = self.hk_queue.clone();
            let f = |on: bool| -> obs_hotkey::PairFn {
                let (q, flag) = (q.clone(), flag.clone());
                std::sync::Arc::new(move |_, _, pressed| {
                    // `enable_hotkey` / `disable_hotkey` : rien si déjà fait.
                    if !pressed || flag.load(std::sync::atomic::Ordering::SeqCst) == on {
                        return false;
                    }
                    crate::scene_hotkeys::push(&q, crate::scene_hotkeys::Action::TransitionTable(on));
                    true
                })
            };
            self.hotkeys.register_pair_frontend(HOTKEYS, HOTKEY_TEXTS, [f(true), f(false)])
        });
        let st = &self.ttable.stored;
        self.hotkeys.pair_load(pair, st.enable_hotkey.as_ref(), st.disable_hotkey.as_ref());
        let saved = self.hotkeys.pair_save(pair);
        self.ttable.stored.enable_hotkey = saved.0;
        self.ttable.stored.disable_hotkey = saved.1;
        if migrated {
            self.save_transition_table();
        }
    }

    /// Transitions forcées des scènes du canevas principal (nom,
    /// transition, durée).
    fn main_scene_overrides(&self) -> Vec<(String, String, i64)> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        l.order
            .iter()
            .filter_map(|n| l.scene(n))
            .map(|(s, _)| {
                let p = &s.private_settings;
                (s.name.clone(), p.get_string("transition").to_owned(), p.get_int("transition_duration"))
            })
            .collect()
    }

    /// `obs_frontend_save` : la table rangée dans la collection.
    pub(crate) fn save_transition_table(&mut self) {
        let data = self.ttable.stored.to_data();
        if let Some(d) = self.doc.as_mut() {
            d.set_module(MODULE, data);
        }
    }

    /// Chaque image : raccourcis changés dans les paramètres rangés avec la
    /// table ; transitions forcées recalculées quand une scène change.
    pub(crate) fn transition_table_tick(&mut self) {
        if let Some(pair) = self.ttable.hotkeys {
            let (e, d) = self.hotkeys.pair_save(pair);
            let st = &self.ttable.stored;
            if (e.as_ref(), d.as_ref()) != (st.enable_hotkey.as_ref(), st.disable_hotkey.as_ref()) {
                self.ttable.stored.enable_hotkey = e;
                self.ttable.stored.disable_hotkey = d;
                self.save_transition_table();
            }
        }
        if self.ttable.disabled {
            return;
        }
        let canvases = self.tt_canvases();
        let seen: Vec<(String, String)> = canvases.iter().map(|(c, _, cur)| (c.clone(), cur.clone())).collect();
        if !self.ttable.pending && seen == self.ttable.seen {
            return;
        }
        self.ttable.pending = false;
        self.ttable.seen = seen;
        for (canvas, scenes, current) in canvases {
            self.apply_transition_overrides(&canvas, &scenes, &current);
        }
    }

    /// `set_transition_overrides_queued` sur un canevas.
    fn apply_transition_overrides(&mut self, canvas: &str, scenes: &[String], current: &str) {
        let Some(list) = overrides(&self.ttable.stored.table, canvas, current, scenes) else { return };
        let Ok(l) = &self.loaded else { return };
        let uuids: Vec<Option<String>> =
            scenes.iter().map(|n| l.scenes.iter().find(|(s, _)| s.name == *n).map(|(s, _)| s.uuid.clone())).collect();
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        for (uuid, o) in uuids.into_iter().zip(list) {
            let Some(uuid) = uuid else { continue };
            changed |= doc.edit_source_quiet(&uuid, |s| match &o {
                None => s.private_settings.erase("transition"),
                Some((t, ms)) => {
                    s.private_settings.set_string("transition", t);
                    s.private_settings.set_int("transition_duration", i64::from(*ms));
                }
            });
        }
        if changed {
            self.refresh();
        }
    }

    /// `clear_transition_overrides` de tous les canevas.
    fn clear_transition_overrides(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let uuids: Vec<String> = l.scenes.iter().filter(|(s, _)| s.is_scene()).map(|(s, _)| s.uuid.clone()).collect();
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        for u in uuids {
            changed |= doc.edit_source_quiet(&u, |s| s.private_settings.erase("transition"));
        }
        if changed {
            self.refresh();
        }
    }

    /// Raccourci « activer » ou « désactiver ».
    pub(crate) fn set_transition_table_enabled(&mut self, on: bool) {
        if on == !self.ttable.disabled {
            return;
        }
        self.ttable.disabled = !on;
        self.ttable.enabled_flag.store(on, std::sync::atomic::Ordering::SeqCst);
        if on {
            self.ttable.pending = true;
            self.transition_table_tick();
        } else {
            self.clear_transition_overrides();
        }
    }

    /// Table modifiée (fenêtre, WebSocket, import) : rangée et appliquée.
    pub(crate) fn transition_table_changed(&mut self) {
        self.save_transition_table();
        self.ttable.pending = true;
        self.transition_table_tick();
    }

    /// `proc_get_transition` et `vendor_get_transition`.
    pub(crate) fn transition_table_get(&self, canvas: &str, from: &str, to: &str) -> (String, i32) {
        get_transition(&self.ttable.stored.table, canvas, from, to)
    }

    /// Outils > Table des transitions (`TransitionTableDialog`).
    pub(crate) fn open_transition_table(&mut self) {
        if self.ttable.dialog.is_none() {
            self.ttable.dialog = Some(Dialog { canvas: MAIN.to_owned(), duration: 500, ..Dialog::default() });
        }
    }

    /// `AddClicked` : l'entrée saisie posée dans la table.
    pub(crate) fn transition_table_set(&mut self, canvas: &str, from: &str, to: &str, transition: &str, ms: i32) {
        if from.is_empty() || to.is_empty() || transition.is_empty() {
            return;
        }
        let first = !self.ttable.stored.table.contains_key(canvas);
        // Première entrée du canevas principal : ses transitions forcées
        // deviennent des entrées « Any », comme le module les reprend au
        // chargement.
        if first && canvas == MAIN {
            let scenes = self.main_scene_overrides();
            self.ttable.stored.import_scene_overrides(&scenes);
        }
        let info = Info { transition: transition.to_owned(), duration: ms };
        self.ttable
            .stored
            .table
            .entry(canvas.to_owned())
            .or_default()
            .entry(key(from))
            .or_default()
            .insert(key(to), info);
        self.transition_table_changed();
    }

    pub(crate) fn transition_table_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.ttable.dialog.take() else { return };
        let canvases = self.tt_canvases();
        let names = self.loaded.as_ref().map(crate::scene_transition::names).unwrap_or_default();
        let scenes: Vec<String> =
            canvases.iter().find(|(c, _, _)| *c == dlg.canvas).map(|(_, s, _)| s.clone()).unwrap_or_default();
        let all_scenes: Vec<String> =
            self.loaded.as_ref().map(|l| l.scenes.iter().map(|(s, _)| s.name.clone()).collect()).unwrap_or_default();
        let mut open = true;
        let mut close = false;
        let mut set = false;
        let mut delete = false;
        let mut export = false;
        let mut import = false;
        let size = self.ttable.stored.size;
        let mut win = crate::fenetre::Window::new("Table des transitions")
            .id(egui::Id::unique("transition-table"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .min_size([500.0, 300.0]);
        if size.0 > 500 && size.1 > 300 {
            win = win.default_size([size.0 as f32, size.1 as f32]);
        }
        let table = self.ttable.stored.table.clone();
        let shown = win.show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Canevas");
                egui::ComboBox::from_id_salt("tt-canvas").selected_text(dlg.canvas.clone()).show_ui(ui, |ui| {
                    for (c, _, _) in &canvases {
                        if ui.selectable_label(dlg.canvas == *c, c.as_str()).clicked() {
                            dlg.canvas = c.clone();
                        }
                    }
                });
            });
            ui.separator();
            let combo = |ui: &mut egui::Ui, id: &str, text: &mut String, options: &[String], width: f32| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(text).desired_width(width).id_salt(id));
                    ui.menu_button(icon::CARET_DOWN, |ui| {
                        for o in options {
                            if ui.button(if o.is_empty() { " " } else { o.as_str() }).clicked() {
                                *text = o.clone();
                                ui.close();
                            }
                        }
                    });
                });
            };
            let mut scene_opts = vec![String::new(), ANY_LABEL.to_owned()];
            scene_opts.extend(scenes.iter().cloned());
            let transitions = if dlg.canvas == MAIN { names.clone() } else { Vec::new() };
            egui::Grid::new("tt-saisie").num_columns(5).spacing([8.0, 6.0]).show(ui, |ui| {
                for h in ["De", "Vers", "Transition", "Durée"] {
                    ui.label(RichText::new(h).strong());
                }
                if ui.checkbox(&mut dlg.select_all, "").changed() {
                    // `SelectAllChanged`
                    dlg.checked = if dlg.select_all { rows(&table, &dlg) } else { Vec::new() };
                }
                ui.end_row();
                combo(ui, "tt-de", &mut dlg.from, &scene_opts, 140.0);
                combo(ui, "tt-vers", &mut dlg.to, &scene_opts, 140.0);
                combo(ui, "tt-transition", &mut dlg.transition, &transitions, 140.0);
                ui.add(egui::DragValue::new(&mut dlg.duration).range(50..=20000).speed(50.0).suffix("ms"));
                if ui.button("Définir").clicked() {
                    set = true;
                }
                ui.end_row();
            });
            ui.separator();
            let list = rows(&table, &dlg);
            egui::ScrollArea::vertical().id_salt("tt-lignes").max_height(320.0).show(ui, |ui| {
                egui::Grid::new("tt-table").num_columns(5).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                    for (from, to) in &list {
                        let info = &table[&dlg.canvas][from][to];
                        // « Any » en vert, scène inconnue en rouge (`themeID`).
                        let tint = |s: &str| {
                            if s == ANY {
                                RichText::new(label(s)).color(METER_GREEN())
                            } else if all_scenes.iter().any(|n| n == s) {
                                RichText::new(s)
                            } else {
                                RichText::new(s).color(METER_RED())
                            }
                        };
                        let a = ui.add(egui::Label::new(tint(from)).sense(egui::Sense::click()));
                        let b = ui.add(egui::Label::new(tint(to)).sense(egui::Sense::click()));
                        ui.label(&info.transition);
                        ui.label(format!("{}ms", info.duration));
                        // `mouseDoubleClickEvent` : la ligne reprise dans la saisie.
                        if a.double_clicked() || b.double_clicked() {
                            dlg.from = label(from).to_owned();
                            dlg.to = label(to).to_owned();
                        }
                        let pair = (from.clone(), to.clone());
                        let mut on = dlg.checked.contains(&pair);
                        if ui.checkbox(&mut on, "").changed() {
                            if on {
                                dlg.checked.push(pair);
                            } else {
                                dlg.checked.retain(|p| *p != pair);
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            // `if (row == 3)` : une seule ligne, ses valeurs dans la saisie.
            if list.len() == 1 {
                let info = &table[&dlg.canvas][&list[0].0][&list[0].1];
                if info.duration != 0 {
                    dlg.duration = info.duration.clamp(50, 20000);
                }
                if !info.transition.is_empty() {
                    dlg.transition = info.transition.clone();
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.hyperlink_to(PLUGIN_INFO, PLUGIN_URL);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Fermer").clicked() {
                        close = true;
                    }
                    if ui.button("Supprimer").clicked() {
                        delete = true;
                    }
                    if ui.button("Matrice").clicked() {
                        dlg.matrix = true;
                    }
                    if ui.button("Importer").clicked() {
                        import = true;
                    }
                    if ui.button("Exporter").clicked() {
                        export = true;
                    }
                });
            });
        });
        if let Some(r) = shown {
            let s = r.response.rect.size();
            self.ttable.stored.size = (s.x as i64, s.y as i64);
        }
        if dlg.matrix {
            dlg.matrix = matrix_window(ctx, &table, &dlg.canvas);
        }
        let canvas = dlg.canvas.clone();
        if set {
            let (from, to, tr, ms) = (dlg.from.clone(), dlg.to.clone(), dlg.transition.clone(), dlg.duration);
            self.transition_table_set(&canvas, &from, &to, &tr, ms);
        }
        if delete {
            // `DeleteClicked`
            if let Some(c) = self.ttable.stored.table.get_mut(&canvas) {
                for (from, to) in &dlg.checked {
                    if let Some(f) = c.get_mut(from) {
                        f.remove(to);
                    }
                }
                dlg.checked.clear();
                dlg.select_all = false;
                self.transition_table_changed();
            }
        }
        if export {
            self.export_transition_table(&canvas, &dlg.checked);
        }
        if import
            && let Some(path) = rfd::FileDialog::new()
                .set_title(crate::langue::tr("Charger la table des transitions"))
                .add_filter("JSON File", &["json"])
                .pick_file()
            && let Some(data) = std::fs::read_to_string(&path).ok().and_then(|t| Data::from_json(&t).ok())
        {
            load_transitions(&mut self.ttable.stored.table, &data, &canvas);
            self.transition_table_changed();
        }
        if open && !close {
            self.ttable.dialog = Some(dlg);
        } else {
            // `~TransitionTableDialog` : taille gardée.
            self.save_transition_table();
        }
    }

    /// « Exporter » : lignes cochées, ou tout le canevas.
    fn export_transition_table(&self, canvas: &str, checked: &[(String, String)]) {
        let Some(c) = self.ttable.stored.table.get(canvas) else { return };
        let Some(path) = rfd::FileDialog::new()
            .set_title(crate::langue::tr("Enregistrer la table des transitions"))
            .add_filter("JSON File", &["json"])
            .save_file()
        else {
            return;
        };
        let _ = std::fs::write(path, export_json(c, checked).to_json());
    }
}

/// Données écrites par « Exporter » (`obs_data_save_json`).
pub(crate) fn export_json(c: &BTreeMap<String, BTreeMap<String, Info>>, checked: &[(String, String)]) -> Data {
    let mut arr = DataArray::new();
    let mut push = |from: &str, to: &str, info: &Info| {
        let mut d = Data::new();
        d.set_string("from_scene", from);
        d.set_string("to_scene", to);
        d.set_string("transition", &info.transition);
        d.set_int("duration", i64::from(info.duration));
        arr.push(d);
    };
    let mut any = false;
    for (from, to) in checked {
        if let Some(info) = c.get(from).and_then(|t| t.get(to)) {
            push(from, to, info);
            any = true;
        }
    }
    if !any {
        for (from, tos) in c {
            for (to, info) in tos {
                push(from, to, info);
            }
        }
    }
    let mut data = Data::new();
    data.set_array("transitions", arr);
    data
}

/// `RefreshTable` : lignes du canevas dont les noms contiennent la saisie
/// (sans la casse).
fn rows(t: &Table, dlg: &Dialog) -> Vec<(String, String)> {
    let Some(c) = t.get(&dlg.canvas) else { return Vec::new() };
    let (from, to) = (key(&dlg.from).to_lowercase(), key(&dlg.to).to_lowercase());
    let mut out = Vec::new();
    for (f, tos) in c {
        if !from.is_empty() && !f.to_lowercase().contains(&from) {
            continue;
        }
        for t in tos.keys() {
            if !to.is_empty() && !t.to_lowercase().contains(&to) {
                continue;
            }
            out.push((f.clone(), t.clone()));
        }
    }
    out
}

/// `ShowMatrix` : « Any » puis les scènes de la table, triées.
pub(crate) fn matrix(t: &Table, canvas: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut scenes: Vec<String> = Vec::new();
    if let Some(c) = t.get(canvas) {
        for (f, tos) in c {
            if f != ANY {
                scenes.push(f.clone());
            }
            scenes.extend(tos.keys().filter(|k| *k != ANY).cloned());
        }
    }
    scenes.sort();
    scenes.dedup();
    scenes.insert(0, ANY.to_owned());
    let cells = scenes
        .iter()
        .map(|f| {
            scenes
                .iter()
                .map(|to| {
                    t.get(canvas)
                        .and_then(|c| c.get(f))
                        .and_then(|m| m.get(to))
                        .map_or(String::new(), |i| i.transition.clone())
                })
                .collect()
        })
        .collect();
    (scenes, cells)
}

/// Fenêtre « Matrice des transitions » ; faux une fois fermée.
fn matrix_window(ctx: &egui::Context, t: &Table, canvas: &str) -> bool {
    let (scenes, cells) = matrix(t, canvas);
    let mut open = true;
    let mut close = false;
    crate::fenetre::Window::new("Matrice des transitions")
        .id(egui::Id::unique("transition-matrix"))
        .open(&mut open)
        .show(ctx, |ui| {
            egui::ScrollArea::both().show(ui, |ui| {
                egui::Grid::new("tt-matrice").striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                    ui.label("");
                    for s in &scenes {
                        ui.label(RichText::new(label(s)).strong());
                    }
                    ui.end_row();
                    for (s, row) in scenes.iter().zip(&cells) {
                        ui.label(RichText::new(label(s)).strong());
                        for c in row {
                            ui.label(c);
                        }
                        ui.end_row();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.hyperlink_to(PLUGIN_INFO, PLUGIN_URL);
                if ui.button("Fermer").clicked() {
                    close = true;
                }
            });
        });
    open && !close
}

#[cfg(test)]
mod tests;
