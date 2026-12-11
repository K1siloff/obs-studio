//! Une source telle qu'enregistrée dans une collection (`obs_save_source` /
//! `obs_load_source_type`).

use crate::types::{DeinterlaceFieldOrder, DeinterlaceMode, MonitoringType};
use obs_data::{Data, DataArray};

/// `MAKE_SEMANTIC_VERSION`
pub const fn semantic_version(major: u32, minor: u32, patch: u32) -> u32 {
    (major << 24) | (minor << 16) | patch
}

/// Décompose une version `prev_ver` en (majeure, mineure, correctif).
pub const fn split_version(v: u32) -> (u32, u32, u32) {
    (v >> 24, (v >> 16) & 0xFF, v & 0xFFFF)
}

pub const SCENE_ID: &str = "scene";
pub const GROUP_ID: &str = "group";

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub name: String,
    pub uuid: String,
    /// Identifiant sans version (`id`), par exemple `image_source`.
    pub id: String,
    /// Identifiant versionné (`versioned_id`), par exemple `ffmpeg_source`.
    pub versioned_id: String,
    pub settings: Data,
    pub hotkeys: Data,
    pub private_settings: Data,
    /// Version de libobs qui a enregistré la source.
    pub prev_ver: u32,
    pub volume: f32,
    pub balance: f32,
    /// Décalage de synchronisation audio, en nanosecondes.
    pub sync: i64,
    /// Pistes audio actives (bits 0 à 5).
    pub mixers: u32,
    pub flags: u32,
    pub enabled: bool,
    pub muted: bool,
    pub push_to_mute: bool,
    pub push_to_mute_delay: u64,
    pub push_to_talk: bool,
    pub push_to_talk_delay: u64,
    pub deinterlace_mode: DeinterlaceMode,
    pub deinterlace_field_order: DeinterlaceFieldOrder,
    pub monitoring_enabled: bool,
    pub canvas_uuid: Option<String>,
    /// Filtres, dans l'ordre du fichier.
    pub filters: Vec<Source>,
}

impl Source {
    /// Lit une source avec les valeurs par défaut de `obs_load_source_type`.
    pub fn from_data(d: &Data) -> Self {
        let id = d.get_string("id").to_owned();
        let versioned_id = match d.get_string("versioned_id") {
            "" => id.clone(),
            v => v.to_owned(),
        };
        let prev_ver = d.get_int("prev_ver") as u32;

        let number_or = |name: &str, def: f64| if d.contains(name) { d.get_double(name) } else { def };
        let bool_or = |name: &str, def: bool| if d.contains(name) { d.get_bool(name) } else { def };

        // Avant OBS 33, la surveillance audio était un type ; elle devient un booléen.
        let monitoring_type = MonitoringType::from_int(d.get_int("monitoring_type"));
        let monitoring_enabled = if prev_ver < semantic_version(33, 0, 0) {
            monitoring_type != MonitoringType::None
        } else {
            d.get_bool("monitoring_enabled")
        };

        let is_scene_like = id == SCENE_ID || id == GROUP_ID;
        let canvas_uuid = (is_scene_like && d.contains("canvas_uuid")).then(|| d.get_string("canvas_uuid").to_owned());

        Source {
            name: d.get_string("name").to_owned(),
            uuid: d.get_string("uuid").to_owned(),
            id,
            versioned_id,
            settings: d.get_obj("settings").cloned().unwrap_or_default(),
            hotkeys: d.get_obj("hotkeys").cloned().unwrap_or_default(),
            private_settings: d.get_obj("private_settings").cloned().unwrap_or_default(),
            prev_ver,
            volume: number_or("volume", 1.0) as f32,
            balance: number_or("balance", 0.5) as f32,
            sync: d.get_int("sync"),
            mixers: if d.contains("mixers") { d.get_int("mixers") as u32 } else { 0x3F },
            flags: d.get_int("flags") as u32,
            enabled: bool_or("enabled", true),
            muted: d.get_bool("muted"),
            push_to_mute: d.get_bool("push-to-mute"),
            push_to_mute_delay: d.get_int("push-to-mute-delay") as u64,
            push_to_talk: d.get_bool("push-to-talk"),
            push_to_talk_delay: d.get_int("push-to-talk-delay") as u64,
            deinterlace_mode: DeinterlaceMode::from_int(d.get_int("deinterlace_mode")),
            deinterlace_field_order: DeinterlaceFieldOrder::from_int(d.get_int("deinterlace_field_order")),
            monitoring_enabled,
            canvas_uuid,
            filters: d.get_array("filters").map(|a| a.iter().map(Source::from_data).collect()).unwrap_or_default(),
        }
    }

    pub fn is_scene(&self) -> bool {
        self.id == SCENE_ID
    }

    pub fn is_group(&self) -> bool {
        self.id == GROUP_ID
    }

    /// Écrit la source dans `d` dans l'ordre de `obs_save_source`. Les clés
    /// déjà présentes gardent leur place, les autres champs (propres aux
    /// transitions, par exemple) sont conservés.
    pub fn save_into(&self, d: &mut Data) {
        d.set_int("prev_ver", i64::from(self.prev_ver));
        d.set_string("name", &self.name);
        d.set_string("uuid", &self.uuid);
        d.set_string("id", &self.id);
        d.set_string("versioned_id", &self.versioned_id);
        d.set_obj("settings", self.settings.clone());
        d.set_int("mixers", i64::from(self.mixers));
        d.set_int("sync", self.sync);
        d.set_int("flags", i64::from(self.flags));
        d.set_double("volume", f64::from(self.volume));
        d.set_double("balance", f64::from(self.balance));
        d.set_bool("enabled", self.enabled);
        d.set_bool("muted", self.muted);
        d.set_bool("push-to-mute", self.push_to_mute);
        d.set_int("push-to-mute-delay", self.push_to_mute_delay as i64);
        d.set_bool("push-to-talk", self.push_to_talk);
        d.set_int("push-to-talk-delay", self.push_to_talk_delay as i64);
        d.set_obj("hotkeys", self.hotkeys.clone());
        d.set_int("deinterlace_mode", self.deinterlace_mode.to_int());
        d.set_int("deinterlace_field_order", self.deinterlace_field_order.to_int());
        let monitoring = if self.monitoring_enabled { MonitoringType::MonitorAndOutput } else { MonitoringType::None };
        d.set_int("monitoring_type", monitoring.to_int());
        d.set_bool("monitoring_enabled", self.monitoring_enabled);
        if let Some(canvas) = &self.canvas_uuid {
            d.set_string("canvas_uuid", canvas);
        }
        d.set_obj("private_settings", self.private_settings.clone());

        if !self.filters.is_empty() {
            let old = d.get_array("filters").cloned().unwrap_or_default();
            let filters: DataArray = self
                .filters
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let mut fd = old.get(i).cloned().unwrap_or_default();
                    f.save_into(&mut fd);
                    fd
                })
                .collect();
            d.set_array("filters", filters);
        } else {
            // Le dernier filtre retiré.
            d.erase("filters");
        }
    }

    /// Nouveau document pour cette source.
    pub fn to_data(&self) -> Data {
        let mut d = Data::new();
        self.save_into(&mut d);
        d
    }
}
