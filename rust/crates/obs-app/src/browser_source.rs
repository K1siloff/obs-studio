//! Côté interface des sources navigateur (`obs-browser-plugin.cpp`,
//! `browser-client.cpp`) : réglages du moteur, réponses aux fonctions de
//! `window.obsstudio` selon le niveau d'accès de la page, et événements de
//! l'interface relayés aux pages (`handle_obs_frontend_event`).

use std::path::Path;
use std::sync::OnceLock;

use obs_platform::cef::{Arg, InitConfig, Request};
use serde_json::{Value as Json, json};

use crate::App;

/// `ControlLevel`
mod level {
    pub const READ_OBS: i32 = 1;
    pub const READ_USER: i32 = 2;
    pub const BASIC: i32 = 3;
    pub const ADVANCED: i32 = 4;
    pub const ALL: i32 = 5;
}

/// `BrowserInit` : fichiers d'OBS, dossier de cache de ce programme
/// (`plugin_config/obs-browser`, à part de celui d'OBS qui le verrouille),
/// langue d'OBS. Calculé une fois.
pub(crate) fn init_config(obs_config: Option<&Path>) -> Option<&'static InitConfig> {
    static CFG: OnceLock<Option<InitConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let dir = crate::video::browser_files_dir()?;
        if !obs_platform::cef::files_present(&dir) {
            log::warn!("[obs-browser]: libcef.dll ou obs-browser-page.exe absent de {}", dir.display());
            return None;
        }
        // Les essais ont leur propre cache (verrou de profil de Chromium),
        // toujours le même : le moteur tient ses fichiers jusqu'à la fin du
        // processus, un dossier par essai ne pourrait pas être effacé.
        let cache = if cfg!(test) {
            std::env::temp_dir().join("obs-rs-browser-essais")
        } else {
            crate::journal::data_dir()?.join("plugin_config").join("obs-browser")
        };
        Some(InitConfig { dir, cache, locale: locale(obs_config), obs_version: crate::doc::libobs_version() })
    })
    .as_ref()
}

/// `obs_get_locale()` : langue choisie dans user.ini, sinon celle de
/// Windows qu'OBS sait afficher (`OBSApp::InitLocale`).
fn locale(obs_config: Option<&Path>) -> String {
    let user =
        obs_config.and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok());
    let user = user.unwrap_or_default();
    match crate::settings_general::obs_data_dir() {
        Some(data) => {
            let names = crate::settings_general::locale_names(&data);
            crate::settings_general::current_locale(
                &user,
                &names,
                &obs_platform::system::preferred_ui_languages(),
                &data,
            )
        }
        None => user.get_string("General", "Language").unwrap_or("en-US").to_owned(),
    }
}

/// Ce que l'interface montre aux pages, comparé d'une image à l'autre
/// (`OBS_FRONTEND_EVENT_SCENE_CHANGED`, `…_LIST_CHANGED`, transitions).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Seen {
    scene: Option<String>,
    scenes: Vec<String>,
    transition: String,
    transitions: Vec<String>,
}

impl App {
    /// Scènes dans l'ordre de la liste (`obs_frontend_get_scenes`).
    fn browser_scene_names(&self) -> Vec<String> {
        self.loaded.as_ref().map(|l| l.order.clone()).unwrap_or_default()
    }

    /// `{"name", "width", "height"}` de la scène au programme.
    fn browser_current_scene(&self) -> Option<Json> {
        let l = self.loaded.as_ref().ok()?;
        l.scene(&self.program)?;
        Some(json!({"name": self.program, "width": l.base.width, "height": l.base.height}))
    }

