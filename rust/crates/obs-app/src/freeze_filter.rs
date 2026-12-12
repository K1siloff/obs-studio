//! Filtre « Freeze » d'Exeldro (Freeze Filter 0.3.5, `freeze-filter.c`) :
//! activé, il fige l'image de sa cible (rendue une fois, puis de nouveau à
//! chaque intervalle de rafraîchissement), entière ou dans les bandes du
//! masque ; désactivé seul au bout de sa durée maximale ; activé ou
//! désactivé, après un délai éventuel, quand sa source devient active,
//! inactive, montrée ou cachée, et par ses raccourcis. Le rendu est dans
//! `video_filters.rs`.

use crate::App;
use crate::scene_hotkeys::{FilterKind, FreezeOp};
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, GroupType, Properties, PropertyContainer, TextType};
use obs_scene::Source;
use std::collections::HashSet;

pub const ID: &str = "freeze_filter";
/// `obs_module_text("Freeze")`
pub const NAME: &str = "Freeze";

pub const ACTION_NONE: u32 = 0;
pub const ACTION_ENABLE: u32 = 1;
pub const ACTION_DISABLE: u32 = 2;

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/freeze-filter.950/\">Freeze Filter</a> (0.3.5) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

/// `freeze_defaults` : aucune valeur par défaut.
pub fn defaults(_s: &mut Data) {}

/// `prop_list_add_actions`
fn add_actions(p: &mut obs_properties::Property) {
    p.list_add_int("Aucune", i64::from(ACTION_NONE));
    p.list_add_int("Activer le gel", i64::from(ACTION_ENABLE));
    p.list_add_int("Désactiver le gel", i64::from(ACTION_DISABLE));
}

/// `freeze_properties`
pub fn properties() -> Properties {
    let mut ppts = Properties::new();
    for (k, label) in [
        ("duration", "Durée maximale (0 : sans limite)"),
        ("refresh_interval", "Intervalle de rafraîchissement (0 : jamais)"),
        ("start_delay", "Délai avant le gel (0 : aucun)"),
        ("end_delay", "Délai avant la fin du gel (0 : aucun)"),
    ] {
        if let Some(p) = ppts.add_int(k, label, 0, 100_000, 1000) {
            p.int_set_suffix(Some("ms"));
        }
    }
    ppts.add_bool("log_enable", "Noter l'activation dans le journal d'OBS");
    let mut g = Properties::new();
    for (k, label) in [("mask_left", "Gauche"), ("mask_right", "Droite"), ("mask_top", "Haut"), ("mask_bottom", "Bas")]
    {
        if let Some(p) = g.add_float_slider(k, label, 0.0, 100.0, 0.01) {
            p.float_set_suffix(Some("%"));
        }
    }
    ppts.add_group("mask", "Masque", GroupType::Checkable, g);
    let mut g = Properties::new();
    for (k, label) in [
        ("activate_action", "Activation"),
        ("deactivate_action", "Désactivation"),
        ("show_action", "Affichage"),
        ("hide_action", "Masquage"),
    ] {
        if let Some(p) = g.add_list(k, label, ComboType::List, ComboFormat::Int) {
            add_actions(p);
        }
    }
    ppts.add_group("action", "Action", GroupType::Normal, g);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// `freeze_update` : réglages lus comme le module.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Settings {
    duration_max: u32,
    refresh_interval: u32,
    activate_action: u32,
    deactivate_action: u32,
    show_action: u32,
    hide_action: u32,
    start_delay: u64,
    end_delay: u64,
    log_enable: bool,
}

impl Settings {
    fn of(s: &Data) -> Self {
        Self {
            duration_max: s.get_int("duration") as u32,
            refresh_interval: s.get_int("refresh_interval") as u32,
            activate_action: s.get_int("activate_action") as u32,
            deactivate_action: s.get_int("deactivate_action") as u32,
            show_action: s.get_int("show_action") as u32,
            hide_action: s.get_int("hide_action") as u32,
            start_delay: s.get_int("start_delay") as u64,
            end_delay: s.get_int("end_delay") as u64,
            log_enable: s.get_bool("log_enable"),
        }
    }
}

