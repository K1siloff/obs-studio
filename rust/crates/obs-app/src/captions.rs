//! Outils > Sous-titres (expérimental) (`frontend-tools/captions.cpp`) : le
//! son d'une source passe par la reconnaissance vocale de Windows
//! ([`obs_platform::speech`]) ; chaque phrase reconnue part en sous-titre
//! CEA-608 dans la diffusion en cours (`obs_output_output_caption_text1`).
//!
//! Les réglages sont rangés dans la collection, `modules` > `captions`
//! (`source`, `enabled`, `lang_id`, `provider`), et la reconnaissance
//! reprend au chargement si elle était active.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Align, Layout, RichText};
use egui_phosphor::regular as icon;
use obs_data::Data;
use obs_platform::speech::{self, Recognizer};
use std::sync::{Arc, Mutex, Weak};

pub const MODULE: &str = "captions";
/// `DEFAULT_HANDLER`.
pub const DEFAULT_HANDLER: &str = "mssapi";
/// Nom du fournisseur (`mssapi_info.name`).
pub const MSSAPI_NAME: &str = "Microsoft Speech-to-Text";
/// `Captions.Error.GenericFail`.
pub const GENERIC_FAIL: &str = "Échec du démarrage des sous-titres";

/// Fournisseurs (`handler_types`).
pub fn handler_types() -> Vec<(&'static str, &'static str)> {
    vec![(DEFAULT_HANDLER, MSSAPI_NAME)]
}

/// Réglages enregistrés (`save_caption_data`).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub source: String,
    pub enabled: bool,
    pub lang_id: i64,
    pub provider: String,
}

impl Settings {
    /// Lecture : valeurs par défaut de `lang_id` (langue du système) et
    /// `provider`.
    pub fn load(modules: Option<&Data>, default_lang: u16) -> Self {
        let mut obj = modules.and_then(|m| m.get_obj(MODULE).cloned()).unwrap_or_default();
        obj.set_default_int("lang_id", i64::from(default_lang));
        obj.set_default_string("provider", DEFAULT_HANDLER);
        Self {
            source: obj.get_string("source").to_owned(),
            enabled: obj.get_bool("enabled"),
            lang_id: obj.get_int("lang_id"),
            provider: obj.get_string("provider").to_owned(),
        }
    }

    pub fn to_data(&self) -> Data {
        let mut d = Data::new();
        d.set_string("source", &self.source);
        d.set_bool("enabled", self.enabled);
        d.set_int("lang_id", self.lang_id);
        d.set_string("provider", &self.provider);
        d
    }
}

/// Sous-titres poussés dans la diffusion en cours
/// (`obs_frontend_get_streaming_output`).
static STREAM: Mutex<Option<Weak<Mutex<crate::caption_sei::Track>>>> = Mutex::new(None);

/// La diffusion `track` reçoit désormais les sous-titres.
pub fn set_stream_track(track: &Arc<Mutex<crate::caption_sei::Track>>) {
    *STREAM.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(track));
}

/// `caption_text` : vers la diffusion, s'il y en a une.
pub fn caption_text(text: &str) {
    let track = STREAM.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(Weak::upgrade);
    if let Some(t) = track {
        log::debug!("Caption text: {text}");
        t.lock().unwrap_or_else(|e| e.into_inner()).push(text, crate::caption_sei::DEFAULT_DURATION);
    }
}

/// Reconnaissance en cours : le reconnaisseur et le rappel de capture de
/// la source (retiré quand il est lâché).
struct Running {
    _listener: Arc<obs_audio::filters::Listener>,
}

/// `obs_captions`.
pub struct Captions {
    pub handler_id: String,
    pub source_name: String,
    pub lang_id: u16,
    handler: Option<Running>,
}

impl Default for Captions {
    fn default() -> Self {
        Self {
            handler_id: DEFAULT_HANDLER.into(),
            source_name: String::new(),
            lang_id: speech::user_default_ui_language(),
            handler: None,
        }
    }
}

/// Son d'une source vers le reconnaisseur (`captions_handler::push_audio`) :
/// mono 16 bits à la fréquence demandée par SAPI.
fn feeder(rec: Arc<Recognizer>, in_rate: u32) -> Arc<obs_audio::filters::Listener> {
    let bin = crate::outputs::bin_dir();
    let state: Mutex<Option<(obs_platform::resample::Resampler, u32, usize)>> = Mutex::new(None);
    Arc::new(move |planes: &[&[f32]], frames: usize, _muted: bool| {
        let Some(bin) = bin.as_deref() else { return };
        let out_rate = rec.sample_rate();
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if st.as_ref().is_none_or(|(_, r, c)| *r != out_rate || *c != planes.len()) {
            *st = obs_platform::resample::Resampler::new(bin, in_rate, planes.len(), out_rate, 1)
                .map(|r| (r, out_rate, planes.len()));
        }
        let Some((r, _, _)) = st.as_mut() else { return };
        let out = r.convert(planes, frames);
        if let Some(mono) = out.first() {
            let pcm: Vec<i16> = mono.iter().map(|&v| speech::to_s16(v)).collect();
            rec.push(&pcm);
        }
    })
}