    /// `BrowserClient::OnProcessMessageReceived` : le niveau d'accès de la
    /// page ouvre les fonctions des niveaux inférieurs. `None` : pas de
    /// réponse (aucune scène au programme).
    fn browser_answer(&mut self, source: &str, r: &Request) -> Option<Json> {
        let name = r.name.as_str();
        let lvl = r.control_level;
        let arg1 = || match r.args.first() {
            Some(Arg::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let mut out = Json::Null;
        if lvl >= level::ALL {
            let call = match name {
                "startRecording" => Some(("StartRecord", json!({}))),
                "stopRecording" => Some(("StopRecord", json!({}))),
                "startStreaming" => Some(("StartStream", json!({}))),
                "stopStreaming" => Some(("StopStream", json!({}))),
                "pauseRecording" => Some(("PauseRecord", json!({}))),
                "unpauseRecording" => Some(("ResumeRecord", json!({}))),
                "startVirtualcam" => Some(("StartVirtualCam", json!({}))),
                "stopVirtualcam" => Some(("StopVirtualCam", json!({}))),
                _ => None,
            };
            if let Some((kind, data)) = call {
                self.ws_call(kind, data);
            }
        }
        if lvl >= level::ADVANCED {
            match name {
                "startReplayBuffer" => {
                    self.ws_call("StartReplayBuffer", json!({}));
                }
                "stopReplayBuffer" => {
                    self.ws_call("StopReplayBuffer", json!({}));
                }
                "setCurrentScene" => {
                    let scene = arg1();
                    let found = self.loaded.as_ref().ok().map(|l| {
                        (l.scene(&scene).map(|(s, _)| s.uuid.clone()), l.sources.iter().any(|s| s.name == scene))
                    });
                    match found {
                        Some((Some(uuid), _)) => {
                            self.ws_call("SetCurrentProgramScene", json!({"sceneUuid": uuid}));
                        }
                        Some((None, true)) => {
                            log::warn!("Browser source '{source}' tried to switch to '{scene}' which isn't a scene")
                        }
                        _ => log::warn!(
                            "Browser source '{source}' tried to switch to scene '{scene}' which doesn't exist"
                        ),
                    }
                }
                "setCurrentTransition" => {
                    let t = arg1();
                    if self.ws_transitions().iter().any(|x| x.0 == t) {
                        self.ws_call("SetCurrentSceneTransition", json!({"transitionName": t}));
                    } else {
                        log::warn!(
                            "Browser source '{source}' tried to change the current transition to '{t}' which doesn't exist"
                        );
                    }
                }
                _ => {}
            }
        }
        if lvl >= level::BASIC && name == "saveReplayBuffer" {
            self.ws_call("SaveReplayBuffer", json!({}));
        }
        if lvl >= level::READ_USER {
            match name {
                "getScenes" => out = json!(self.browser_scene_names()),
                "getCurrentScene" => out = self.browser_current_scene()?,
                "getTransitions" => out = json!(self.ws_transitions().into_iter().map(|t| t.0).collect::<Vec<_>>()),
                "getCurrentTransition" => out = json!(self.ws_current_transition().0),
                _ => {}
            }
        }
        if lvl >= level::READ_OBS && name == "getStatus" {
            out = json!({
                "recording": self.recording_active(),
                "streaming": self.streaming_active(),
                "recordingPaused": self.rec_ui.rec.as_ref().is_some_and(crate::outputs::Recording::is_paused),
                "replaybuffer": self.replay_active(),
                "virtualcam": self.vcam_active(),
            });
        }
        if name == "getControlLevel" {
            out = json!(lvl);
        }
        Some(out)
    }

    /// Chaque image : appels des pages, puis événements de l'interface.
    pub(crate) fn browser_tick(&mut self) {
        let requests = self.video.as_ref().map(crate::video::Video::take_browser_requests).unwrap_or_default();
        for (source, r) in requests {
            if let Some(j) = self.browser_answer(&source, &r) {
                r.reply(&j.to_string());
            }
        }
        if !self.video.as_ref().is_some_and(crate::video::Video::has_browsers) {
            self.browser_seen = None;
            return;
        }
        let now = Seen {
            scene: self.browser_current_scene().map(|_| self.program.clone()),
            scenes: self.browser_scene_names(),
            transition: self.ws_current_transition().0,
            transitions: self.ws_transitions().into_iter().map(|t| t.0).collect(),
        };
        let Some(prev) = self.browser_seen.replace(now.clone()) else { return };
        if prev.scenes != now.scenes {
            self.browser_event("obsSceneListChanged", &json!(now.scenes).to_string());
        }
        if prev.scene != now.scene
            && let Some(j) = self.browser_current_scene()
        {
            self.browser_event("obsSceneChanged", &j.to_string());
        }
        if prev.transitions != now.transitions {
            self.browser_event("obsTransitionListChanged", &json!(now.transitions).to_string());
        }
        if prev.transition != now.transition {
            self.browser_event("obsTransitionChanged", &json!({"name": now.transition}).to_string());
        }
    }

    /// `DispatchJSEvent(name, json)` vers toutes les pages.
    pub(crate) fn browser_event(&self, name: &str, json: &str) {
        if let Some(v) = &self.video {
            v.browser_dispatch_all(name, json);
        }
    }

    /// Événements des sorties (`ws_output`) relayés aux pages.
    pub(crate) fn browser_output_event(&self, kind: &str, data: &Json) {
        use crate::ws_requests::out_state::*;
        let state = data.get("outputState").and_then(Json::as_str).unwrap_or("");
        let ev = match (kind, state) {
            ("StreamStateChanged", STARTING) => "obsStreamingStarting",
            ("StreamStateChanged", STARTED) => "obsStreamingStarted",
            ("StreamStateChanged", STOPPING) => "obsStreamingStopping",
            ("StreamStateChanged", STOPPED) => "obsStreamingStopped",
            ("RecordStateChanged", STARTING) => "obsRecordingStarting",
            ("RecordStateChanged", STARTED) => "obsRecordingStarted",
            ("RecordStateChanged", PAUSED) => "obsRecordingPaused",
            ("RecordStateChanged", RESUMED) => "obsRecordingUnpaused",
            ("RecordStateChanged", STOPPING) => "obsRecordingStopping",
            ("RecordStateChanged", STOPPED) => "obsRecordingStopped",
            ("ReplayBufferStateChanged", STARTING) => "obsReplaybufferStarting",
            ("ReplayBufferStateChanged", STARTED) => "obsReplaybufferStarted",
            ("ReplayBufferStateChanged", STOPPING) => "obsReplaybufferStopping",
            ("ReplayBufferStateChanged", STOPPED) => "obsReplaybufferStopped",
            ("ReplayBufferSaved", _) => "obsReplaybufferSaved",
            ("VirtualcamStateChanged", STARTED) => "obsVirtualcamStarted",
            ("VirtualcamStateChanged", STOPPED) => "obsVirtualcamStopped",
            _ => return,
        };
        self.browser_event(ev, "null");
    }

    /// `OBS_FRONTEND_EVENT_EXIT` puis `obs_module_unload` : pages fermées,
    /// boucle du moteur quittée.
    pub(crate) fn browser_exit(&mut self) {
        self.browser_close();
        obs_platform::cef::shutdown();
    }

    /// `obsExit` envoyé aux pages, puis pages fermées ; le moteur reste
    /// (il ne redémarre pas dans le même processus).
    pub(crate) fn browser_close(&mut self) {
        self.browser_event("obsExit", "null");
        if let Some(v) = self.video.as_mut() {
            v.close_browsers();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn json_comme_nlohmann() {
        // `nlohmann::json` range les clés par ordre alphabétique.
        let j = json!({"name": "Scène", "width": 1920, "height": 1080});
        assert_eq!(j.to_string(), r#"{"height":1080,"name":"Scène","width":1920}"#);
        let s = json!({"recording": false, "streaming": true, "recordingPaused": false, "replaybuffer": false, "virtualcam": false});
        assert_eq!(
            s.to_string(),
            r#"{"recording":false,"recordingPaused":false,"replaybuffer":false,"streaming":true,"virtualcam":false}"#
        );
    }
}