/// `struct freeze_info` : ce qui vit entre deux images.
#[derive(Clone, Debug)]
struct Inst {
    uuid: String,
    parent: String,
    name: String,
    s: Settings,
    duration: f32,
    last_refresh: f32,
    delayed_action: u32,
    delay_duration: f32,
}

/// Les filtres « Freeze » de la collection.
#[derive(Default)]
pub(crate) struct Freezes {
    list: Vec<Inst>,
    /// Sources actives et montrées à l'image précédente.
    seen: Option<(HashSet<String>, HashSet<String>)>,
    /// Raccourcis pressés depuis l'image précédente.
    pub(crate) pending: Vec<(String, FreezeOp)>,
}

impl App {
    /// `obs_source_enabled` du filtre.
    fn freeze_enabled(&self, parent: &str, filter: &str) -> bool {
        let find = |s: &Source| s.filters.iter().find(|f| f.uuid == filter).map(|f| f.enabled);
        match self.doc.as_ref() {
            Some(d) => d.source_by_uuid(parent).and_then(|s| find(&s)).unwrap_or(false),
            None => false,
        }
    }

    /// `obs_source_set_enabled`, sans étape d'annulation.
    fn freeze_set_enabled(&mut self, parent: &str, filter: &str, on: bool) -> bool {
        let Some(doc) = self.doc.as_mut() else { return false };
        doc.edit_source_quiet(parent, |s| {
            if let Some(f) = s.filters.iter_mut().find(|f| f.uuid == filter) {
                f.enabled = on;
            }
        })
    }

    /// `freeze_do_action`
    fn freeze_do_action(&mut self, i: usize, action: u32) -> bool {
        let (parent, uuid) = (self.freezes.list[i].parent.clone(), self.freezes.list[i].uuid.clone());
        let enabled = self.freeze_enabled(&parent, &uuid);
        if action == ACTION_ENABLE && !enabled {
            self.freeze_set_enabled(&parent, &uuid, true)
        } else if action == ACTION_DISABLE && enabled {
            self.freeze_set_enabled(&parent, &uuid, false)
        } else {
            false
        }
    }

    /// `freeze_do_or_delay_action`
    fn freeze_do_or_delay(&mut self, i: usize, action: u32) -> bool {
        if action == ACTION_NONE {
            return false;
        }
        let f = &self.freezes.list[i];
        if (f.s.start_delay != 0 && action == ACTION_ENABLE) || (f.s.end_delay != 0 && action == ACTION_DISABLE) {
            if f.s.log_enable {
                let what = if action == ACTION_ENABLE { "Enable" } else { "Disable" };
                log::info!("[Freeze Filter] {what} Delayed '{}' '{}'", self.freeze_parent_name(i), f.name);
            }
            let f = &mut self.freezes.list[i];
            f.delay_duration = 0.0;
            f.delayed_action = action;
            false
        } else {
            self.freeze_do_action(i, action)
        }
    }

    fn freeze_parent_name(&self, i: usize) -> String {
        let parent = &self.freezes.list[i].parent;
        self.loaded.as_ref().ok().and_then(|l| l.source(parent)).map(|s| s.name.clone()).unwrap_or_default()
    }