impl Captions {
    pub fn started(&self) -> bool {
        self.handler.is_some()
    }

    /// `obs_captions::start` : `Err` porte le message à afficher.
    pub fn start(&mut self, source_uuid: Option<&str>, sample_rate: u32) -> Result<(), String> {
        if self.handler.is_some() || !speech::valid_lang(self.lang_id) {
            return Ok(());
        }
        if !handler_types().iter().any(|(id, _)| *id == self.handler_id) {
            log::warn!("[Captions] Failed to find handler '{}'", self.handler_id);
            return Ok(());
        }
        let Some(uuid) = source_uuid else {
            log::warn!("[Captions] Source invalid");
            return Ok(());
        };
        match Recognizer::start(self.lang_id, Box::new(|t| caption_text(&t))) {
            Ok(rec) => {
                let listener = feeder(Arc::new(rec), sample_rate);
                obs_audio::filters::listen(uuid, &listener);
                self.handler = Some(Running { _listener: listener });
                Ok(())
            }
            Err(e) => {
                log::warn!("[Captions] Failed to create handler: {e}");
                Err(GENERIC_FAIL.into())
            }
        }
    }

    /// `obs_captions::stop`.
    pub fn stop(&mut self) {
        self.handler = None;
    }
}

/// Le dialogue (`CaptionsDialog`).
#[derive(Clone, Debug, Default)]
pub struct Dialog {
    /// Sources qui ont du son, dans l'ordre d'`obs_enum_sources`.
    pub sources: Vec<String>,
    pub locales: Vec<(u16, String)>,
}

impl App {
    /// Identifiant de la source nommée (`GetWeakSourceByName`).
    fn caption_source_uuid(&self, name: &str) -> Option<String> {
        let l = self.loaded.as_ref().ok()?;
        l.sources.iter().chain(l.globals.iter().map(|(_, s)| s)).find(|s| s.name == name).map(|s| s.uuid.clone())
    }

    fn captions_rate(&self) -> u32 {
        self.profile.as_ref().map_or(48000, |p| p.sample_rate)
    }

    /// `obs_captions::start`, message d'erreur affiché en cas d'échec.
    pub(crate) fn captions_start(&mut self) {
        let uuid = self.caption_source_uuid(&self.captions.source_name);
        let rate = self.captions_rate();
        if let Err(e) = self.captions.start(uuid.as_deref(), rate) {
            self.captions_error = Some(e);
        }
    }

    /// `save_caption_data` (chargement) : arrêt, réglages de la collection,
    /// reprise si la reconnaissance était active.
    pub(crate) fn load_captions(&mut self) {
        self.captions.stop();
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned());
        let s = Settings::load(modules.as_ref(), speech::user_default_ui_language());
        self.captions.source_name = s.source;
        self.captions.lang_id = s.lang_id as u16;
        self.captions.handler_id = s.provider;
        if s.enabled && !self.test {
            self.captions_start();
        }
    }

    /// `save_caption_data` (enregistrement).
    pub(crate) fn save_captions(&mut self) {
        let s = Settings {
            source: self.captions.source_name.clone(),
            enabled: self.captions.started(),
            lang_id: i64::from(self.captions.lang_id),
            provider: self.captions.handler_id.clone(),
        };
        if let Some(d) = self.doc.as_mut() {
            d.set_module(MODULE, s.to_data());
        }
    }

    /// Ouverture du dialogue : sources audio (`OBS_SOURCE_AUDIO`) et langues
    /// reconnues.
    pub(crate) fn open_captions(&mut self) {
        let sources = match &self.loaded {
            Ok(l) => l
                .globals
                .iter()
                .map(|(_, s)| s)
                .chain(l.sources.iter())
                .filter(|s| crate::ws_requests::output_flags(&s.versioned_id) & crate::props_filters::AUDIO != 0)
                .map(|s| s.name.clone())
                .collect(),
            Err(_) => Vec::new(),
        };
        let locales: Vec<(u16, String)> = speech::valid_locales()
            .into_iter()
            .map(|l| {
                let name = if l.system { format!("Langue du système actuelle ({})", l.name) } else { l.name };
                (l.id, name)
            })
            .collect();
        // Langue enregistrée absente : la première, reconnaissance relancée.
        if !locales.is_empty() && !locales.iter().any(|(id, _)| *id == self.captions.lang_id) {
            self.restart_captions(|c| c.lang_id = locales[0].0);
        }
        self.captions_dialog = Some(Dialog { sources, locales });
    }

    /// Un réglage change : arrêt, changement, reprise si c'était lancé.
    fn restart_captions(&mut self, f: impl FnOnce(&mut Captions)) {
        let started = self.captions.started();
        if started {
            self.captions.stop();
        }
        f(&mut self.captions);
        if started {
            self.captions_start();
        }
    }

    /// Fenêtre « Sous-titres (expérimental) ».
    pub(crate) fn captions_window(&mut self, ctx: &egui::Context) {
        if let Some(msg) = self.captions_error.clone() {
            let mut ok = false;
            egui::Modal::new(egui::Id::unique("sous-titres-erreur")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(RichText::new(GENERIC_FAIL).font(medium(15.0)).color(TITLE()));
                ui.add_space(8.0);
                ui.label(format!("{}  {msg}", icon::WARNING));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = ui.button("OK").clicked();
                });
            });
            if ok {
                self.captions_error = None;
            }
        }
        let Some(dlg) = self.captions_dialog.take() else { return };
        let mut open = true;
        let mut close = false;
        let mut source = self.captions.source_name.clone();
        let mut enable = self.captions.started();
        let mut lang = self.captions.lang_id;
        let mut provider = self.captions.handler_id.clone();
        let usable = !dlg.locales.is_empty();
        egui::Window::new("Sous-titres (expérimental)")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(519.0)
            .show(ctx, |ui| {
                egui::Grid::new("sous-titres").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("");
                    ui.add_enabled(usable, egui::Checkbox::new(&mut enable, "Activer"));
                    ui.end_row();
                    ui.label("Source audio");
                    ui.add_enabled_ui(usable, |ui| {
                        // Source introuvable : la ligne vide.
                        let shown = if dlg.sources.contains(&source) { source.clone() } else { String::new() };
                        egui::ComboBox::from_id_salt("sous-titres-source").width(380.0).selected_text(shown).show_ui(
                            ui,
                            |ui| {
                                ui.selectable_value(&mut source, String::new(), " ");
                                for n in &dlg.sources {
                                    ui.selectable_value(&mut source, n.clone(), n);
                                }
                            },
                        );
                    });
                    ui.end_row();
                    ui.label("Langue");
                    let current = dlg.locales.iter().find(|(id, _)| *id == lang).map_or("", |(_, n)| n.as_str());
                    ui.add_enabled_ui(usable, |ui| {
                        egui::ComboBox::from_id_salt("sous-titres-langue").width(380.0).selected_text(current).show_ui(
                            ui,
                            |ui| {
                                for (id, n) in &dlg.locales {
                                    ui.selectable_value(&mut lang, *id, n);
                                }
                            },
                        );
                    });
                    ui.end_row();
                    ui.label("Fournisseur");
                    let pname = handler_types().into_iter().find(|(id, _)| *id == provider).map_or("", |(_, n)| n);
                    egui::ComboBox::from_id_salt("sous-titres-fournisseur").width(380.0).selected_text(pname).show_ui(
                        ui,
                        |ui| {
                            for (id, n) in handler_types() {
                                ui.selectable_value(&mut provider, id.to_owned(), n);
                            }
                        },
                    );
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.vertical_centered(|ui| {
                    if ui.button("Ok").clicked() {
                        close = true;
                    }
                });
            });
        if source != self.captions.source_name {
            // `on_source_currentIndexChanged`.
            self.restart_captions(|c| c.source_name = source);
        }
        if lang != self.captions.lang_id {
            // `on_language_currentIndexChanged`.
            self.restart_captions(|c| c.lang_id = lang);
        }
        if provider != self.captions.handler_id {
            // `on_provider_currentIndexChanged`.
            self.restart_captions(|c| c.handler_id = provider);
        }
        if enable != self.captions.started() {
            // `on_enable_clicked` : la case se décoche si rien n'a démarré.
            if enable {
                self.captions_start();
            } else {
                self.captions.stop();
            }
        }
        self.save_captions();
        if !close && open {
            self.captions_dialog = Some(dlg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reglages_comme_obs() {
        // Rien d'enregistré : langue du système, fournisseur par défaut.
        let s = Settings::load(None, 0x040c);
        assert_eq!(
            s,
            Settings { source: String::new(), enabled: false, lang_id: 0x040c, provider: DEFAULT_HANDLER.into() }
        );
        let s = Settings { source: "Micro".into(), enabled: true, lang_id: 0x0409, provider: "mssapi".into() };
        let mut modules = Data::new();
        modules.set_obj(MODULE, s.to_data());
        assert_eq!(Settings::load(Some(&modules), 0x040c), s);
        let json: serde_json::Value = serde_json::from_str(&s.to_data().to_json()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"source": "Micro", "enabled": true, "lang_id": 1033, "provider": "mssapi"})
        );
    }

    #[test]
    fn texte_vers_la_diffusion() {
        let track = Arc::new(Mutex::new(crate::caption_sei::Track::default()));
        caption_text("avant");
        set_stream_track(&track);
        caption_text("pendant");
        assert_eq!(track.lock().unwrap().pending(), 1);
        drop(track);
        // Diffusion terminée : plus rien n'est gardé.
        caption_text("après");
    }
}