    /// Filtres « Freeze » de la collection : (source, filtre).
    fn freeze_list(&self) -> Vec<(String, Source)> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        l.sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| s.filters.iter().filter(|f| f.id == ID).map(|f| (s.uuid.clone(), f.clone())))
            .collect()
    }

    /// Chaque image : filtres suivis, actions des sources activées ou
    /// montrées, raccourcis, puis `freeze_tick` de chaque filtre.
    pub(crate) fn freeze_tick(&mut self, dt: f32) {
        let found = self.freeze_list();
        if found.is_empty() && self.freezes.list.is_empty() {
            self.freezes.pending.clear();
            return;
        }
        // Filtres suivis : réglages relus (`freeze_update`), retirés avec
        // leur image figée.
        self.freezes.list.retain(|f| found.iter().any(|(p, s)| *p == f.parent && s.uuid == f.uuid));
        for (parent, f) in &found {
            let s = Settings::of(&f.settings);
            match self.freezes.list.iter_mut().find(|x| x.uuid == f.uuid) {
                Some(x) => {
                    x.s = s;
                    x.name = f.name.clone();
                }
                None => self.freezes.list.push(Inst {
                    uuid: f.uuid.clone(),
                    parent: parent.clone(),
                    name: f.name.clone(),
                    s,
                    duration: 0.0,
                    last_refresh: 0.0,
                    delayed_action: ACTION_NONE,
                    delay_duration: 0.0,
                }),
            }
        }
        let keep: HashSet<String> = self.freezes.list.iter().map(|f| f.uuid.clone()).collect();
        if let Some(v) = self.video.as_mut() {
            v.freeze_sync(&keep);
        }
        let mut changed = false;
        // `freeze_activate`, `_deactivate`, `_show`, `_hide`.
        let (active, showing) = self.active_sets();
        let (active, showing): (HashSet<String>, HashSet<String>) =
            (active.into_iter().collect(), showing.into_iter().collect());
        let (pa, ps) = self.freezes.seen.take().unwrap_or_default();
        for i in 0..self.freezes.list.len() {
            let (p, s) = (self.freezes.list[i].parent.clone(), self.freezes.list[i].s);
            for (now, before, action) in [
                (active.contains(&p), pa.contains(&p), s.activate_action),
                (!active.contains(&p), !pa.contains(&p), s.deactivate_action),
                (showing.contains(&p), ps.contains(&p), s.show_action),
                (!showing.contains(&p), !ps.contains(&p), s.hide_action),
            ] {
                if now && !before {
                    changed |= self.freeze_do_or_delay(i, action);
                }
            }
        }
        self.freezes.seen = Some((active, showing));
        // Raccourcis (`freeze_enable_hotkey`, `_disable_hotkey`,
        // `_screenshot_hotkey`).
        for (filter, op) in std::mem::take(&mut self.freezes.pending) {
            let Some(i) = self.freezes.list.iter().position(|f| f.uuid == filter) else { continue };
            let (p, u) = (self.freezes.list[i].parent.clone(), filter.clone());
            match op {
                FreezeOp::Enable if !self.freeze_enabled(&p, &u) => {
                    changed |= self.freeze_do_or_delay(i, ACTION_ENABLE)
                }
                FreezeOp::Disable if self.freeze_enabled(&p, &u) => {
                    changed |= self.freeze_do_or_delay(i, ACTION_DISABLE)
                }
                FreezeOp::Screenshot => self.screenshot_of(Some(&u)),
                _ => {}
            }
        }
        for i in 0..self.freezes.list.len() {
            changed |= self.freeze_step(i, dt);
        }
        if changed {
            self.refresh();
            self.freeze_hotkeys();
        }
    }

    /// `freeze_tick` d'un filtre.
    fn freeze_step(&mut self, i: usize, t: f32) -> bool {
        let mut changed = false;
        let f = &mut self.freezes.list[i];
        if f.delayed_action != ACTION_NONE {
            f.delay_duration += t;
            let delay = if f.delayed_action == ACTION_ENABLE { f.s.start_delay } else { f.s.end_delay };
            if f64::from(f.delay_duration) * 1000.0 >= delay as f64 {
                let a = f.delayed_action;
                changed |= self.freeze_do_action(i, a);
                self.freezes.list[i].delayed_action = ACTION_NONE;
            }
        }
        let (parent, uuid) = (self.freezes.list[i].parent.clone(), self.freezes.list[i].uuid.clone());
        if self.freeze_enabled(&parent, &uuid) {
            if self.freezes.list[i].s.log_enable && self.freezes.list[i].duration == 0.0 {
                log::info!("[Freeze Filter] Enabled '{}' '{}'", self.freeze_parent_name(i), self.freezes.list[i].name);
            }
            let f = &mut self.freezes.list[i];
            f.duration += t;
            if f.s.duration_max != 0 && f64::from(f.duration) * 1000.0 > f64::from(f.s.duration_max) {
                changed |= self.freeze_set_enabled(&parent, &uuid, false);
            } else if f.s.refresh_interval != 0
                && f.duration > f.last_refresh
                && f64::from(f.duration - f.last_refresh) * 1000.0 >= f64::from(f.s.refresh_interval)
            {
                f.last_refresh = f.duration;
                if let Some(v) = self.video.as_mut() {
                    v.freeze_refresh(&uuid);
                }
            }
        } else {
            if self.freezes.list[i].s.log_enable && self.freezes.list[i].duration != 0.0 {
                log::info!(
                    "[Freeze Filter] Disabled '{}' '{}' ",
                    self.freeze_parent_name(i),
                    self.freezes.list[i].name
                );
            }
            if let Some(v) = self.video.as_mut() {
                v.freeze_refresh(&uuid);
            }
            let f = &mut self.freezes.list[i];
            f.duration = 0.0;
            f.last_refresh = 0.0;
        }
        changed
    }

    /// Raccourcis des filtres « Freeze » de chaque scène, groupe et source,
    /// et l'état activé que voient leurs paires.
    pub(crate) fn freeze_hotkeys(&mut self) {
        let Ok(l) = &self.loaded else { return };
        // Et les filtres « Composite Blur » et « Source Record » : leurs
        // raccourcis vivent aussi sur la source.
        let records = &self.records;
        let list = |uuid: &str| -> Vec<crate::scene_hotkeys::FilterToggle> {
            l.source(uuid)
                .or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid))
                .map(|s| {
                    s.filters
                        .iter()
                        .filter_map(|f| match f.id.as_str() {
                            ID => Some((f.uuid.clone(), f.enabled, FilterKind::Freeze)),
                            crate::dir_watch_media::ID => {
                                let all = &crate::dir_watch_media::HOTKEYS;
                                let list = if s.id == "vlc_source" { &all[..] } else { &all[..3] };
                                Some((f.uuid.clone(), f.enabled, FilterKind::Singles(list)))
                            }
                            crate::dynamic_delay::ID => {
                                Some((f.uuid.clone(), f.enabled, FilterKind::Singles(&crate::dynamic_delay::HOTKEYS)))
                            }
                            id @ (crate::time_warp_scan::ID | crate::recursion_effect::ID) => {
                                let id = if id == crate::time_warp_scan::ID {
                                    crate::time_warp_scan::ID
                                } else {
                                    crate::recursion_effect::ID
                                };
                                Some((f.uuid.clone(), f.enabled, FilterKind::Toggle(id)))
                            }
                            crate::composite_blur::ID => {
                                Some((f.uuid.clone(), f.enabled, FilterKind::Blur(f.name.clone())))
                            }
                            crate::source_record::ID => {
                                let (recording, paused) = records.state(&f.uuid);
                                Some((f.uuid.clone(), f.enabled, FilterKind::Record { recording, paused }))
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        for h in &mut self.scene_hk {
            h.sync_freezes(&list(&h.uuid));
        }
        for h in &mut self.source_hk {
            h.sync_freezes(&list(&h.uuid));
        }
    }

    /// État d'un filtre suivi (essais) : durée active, action différée.
    #[cfg(test)]
    pub(crate) fn freeze_state(&self, uuid: &str) -> Option<(f32, u32)> {
        self.freezes.list.iter().find(|f| f.uuid == uuid).map(|f| (f.duration, f.delayed_action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reglages_lus_comme_le_module() {
        let s = Data::from_json(
            r#"{"duration": 1500, "refresh_interval": -1, "activate_action": 1, "start_delay": 250, "log_enable": true}"#,
        )
        .unwrap();
        let s = Settings::of(&s);
        assert_eq!((s.duration_max, s.refresh_interval, s.activate_action), (1500, u32::MAX, 1));
        assert_eq!((s.start_delay, s.end_delay, s.log_enable), (250, 0, true));
    }

    #[test]
    fn proprietes() {
        let p = properties();
        for k in ["duration", "refresh_interval", "start_delay", "end_delay", "log_enable", "mask", "mask_left"] {
            assert!(p.get(k).is_some(), "{k}");
        }
        let n = p.get("hide_action").and_then(|x| x.list()).map(|l| l.items.len());
        assert_eq!(n, Some(3));
        assert_eq!(
            p.get("mask_bottom").and_then(|x| x.float()).map(|f| (f.min, f.max, f.step)),
            Some((0.0, 100.0, 0.01))
        );
    }
}
