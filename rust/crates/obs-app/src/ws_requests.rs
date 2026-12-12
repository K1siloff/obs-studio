//! Requêtes et événements d'obs-websocket, sur la collection ouverte.
//!
//! Chaque requête suit son gestionnaire C (`RequestHandler_*.cpp`) : mêmes
//! champs, mêmes contrôles, mêmes messages d'erreur. La suite est dans
//! `ws_requests/more.rs`.
//!
//! Les événements naissent d'une comparaison, image par image, de l'état
//! de la collection avec celui de l'image précédente, comme les signaux de
//! libobs que le module écoute.

mod more;

use crate::App;
use crate::ws_server::{self as ws, R, Reply, Request, Session, status, sub, wslog};
use obs_data::Data;
use obs_scene::{BlendType, BoundsType, DeinterlaceFieldOrder, DeinterlaceMode, Scene, SceneItem, Source};
use serde_json::{Map, Value, json};

/// `MAIN_CANVAS_NAME`, `MAIN_CANVAS_UUID` d'`obs-canvas.c`.
const MAIN_CANVAS_NAME: &str = "Main";
const MAIN_CANVAS_UUID: &str = "6c69626f-6273-4c00-9d88-c5136d61696e";

/// `MAX_AUDIO_MIXES`
const MAX_AUDIO_MIXES: u32 = 6;

/// Requêtes proposées (`availableRequests`).
pub const REQUESTS: &[&str] = &[
    // Général
    "GetVersion",
    "GetStats",
    "BroadcastCustomEvent",
    "CallVendorRequest",
    "Sleep",
    // Configuration
    "GetPersistentData",
    "SetPersistentData",
    "GetSceneCollectionList",
    "SetCurrentSceneCollection",
    "CreateSceneCollection",
    "GetProfileList",
    "SetCurrentProfile",
    "CreateProfile",
    "RemoveProfile",
    "GetVideoSettings",
    "GetRecordDirectory",
    // Sources
    "GetSourceActive",
    // Scènes
    "GetSceneList",
    "GetGroupList",
    "GetCurrentProgramScene",
    "SetCurrentProgramScene",
    "GetCurrentPreviewScene",
    "SetCurrentPreviewScene",
    "CreateScene",
    "RemoveScene",
    "SetSceneName",
    "GetSceneSceneTransitionOverride",
    "SetSceneSceneTransitionOverride",
    // Entrées
    "GetInputList",
    "GetInputKindList",
    "GetSpecialInputs",
    "CreateInput",
    "RemoveInput",
    "SetInputName",
    "GetInputDefaultSettings",
    "GetInputSettings",
    "SetInputSettings",
    "GetInputMute",
    "SetInputMute",
    "ToggleInputMute",
    "GetInputVolume",
    "SetInputVolume",
    "GetInputAudioBalance",
    "SetInputAudioBalance",
    "GetInputAudioSyncOffset",
    "SetInputAudioSyncOffset",
    "GetInputAudioMonitorType",
    "SetInputAudioMonitorType",
    "GetInputAudioTracks",
    "SetInputAudioTracks",
    "GetInputDeinterlaceMode",
    "SetInputDeinterlaceMode",
    "GetInputDeinterlaceFieldOrder",
    "SetInputDeinterlaceFieldOrder",
    // Transitions
    "GetTransitionKindList",
    "GetSceneTransitionList",
    "GetCurrentSceneTransition",
    "SetCurrentSceneTransition",
    "SetCurrentSceneTransitionDuration",
    "SetCurrentSceneTransitionSettings",
    "TriggerStudioModeTransition",
    // Filtres
    "GetSourceFilterKindList",
    "GetSourceFilterList",
    "GetSourceFilterDefaultSettings",
    "CreateSourceFilter",
    "RemoveSourceFilter",
    "SetSourceFilterName",
    "GetSourceFilter",
    "SetSourceFilterIndex",
    "SetSourceFilterSettings",
    "SetSourceFilterEnabled",
    // Éléments de scène
    "GetSceneItemList",
    "GetGroupSceneItemList",
    "GetSceneItemId",
    "GetSceneItemSource",
    "CreateSceneItem",
    "RemoveSceneItem",
    "DuplicateSceneItem",
    "GetSceneItemTransform",
    "SetSceneItemTransform",
    "GetSceneItemEnabled",
    "SetSceneItemEnabled",
    "GetSceneItemLocked",
    "SetSceneItemLocked",
    "GetSceneItemIndex",
    "SetSceneItemIndex",
    "GetSceneItemBlendMode",
    "SetSceneItemBlendMode",
    // Sorties
    "GetVirtualCamStatus",
    "ToggleVirtualCam",
    "StartVirtualCam",
    "StopVirtualCam",
    "GetReplayBufferStatus",
    "ToggleReplayBuffer",
    "StartReplayBuffer",
    "StopReplayBuffer",
    "SaveReplayBuffer",
    "GetLastReplayBufferReplay",
    // Diffusion
    "GetStreamStatus",
    "ToggleStream",
    "StartStream",
    "StopStream",
    // Enregistrement
    "GetRecordStatus",
    "ToggleRecord",
    "StartRecord",
    "StopRecord",
    "ToggleRecordPause",
    "PauseRecord",
    "ResumeRecord",
    "SplitRecordFile",
    "CreateRecordChapter",
    // Entrées média
    "GetMediaInputStatus",
    "SetMediaInputCursor",
    "OffsetMediaInputCursor",
    "TriggerMediaInputAction",
    // Interface
    "GetStudioModeEnabled",
    "SetStudioModeEnabled",
    "OpenInputPropertiesDialog",
    "OpenInputFiltersDialog",
    "GetMonitorList",
    "OpenVideoMixProjector",
    "OpenSourceProjector",
    "OpenInputInteractDialog",
    // Raccourcis
    "GetHotkeyList",
    "TriggerHotkeyByName",
    "TriggerHotkeyByKeySequence",
    // Profil, diffusion, canevas
    "GetProfileParameter",
    "SetProfileParameter",
    "SetVideoSettings",
    "GetStreamServiceSettings",
    "SetStreamServiceSettings",
    "SetRecordDirectory",
    "GetCanvasList",
    "SendStreamCaption",
    // Sources
    "GetSourceScreenshot",
    "SaveSourceScreenshot",
    "GetSourcePrivateSettings",
    "SetSourcePrivateSettings",
    "GetSceneItemPrivateSettings",
    "SetSceneItemPrivateSettings",
    "GetInputPropertiesListPropertyItems",
    "PressInputPropertiesButton",
    // Transition
    "GetCurrentSceneTransitionCursor",
    "SetTBarPosition",
    // Sorties
    "GetOutputList",
    "GetOutputStatus",
    "ToggleOutput",
    "StartOutput",
    "StopOutput",
    "GetOutputSettings",
    "SetOutputSettings",
];

// ------------------------------------------------------------ outils

/// `obs_source_info.output_flags` des types connus (après
/// `obs_register_source`) ; 0 pour un type absent, comme libobs.
pub fn output_flags(versioned: &str) -> u32 {
    const VIDEO: u32 = 1;
    const AUDIO: u32 = 1 << 1;
    const ASYNC: u32 = 1 << 2;
    const CUSTOM_DRAW: u32 = 1 << 3;
    const INTERACTION: u32 = 1 << 5;
    const COMPOSITE: u32 = 1 << 6;
    const DO_NOT_DUPLICATE: u32 = 1 << 7;
    const DEPRECATED: u32 = 1 << 8;
    const DO_NOT_SELF_MONITOR: u32 = 1 << 9;
    const CAP_OBSOLETE: u32 = 1 << 10;
    const CONTROLLABLE_MEDIA: u32 = 1 << 13;
    const SRGB: u32 = 1 << 15;
    match versioned {
        "monitor_capture" => VIDEO | CUSTOM_DRAW | DO_NOT_DUPLICATE | SRGB,
        "game_capture" => VIDEO | AUDIO | CUSTOM_DRAW | DO_NOT_DUPLICATE | SRGB,
        "window_capture" => VIDEO | AUDIO | CUSTOM_DRAW | SRGB,
        "wasapi_input_capture" => AUDIO | DO_NOT_DUPLICATE,
        "wasapi_output_capture" | "wasapi_process_output_capture" => AUDIO | DO_NOT_DUPLICATE | DO_NOT_SELF_MONITOR,
        "dshow_input" => VIDEO | AUDIO | ASYNC | DO_NOT_DUPLICATE,
        "color_source" | "color_source_v2" => VIDEO | CUSTOM_DRAW | CAP_OBSOLETE,
        "color_source_v3" => VIDEO | CUSTOM_DRAW | SRGB,
        "image_source" => VIDEO | SRGB,
        "slideshow" => VIDEO | CUSTOM_DRAW | COMPOSITE | CONTROLLABLE_MEDIA | CAP_OBSOLETE,
        "slideshow_v2" => VIDEO | CUSTOM_DRAW | COMPOSITE | CONTROLLABLE_MEDIA,
        "ffmpeg_source" | "vlc_source" => VIDEO | ASYNC | AUDIO | DO_NOT_DUPLICATE | CONTROLLABLE_MEDIA,
        "text_gdiplus" | "text_gdiplus_v2" => VIDEO | CUSTOM_DRAW | CAP_OBSOLETE | SRGB,
        "text_gdiplus_v3" => VIDEO | CUSTOM_DRAW | SRGB,
        "text_ft2_source" => VIDEO | CAP_OBSOLETE | CUSTOM_DRAW,
        "text_ft2_source_v2" => VIDEO | DEPRECATED | CUSTOM_DRAW,
        "browser_source" => VIDEO | AUDIO | CUSTOM_DRAW | INTERACTION | DO_NOT_DUPLICATE | SRGB,
        crate::source_clone::ID => VIDEO | CUSTOM_DRAW | AUDIO,
        crate::gradient_source::ID => VIDEO,
        crate::replay_source::ID => VIDEO | ASYNC | AUDIO | DO_NOT_DUPLICATE | CONTROLLABLE_MEDIA,
        crate::downstream_keyer::OUTPUT_ID => VIDEO | CUSTOM_DRAW,
        id if crate::stroke_glow::source(id).is_some() => VIDEO | CUSTOM_DRAW | SRGB,
        _ => 0,
    }
}

const FLAG_AUDIO: u32 = 1 << 1;
const FLAG_ASYNC: u32 = 1 << 2;

fn data_json(d: &Data) -> Value {
    serde_json::from_str(&d.to_json()).unwrap_or_else(|_| json!({}))
}

fn data_json_defaults(d: &Data) -> Value {
    serde_json::from_str(&d.to_json_with_defaults()).unwrap_or_else(|_| json!({}))
}

fn json_data(v: &Map<String, Value>) -> Data {
    Data::from_json(&Value::Object(v.clone()).to_string()).unwrap_or_default()
}

/// `obs_mul_to_db`, en `float`.
fn mul_to_db(mul: f32) -> f32 {
    if mul == 0.0 { f32::NEG_INFINITY } else { 20.0 * mul.log10() }
}

/// `obs_db_to_mul`, en `float`.
fn db_to_mul(db: f32) -> f32 {
    if db == f32::NEG_INFINITY { 0.0 } else { 10f32.powf(db / 20.0) }
}

fn deinterlace_mode_name(m: DeinterlaceMode) -> &'static str {
    match m {
        DeinterlaceMode::Disable => "OBS_DEINTERLACE_MODE_DISABLE",
        DeinterlaceMode::Discard => "OBS_DEINTERLACE_MODE_DISCARD",
        DeinterlaceMode::Retro => "OBS_DEINTERLACE_MODE_RETRO",
        DeinterlaceMode::Blend => "OBS_DEINTERLACE_MODE_BLEND",
        DeinterlaceMode::Blend2x => "OBS_DEINTERLACE_MODE_BLEND_2X",
        DeinterlaceMode::Linear => "OBS_DEINTERLACE_MODE_LINEAR",
        DeinterlaceMode::Linear2x => "OBS_DEINTERLACE_MODE_LINEAR_2X",
        DeinterlaceMode::Yadif => "OBS_DEINTERLACE_MODE_YADIF",
        DeinterlaceMode::Yadif2x => "OBS_DEINTERLACE_MODE_YADIF_2X",
    }
}

const DEINTERLACE_MODES: [DeinterlaceMode; 9] = [
    DeinterlaceMode::Disable,
    DeinterlaceMode::Discard,
    DeinterlaceMode::Retro,
    DeinterlaceMode::Blend,
    DeinterlaceMode::Blend2x,
    DeinterlaceMode::Linear,
    DeinterlaceMode::Linear2x,
    DeinterlaceMode::Yadif,
    DeinterlaceMode::Yadif2x,
];

fn field_order_name(o: DeinterlaceFieldOrder) -> &'static str {
    match o {
        DeinterlaceFieldOrder::Top => "OBS_DEINTERLACE_FIELD_ORDER_TOP",
        DeinterlaceFieldOrder::Bottom => "OBS_DEINTERLACE_FIELD_ORDER_BOTTOM",
    }
}

fn bounds_name(b: BoundsType) -> &'static str {
    match b {
        BoundsType::None => "OBS_BOUNDS_NONE",
        BoundsType::Stretch => "OBS_BOUNDS_STRETCH",
        BoundsType::ScaleInner => "OBS_BOUNDS_SCALE_INNER",
        BoundsType::ScaleOuter => "OBS_BOUNDS_SCALE_OUTER",
        BoundsType::ScaleToWidth => "OBS_BOUNDS_SCALE_TO_WIDTH",
        BoundsType::ScaleToHeight => "OBS_BOUNDS_SCALE_TO_HEIGHT",
        BoundsType::MaxOnly => "OBS_BOUNDS_MAX_ONLY",
    }
}

const BOUNDS: [BoundsType; 7] = [
    BoundsType::None,
    BoundsType::Stretch,
    BoundsType::ScaleInner,
    BoundsType::ScaleOuter,
    BoundsType::ScaleToWidth,
    BoundsType::ScaleToHeight,
    BoundsType::MaxOnly,
];

fn blend_name(b: BlendType) -> String {
    format!("OBS_BLEND_{}", b.as_str().to_ascii_uppercase())
}

const BLENDS: [BlendType; 7] = [
    BlendType::Normal,
    BlendType::Additive,
    BlendType::Subtract,
    BlendType::Screen,
    BlendType::Multiply,
    BlendType::Lighten,
    BlendType::Darken,
];

/// Type d'une source trouvée (`obs_source_get_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Input,
    Scene,
    Filter,
}

#[derive(Clone, Debug)]
struct Src {
    s: Source,
    ty: Ty,
    group: bool,
}

/// `ObsWebSocketSceneFilter`
#[derive(Clone, Copy, PartialEq, Eq)]
enum SceneFilter {
    SceneOnly,
    GroupOnly,
    SceneOrGroup,
}

/// `DurationToTimecode`
fn timecode(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms / 60_000) % 60;
    let s = (ms / 1000) % 60;
    format!("{h:02}:{m:02}:{s:02}.{:03}", ms % 1000)
}

// ------------------------------------------------------------ lecture

impl App {
    /// Toutes les sources de la collection : périphériques globaux, sources
    /// et scènes, groupes, puis filtres.
    fn ws_sources(&self) -> Vec<Src> {
        let Some(d) = &self.doc else { return Vec::new() };
        let mut v = Vec::new();
        for key in crate::model::GLOBAL_AUDIO {
            if let Some(o) = d.coll.data.get_obj(key) {
                v.push(Src { s: Source::from_data(o), ty: Ty::Input, group: false });
            }
        }
        for s in d.coll.sources() {
            let ty = if s.is_scene() { Ty::Scene } else { Ty::Input };
            v.push(Src { s, ty, group: false });
        }
        for g in d.coll.groups() {
            v.push(Src { s: g, ty: Ty::Scene, group: true });
        }
        let filters: Vec<Src> = v
            .iter()
            .flat_map(|p| p.s.filters.iter().map(|f| Src { s: f.clone(), ty: Ty::Filter, group: false }))
            .collect();
        v.extend(filters);
        v
    }

    /// Scène (ou groupe) et ses éléments.
    fn ws_scene_data(&self, uuid: &str) -> Option<(Source, Scene)> {
        let d = self.doc.as_ref()?;
        d.coll.scenes_at(d.base()).into_iter().find(|(s, _)| s.uuid == uuid)
    }

    fn ws_base(&self) -> obs_scene::Canvas {
        self.doc.as_ref().map(|d| d.base()).unwrap_or_default()
    }

    /// `AcquireSource`
    fn ws_source(&self, req: &Request, canvas_key: &str, name_key: &str, uuid_key: &str) -> R<Src> {
        let all = self.ws_sources();
        if let Ok(uuid) = req.string(uuid_key) {
            return all.into_iter().find(|s| s.s.uuid == uuid).ok_or_else(|| {
                Reply::err(status::RESOURCE_NOT_FOUND, format!("No source was found by the UUID of `{uuid}`."))
            });
        }
        if let Ok(name) = req.string(name_key) {
            if let Ok(c) = req.string(canvas_key)
                && c != MAIN_CANVAS_UUID
            {
                return Err(Reply::err(
                    status::RESOURCE_NOT_FOUND,
                    format!("No canvas was found by the UUID of `{c}`."),
                ));
            }
            return all.into_iter().find(|s| s.ty != Ty::Filter && s.s.name == name).ok_or_else(|| {
                Reply::err(
                    status::RESOURCE_NOT_FOUND,
                    format!("No source was found by the name of `{name}` within the canvas `{MAIN_CANVAS_NAME}`."),
                )
            });
        }
        Err(Reply::err(
            status::MISSING_REQUEST_FIELD,
            format!(
                "Your request must contain at least one of the following fields: `{name_key}` with optional `{canvas_key}` or `{uuid_key}`."
            ),
        ))
    }

    /// `AcquireScene`
    fn ws_scene(&self, req: &Request, filter: SceneFilter) -> R<Src> {
        let s = self.ws_source(req, "canvasUuid", "sceneName", "sceneUuid")?;
        if s.ty != Ty::Scene {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The specified source is not a scene."));
        }
        if filter == SceneFilter::SceneOnly && s.group {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The specified source is not a scene. (Is group)"));
        }
        if filter == SceneFilter::GroupOnly && !s.group {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The specified source is not a group. (Is scene)"));
        }
        Ok(s)
    }

    /// `AcquireInput`
    fn ws_input(&self, req: &Request) -> R<Src> {
        let s = self.ws_source(req, "canvasUuid", "inputName", "inputUuid")?;
        if s.ty != Ty::Input {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The specified source is not an input."));
        }
        Ok(s)
    }

    /// Entrée qui produit du son (`OBS_SOURCE_AUDIO`).
    fn ws_audio_input(&self, req: &Request) -> R<Src> {
        let s = self.ws_input(req)?;
        Self::ws_has_audio(&s)?;
        Ok(s)
    }

    fn ws_has_audio(s: &Src) -> R<()> {
        if output_flags(&s.s.versioned_id) & FLAG_AUDIO == 0 {
            return Err(Reply::err(status::INVALID_RESOURCE_STATE, "The specified input does not support audio."));
        }
        Ok(())
    }

    fn ws_async_input(&self, req: &Request) -> R<Src> {
        let s = self.ws_input(req)?;
        Self::ws_is_async(&s)?;
        Ok(s)
    }

    fn ws_is_async(s: &Src) -> R<()> {
        if output_flags(&s.s.versioned_id) & FLAG_ASYNC == 0 {
            return Err(Reply::err(status::INVALID_RESOURCE_STATE, "The specified input is not async."));
        }
        Ok(())
    }

    /// `AcquireSceneItem` : scène, élément et la scène lue.
    fn ws_item(&self, req: &Request, filter: SceneFilter) -> R<(Src, SceneItem, Scene)> {
        let scene = self.ws_scene(req, filter)?;
        let id = req.number("sceneItemId", 0.0, f64::INFINITY)? as i64;
        let (_, sc) = self
            .ws_scene_data(&scene.s.uuid)
            .ok_or_else(|| Reply::err(status::RESOURCE_NOT_FOUND, "No scene was found."))?;
        let Some(item) = sc.items.iter().find(|i| i.id == id).cloned() else {
            return Err(Reply::err(
                status::RESOURCE_NOT_FOUND,
                format!("No scene items were found in scene `{}` with the ID `{id}`.", scene.s.name),
            ));
        };
        Ok((scene, item, sc))
    }

    /// `AcquireFilter` : source, filtre.
    fn ws_filter(&self, req: &Request) -> R<(Src, Source)> {
        let src = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        let name = req.string("filterName")?;
        let Some(f) = src.s.filters.iter().find(|f| f.name == name).cloned() else {
            return Err(Reply::err(
                status::RESOURCE_NOT_FOUND,
                format!("No filter was found in the source `{}` with the name `{name}`.", src.s.name),
            ));
        };
        Ok((src, f))
    }

    fn ws_name_taken(&self, name: &str) -> bool {
        self.ws_sources().iter().any(|s| s.ty != Ty::Filter && s.s.name == name)
    }

    /// Ordre des scènes de la liste d'OBS (haut en premier).
    fn ws_scene_order(&self) -> Vec<Src> {
        let all = self.ws_sources();
        let order = self.doc.as_ref().map(|d| d.coll.scene_order()).unwrap_or_default();
        let mut out: Vec<Src> = order
            .iter()
            .filter_map(|n| all.iter().find(|s| s.ty == Ty::Scene && !s.group && &s.s.name == n))
            .cloned()
            .collect();
        for s in &all {
            if s.ty == Ty::Scene && !s.group && !out.iter().any(|o| o.s.uuid == s.s.uuid) {
                out.push(s.clone());
            }
        }
        out
    }

    /// `ArrayHelper::GetSceneList`
    fn ws_scene_list(&self) -> Value {
        let order = self.ws_scene_order();
        let n = order.len();
        let mut v: Vec<Value> = order
            .iter()
            .enumerate()
            .map(|(i, s)| json!({"sceneName": s.s.name, "sceneUuid": s.s.uuid, "sceneIndex": n - i - 1}))
            .collect();
        v.reverse();
        Value::Array(v)
    }

    fn ws_uuid_of_scene(&self, name: &str) -> String {
        self.ws_sources()
            .into_iter()
            .find(|s| s.ty == Ty::Scene && s.s.name == name)
            .map(|s| s.s.uuid)
            .unwrap_or_default()
    }

    /// `ObjectHelper::GetSceneItemTransform`
    fn ws_transform(&self, item: &SceneItem, scene: &Scene) -> Value {
        let canvas = scene.canvas(self.ws_base());
        let (sw, sh) = self.ws_source_size(&item.source_uuid);
        let pos = item.absolute_pos(canvas);
        let scale = item.canvas_scale(canvas);
        let bounds = item.absolute_bounds(canvas);
        json!({
            "sourceWidth": sw,
            "sourceHeight": sh,
            "positionX": pos.x,
            "positionY": pos.y,
            "rotation": item.rot,
            "scaleX": scale.x,
            "scaleY": scale.y,
            "width": scale.x * sw,
            "height": scale.y * sh,
            "alignment": item.align.0,
            "boundsType": bounds_name(item.bounds_type),
            "boundsAlignment": item.bounds_align.0,
            "boundsWidth": bounds.x,
            "boundsHeight": bounds.y,
            "cropLeft": item.crop.left as i32,
            "cropRight": item.crop.right as i32,
            "cropTop": item.crop.top as i32,
            "cropBottom": item.crop.bottom as i32,
            "cropToBounds": item.crop_to_bounds,
        })
    }

    /// `obs_source_get_width/height` : taille relevée par l'aperçu, celle
    /// de la scène pour une scène imbriquée.
    fn ws_source_size(&self, uuid: &str) -> (f32, f32) {
        if let Some(&(w, h)) = self.sizes.get(uuid) {
            return (w as f32, h as f32);
        }
        if let Some((s, sc)) = self.ws_scene_data(uuid)
            && s.is_scene()
        {
            let c = sc.canvas(self.ws_base());
            return (c.width as f32, c.height as f32);
        }
        (0.0, 0.0)
    }

    /// `ArrayHelper::GetSceneItemList`
    fn ws_item_list(&self, scene: &Scene) -> Value {
        let all = self.ws_sources();
        Value::Array(
            scene
                .items
                .iter()
                .enumerate()
                .map(|(i, it)| {
                    let src = all.iter().find(|s| s.s.uuid == it.source_uuid);
                    let ty = src.map_or(Ty::Input, |s| s.ty);
                    json!({
                        "sceneItemId": it.id,
                        "sceneItemIndex": i,
                        "sceneItemEnabled": it.visible,
                        "sceneItemLocked": it.locked,
                        "sceneItemTransform": self.ws_transform(it, scene),
                        "sceneItemBlendMode": blend_name(it.blend_type),
                        "sourceName": src.map_or(it.name.as_str(), |s| s.s.name.as_str()),
                        "sourceUuid": it.source_uuid,
                        "sourceType": if ty == Ty::Scene { "OBS_SOURCE_TYPE_SCENE" } else { "OBS_SOURCE_TYPE_INPUT" },
                        "inputKind": if ty == Ty::Input { src.map(|s| Value::from(s.s.versioned_id.clone())).unwrap_or(Value::Null) } else { Value::Null },
                        "isGroup": if ty == Ty::Scene { Value::from(src.is_some_and(|s| s.group)) } else { Value::Null },
                    })
                })
                .collect(),
        )
    }

    /// Transitions de la liste d'OBS : Fondu, Coupure, puis celles de la
    /// collection (nom, UUID, type, fixe, configurable, réglages).
    pub(crate) fn ws_transitions(&mut self) -> Vec<(String, String, String, bool, bool, Data)> {
        if self.ws_builtin_uuids.is_none() {
            self.ws_builtin_uuids = Some([uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string()]);
        }
        let [fade, cut] = self.ws_builtin_uuids.clone().unwrap_or_default();
        let mut v = vec![
            ("Fondu".to_owned(), fade, "fade_transition".to_owned(), false, false, Data::new()),
            ("Coupure".to_owned(), cut, "cut_transition".to_owned(), true, false, Data::new()),
        ];
        if let Some(d) = &self.doc {
            for t in d.coll.data.get_array("transitions").into_iter().flatten() {
                let name = t.get_string("name").to_owned();
                if name.is_empty() || v.iter().any(|x| x.0 == name) {
                    continue;
                }
                let id = t.get_string("id").to_owned();
                let uuid = t.get_string("uuid").to_owned();
                let settings = t.get_obj("settings").cloned().unwrap_or_default();
                let conf = crate::props_transitions::configurable(&id);
                v.push((name, uuid, id, false, conf, settings));
            }
        }
        v
    }

    pub(crate) fn ws_current_transition(&self) -> (String, i64) {
        match &self.doc {
            Some(d) => {
                let n = d.coll.current_transition();
                let ms = d.coll.transition_duration();
                (if n.is_empty() { "Fondu".to_owned() } else { n.to_owned() }, if ms > 0 { ms } else { 300 })
            }
            None => ("Fondu".to_owned(), 300),
        }
    }

    fn ws_collection_name(&self) -> String {
        self.collections
            .iter()
            .find(|(_, p)| Some(p) == self.collection.as_ref())
            .map(|(n, _)| n.clone())
            .unwrap_or_default()
    }

    fn ws_profile_name(&self) -> String {
        self.profiles
            .iter()
            .find(|e| {
                e.path.file_name().is_some_and(|f| Some(f.to_string_lossy().as_ref()) == self.profile_dir.as_deref())
            })
            .map(|e| e.name.clone())
            .unwrap_or_default()
    }

    fn ws_persistent_path(&self, realm: &str) -> R<std::path::PathBuf> {
        let dir = self.dir.clone().ok_or_else(|| Reply::code(status::REQUEST_PROCESSING_FAILED))?;
        match realm {
            "OBS_WEBSOCKET_DATA_REALM_GLOBAL" => Ok(ws::global_data_path(&dir)),
            "OBS_WEBSOCKET_DATA_REALM_PROFILE" => Ok(dir
                .join("basic/profiles")
                .join(self.profile_dir.clone().unwrap_or_default())
                .join("obsWebSocketPersistentData.json")),
            _ => Err(Reply::err(status::RESOURCE_NOT_FOUND, "You have specified an invalid persistent data realm.")),
        }
    }
}

// ------------------------------------------------------------ requêtes

impl App {
    /// `GetStreamStatus` : durée tirée des images envoyées
    /// (`GetOutputDuration`).
    fn ws_stream_status(&self) -> Reply {
        use std::sync::atomic::Ordering::Relaxed;
        let s = self.stream_ui.stream.as_ref();
        let frames = s.map_or(0, |s| s.stats.frames.load(Relaxed));
        let ms = s.map_or(0, |s| {
            let (n, d) = s.plan.canvas.fps;
            frames * 1000 * u64::from(d) / u64::from(n.max(1))
        });
        let congestion = s.map_or(0.0, |s| *s.stats.congestion.lock().unwrap_or_else(|e| e.into_inner()));
        let reconnecting = s.is_some_and(|s| {
            matches!(
                s.stats.state(),
                Some(crate::streaming::State::Reconnecting { .. } | crate::streaming::State::Retrying { .. })
            )
        });
        Reply::data(json!({
            "outputActive": s.is_some(),
            "outputReconnecting": reconnecting,
            "outputTimecode": timecode(ms),
            "outputDuration": ms,
            "outputCongestion": if congestion.is_nan() { 0.0 } else { congestion },
            "outputBytes": s.map_or(0, |s| s.stats.bytes.load(Relaxed)),
            "outputSkippedFrames": s.map_or(0, |s| s.stats.dropped.load(Relaxed)),
            "outputTotalFrames": frames,
        }))
    }

    /// Requêtes du tampon de relecture (`RequestHandler_Outputs.cpp`).
    /// Requêtes de la caméra virtuelle (`RequestHandler_Outputs.cpp`).
    fn ws_vcam(&mut self, kind: &str) -> R<Reply> {
        if !self.vcam_enabled() {
            return Err(Reply::err(status::INVALID_RESOURCE_STATE, "VirtualCam is not available."));
        }
        let active = self.vcam_active();
        match kind {
            "GetVirtualCamStatus" => Ok(Reply::data(json!({"outputActive": active}))),
            "ToggleVirtualCam" => {
                if active {
                    self.stop_vcam()
                } else {
                    self.start_vcam()
                }
                Ok(Reply::data(json!({"outputActive": !active})))
            }
            "StartVirtualCam" if active => Err(Reply::code(status::OUTPUT_RUNNING)),
            "StartVirtualCam" => {
                self.start_vcam();
                Ok(Reply::ok())
            }
            _ if !active => Err(Reply::code(status::OUTPUT_NOT_RUNNING)),
            _ => {
                self.stop_vcam();
                Ok(Reply::ok())
            }
        }
    }

    fn ws_replay(&mut self, kind: &str) -> R<Reply> {
        if !self.replay_available() && !self.replay_active() {
            return Err(Reply::err(status::INVALID_RESOURCE_STATE, "Replay buffer is not available."));
        }
        let active = self.replay_active();
        match kind {
            "GetReplayBufferStatus" => Ok(Reply::data(json!({"outputActive": active}))),
            "ToggleReplayBuffer" => {
                if active {
                    self.stop_replay()
                } else {
                    self.start_replay()
                }
                Ok(Reply::data(json!({"outputActive": !active})))
            }
            "StartReplayBuffer" if active => Err(Reply::code(status::OUTPUT_RUNNING)),
            "StartReplayBuffer" => {
                self.start_replay();
                Ok(Reply::ok())
            }
            _ if !active => Err(Reply::code(status::OUTPUT_NOT_RUNNING)),
            "StopReplayBuffer" => {
                self.stop_replay();
                Ok(Reply::ok())
            }
            "SaveReplayBuffer" => {
                self.save_replay();
                Ok(Reply::ok())
            }
            _ => Ok(Reply::data(json!({"savedReplayPath": self.replay_ui.last.clone().unwrap_or_default()}))),
        }
    }

    /// `GetRecordStatus`.
    fn ws_record_status(&self) -> Reply {
        use std::sync::atomic::Ordering::Relaxed;
        let r = self.rec_ui.rec.as_ref();
        let ms = r.map_or(0, |r| {
            let (n, d) = r.plan.canvas.fps;
            r.stats.frames.load(Relaxed) * 1000 * u64::from(d) / u64::from(n.max(1))
        });
        Reply::data(json!({
            "outputActive": r.is_some(),
            "outputPaused": r.is_some_and(crate::outputs::Recording::is_paused),
            "outputTimecode": timecode(ms),
            "outputDuration": ms,
            "outputBytes": self.rec_ui.total_bytes(),
        }))
    }

    /// `RequestHandler::ProcessRequest`
    pub(crate) fn ws_handle(&mut self, req: &Request, session: &Session) -> Reply {
        if let Some(r) = ws::precheck(req) {
            return r;
        }
        let r = match req.kind.as_str() {
            "GetVersion" => Ok(self.ws_get_version()),
            "GetStats" => Ok(self.ws_get_stats(session)),
            "BroadcastCustomEvent" => self.ws_custom_event(req),
            "CallVendorRequest" => self.ws_vendor_request(req),
            "Sleep" => Ok(ws::sleep_request(req)),
            "GetPersistentData" => self.ws_get_persistent(req),
            "SetPersistentData" => self.ws_set_persistent(req),
            "GetSceneCollectionList" => Ok(Reply::data(json!({
                "currentSceneCollectionName": self.ws_collection_name(),
                "sceneCollections": self.collections.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
            }))),
            "SetCurrentSceneCollection" => self.ws_set_collection(req),
            "CreateSceneCollection" => self.ws_create_collection(req),
            "GetProfileList" => Ok(Reply::data(json!({
                "currentProfileName": self.ws_profile_name(),
                "profiles": self.profiles.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
            }))),
            "SetCurrentProfile" => self.ws_set_profile(req),
            "CreateProfile" => self.ws_create_profile(req),
            "RemoveProfile" => self.ws_remove_profile(req),
            "GetVideoSettings" => Ok(self.ws_video_settings()),
            "GetRecordDirectory" => Ok(Reply::data(json!({
                "recordDirectory": self.profile.as_ref().and_then(|p| p.rec_path.as_ref()).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default(),
            }))),
            "GetSourceActive" => self.ws_source_active(req),
            "GetSceneList" => self.ws_get_scene_list(req),
            "GetGroupList" => self.ws_get_group_list(req),
            "GetCurrentProgramScene" => Ok(self.ws_current_scene(true)),
            "SetCurrentProgramScene" => self.ws_set_program(req),
            "GetCurrentPreviewScene" => {
                if self.studio {
                    Ok(self.ws_current_scene(false))
                } else {
                    Err(Reply::code(status::STUDIO_MODE_NOT_ACTIVE))
                }
            }
            "SetCurrentPreviewScene" => self.ws_set_preview(req),
            "CreateScene" => self.ws_create_scene(req),
            "RemoveScene" => self.ws_remove_scene(req),
            "SetSceneName" => self.ws_set_scene_name(req),
            "GetSceneSceneTransitionOverride" => self.ws_get_override(req),
            "SetSceneSceneTransitionOverride" => self.ws_set_override(req),
            "GetInputList" => self.ws_input_list(req),
            "GetInputKindList" => self.ws_input_kinds(req),
            "GetSpecialInputs" => Ok(self.ws_special_inputs()),
            "CreateInput" => self.ws_create_input(req),
            "RemoveInput" => self.ws_remove_input(req),
            "SetInputName" => self.ws_set_input_name(req),
            "GetInputDefaultSettings" => self.ws_input_defaults(req),
            "GetInputSettings" => self.ws_input(req).map(|s| {
                Reply::data(json!({"inputSettings": data_json(&s.s.settings), "inputKind": s.s.versioned_id}))
            }),
            "SetInputSettings" => self.ws_set_input_settings(req),
            "GetInputMute" => self.ws_audio_input(req).map(|s| Reply::data(json!({"inputMuted": s.s.muted}))),
            "SetInputMute" => self.ws_set_mute(req, false),
            "ToggleInputMute" => self.ws_set_mute(req, true),
            "GetInputVolume" => self.ws_audio_input(req).map(|s| {
                let mut db = mul_to_db(s.s.volume);
                if db == f32::NEG_INFINITY {
                    db = -100.0;
                }
                Reply::data(json!({"inputVolumeMul": s.s.volume, "inputVolumeDb": db}))
            }),
            "SetInputVolume" => self.ws_set_volume(req),
            "GetInputAudioBalance" => {
                self.ws_audio_input(req).map(|s| Reply::data(json!({"inputAudioBalance": s.s.balance})))
            }
            "SetInputAudioBalance" => self.ws_set_balance(req),
            "GetInputAudioSyncOffset" => {
                self.ws_audio_input(req).map(|s| Reply::data(json!({"inputAudioSyncOffset": s.s.sync / 1_000_000})))
            }
            "SetInputAudioSyncOffset" => self.ws_set_sync(req),
            "GetInputAudioMonitorType" => self.ws_audio_input(req).map(|s| {
                Reply::data(json!({"monitorType": if s.s.monitoring_enabled {
                    "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT"
                } else {
                    "OBS_MONITORING_TYPE_NONE"
                }}))
            }),
            "SetInputAudioMonitorType" => self.ws_set_monitor(req),
            "GetInputAudioTracks" => self.ws_audio_input(req).map(|s| {
                let mut t = Map::new();
                for i in 0..MAX_AUDIO_MIXES {
                    t.insert((i + 1).to_string(), ((s.s.mixers >> i) & 1 == 1).into());
                }
                Reply::data(json!({"inputAudioTracks": t}))
            }),
            "SetInputAudioTracks" => self.ws_set_tracks(req),
            "GetInputDeinterlaceMode" => self
                .ws_async_input(req)
                .map(|s| Reply::data(json!({"inputDeinterlaceMode": deinterlace_mode_name(s.s.deinterlace_mode)}))),
            "SetInputDeinterlaceMode" => self.ws_set_deinterlace(req),
            "GetInputDeinterlaceFieldOrder" => self.ws_async_input(req).map(|s| {
                Reply::data(json!({"inputDeinterlaceFieldOrder": field_order_name(s.s.deinterlace_field_order)}))
            }),
            "SetInputDeinterlaceFieldOrder" => self.ws_set_field_order(req),
            "GetTransitionKindList" => Ok(Reply::data(json!({"transitionKinds": [
                "cut_transition", "fade_transition", "swipe_transition", "slide_transition",
                "obs_stinger_transition", "fade_to_color_transition", "wipe_transition",
                crate::shader_filter::TRANSITION_ID, crate::move_transition::ID,
            ]}))),
            "GetSceneTransitionList" => Ok(self.ws_transition_list()),
            "GetCurrentSceneTransition" => Ok(self.ws_get_transition()),
            "SetCurrentSceneTransition" => self.ws_set_transition(req),
            "SetCurrentSceneTransitionDuration" => self.ws_set_duration(req),
            "SetCurrentSceneTransitionSettings" => self.ws_set_transition_settings(req),
            "TriggerStudioModeTransition" => {
                if self.studio {
                    self.transition();
                    Ok(Reply::ok())
                } else {
                    Err(Reply::code(status::STUDIO_MODE_NOT_ACTIVE))
                }
            }
            "GetSourceFilterKindList" => Ok(Reply::data(json!({
                "sourceFilterKinds": crate::props_filters::registered().map(|t| t.versioned).collect::<Vec<_>>(),
            }))),
            "GetSourceFilterList" => self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid").map(|s| {
                let list: Vec<Value> =
                    s.s.filters
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            json!({
                                "filterEnabled": f.enabled,
                                "filterIndex": i,
                                "filterKind": f.versioned_id,
                                "filterName": f.name,
                                "filterSettings": data_json(&f.settings),
                            })
                        })
                        .collect();
                Reply::data(json!({"filters": list}))
            }),
            "GetSourceFilterDefaultSettings" => self.ws_filter_defaults(req),
            "CreateSourceFilter" => self.ws_create_filter(req),
            "RemoveSourceFilter" => self.ws_remove_filter(req),
            "SetSourceFilterName" => self.ws_rename_filter(req),
            "GetSourceFilter" => self.ws_filter(req).map(|(src, f)| {
                let index = src.s.filters.iter().position(|x| x.uuid == f.uuid).unwrap_or(0);
                Reply::data(json!({
                    "filterEnabled": f.enabled,
                    "filterIndex": index,
                    "filterKind": f.versioned_id,
                    "filterSettings": data_json(&f.settings),
                }))
            }),
            "SetSourceFilterIndex" => self.ws_filter_index(req),
            "SetSourceFilterSettings" => self.ws_filter_settings(req),
            "SetSourceFilterEnabled" => self.ws_filter_enabled(req),
            "GetSceneItemList" => self
                .ws_scene(req, SceneFilter::SceneOnly)
                .and_then(|s| self.ws_scene_data(&s.s.uuid).ok_or_else(|| Reply::code(status::RESOURCE_NOT_FOUND)))
                .map(|(_, sc)| Reply::data(json!({"sceneItems": self.ws_item_list(&sc)}))),
            "GetGroupSceneItemList" => self
                .ws_scene(req, SceneFilter::GroupOnly)
                .and_then(|s| self.ws_scene_data(&s.s.uuid).ok_or_else(|| Reply::code(status::RESOURCE_NOT_FOUND)))
                .map(|(_, sc)| Reply::data(json!({"sceneItems": self.ws_item_list(&sc)}))),
            "GetSceneItemId" => self.ws_item_id(req),
            "GetSceneItemSource" => self.ws_item(req, SceneFilter::SceneOnly).map(|(_, it, _)| {
                let name = self.ws_sources().into_iter().find(|s| s.s.uuid == it.source_uuid).map(|s| s.s.name);
                Reply::data(json!({"sourceName": name.unwrap_or(it.name), "sourceUuid": it.source_uuid}))
            }),
            "CreateSceneItem" => self.ws_create_item(req),
            "RemoveSceneItem" => self.ws_remove_item(req),
            "DuplicateSceneItem" => self.ws_duplicate_item(req),
            "GetSceneItemTransform" => self
                .ws_item(req, SceneFilter::SceneOrGroup)
                .map(|(_, it, sc)| Reply::data(json!({"sceneItemTransform": self.ws_transform(&it, &sc)}))),
            "SetSceneItemTransform" => self.ws_set_transform(req),
            "GetSceneItemEnabled" => self
                .ws_item(req, SceneFilter::SceneOrGroup)
                .map(|(_, it, _)| Reply::data(json!({"sceneItemEnabled": it.visible}))),
            "SetSceneItemEnabled" => self.ws_set_item_flag(req, true),
            "GetSceneItemLocked" => self
                .ws_item(req, SceneFilter::SceneOrGroup)
                .map(|(_, it, _)| Reply::data(json!({"sceneItemLocked": it.locked}))),
            "SetSceneItemLocked" => self.ws_set_item_flag(req, false),
            "GetSceneItemIndex" => self.ws_item(req, SceneFilter::SceneOrGroup).map(|(_, it, sc)| {
                Reply::data(json!({"sceneItemIndex": sc.items.iter().position(|i| i.id == it.id).unwrap_or(0)}))
            }),
            "SetSceneItemIndex" => self.ws_set_item_index(req),
            "GetSceneItemBlendMode" => self
                .ws_item(req, SceneFilter::SceneOrGroup)
                .map(|(_, it, _)| Reply::data(json!({"sceneItemBlendMode": blend_name(it.blend_type)}))),
            "SetSceneItemBlendMode" => self.ws_set_blend(req),
            "GetVirtualCamStatus" | "ToggleVirtualCam" | "StartVirtualCam" | "StopVirtualCam" => {
                self.ws_vcam(req.kind.as_str())
            }
            "GetMediaInputStatus" | "SetMediaInputCursor" | "OffsetMediaInputCursor" | "TriggerMediaInputAction" => {
                match self.ws_input(req) {
                    Ok(i) => self.ws_media(req, &i.s.uuid),
                    Err(e) => Err(e),
                }
            }
            "GetReplayBufferStatus"
            | "ToggleReplayBuffer"
            | "StartReplayBuffer"
            | "StopReplayBuffer"
            | "SaveReplayBuffer"
            | "GetLastReplayBufferReplay" => self.ws_replay(req.kind.as_str()),
            "GetStreamStatus" => Ok(self.ws_stream_status()),
            "ToggleStream" => {
                let on = !self.streaming_active();
                if on {
                    self.start_streaming()
                } else {
                    self.stop_streaming(false)
                }
                Ok(Reply::data(json!({"outputActive": on})))
            }
            "StartStream" => {
                if self.streaming_active() {
                    Err(Reply::code(status::OUTPUT_RUNNING))
                } else {
                    self.start_streaming();
                    Ok(Reply::ok())
                }
            }
            "StopStream" => {
                if !self.streaming_active() {
                    Err(Reply::code(status::OUTPUT_NOT_RUNNING))
                } else {
                    self.stop_streaming(false);
                    Ok(Reply::ok())
                }
            }
            "GetRecordStatus" => Ok(self.ws_record_status()),
            "ToggleRecord" => {
                let on = !self.recording_active();
                if on {
                    self.start_recording()
                } else {
                    self.stop_recording()
                }
                Ok(Reply::data(json!({"outputActive": on})))
            }
            "StartRecord" => {
                if self.recording_active() {
                    Err(Reply::code(status::OUTPUT_RUNNING))
                } else {
                    self.start_recording();
                    Ok(Reply::ok())
                }
            }
            "StopRecord" => {
                if !self.recording_active() {
                    Err(Reply::code(status::OUTPUT_NOT_RUNNING))
                } else {
                    self.stop_recording();
                    Ok(Reply::data(json!({"outputPath": self.rec_ui.last_file.clone().unwrap_or_default()})))
                }
            }
            "ToggleRecordPause" => {
                let paused = self.rec_ui.rec.as_ref().is_some_and(crate::outputs::Recording::is_paused);
                self.set_record_paused(!paused);
                Ok(Reply::data(json!({"outputPaused": !paused})))
            }
            "PauseRecord" => {
                if self.rec_ui.rec.as_ref().is_some_and(crate::outputs::Recording::is_paused) {
                    Err(Reply::code(status::OUTPUT_PAUSED))
                } else {
                    self.set_record_paused(true);
                    Ok(Reply::ok())
                }
            }
            "ResumeRecord" => {
                if !self.rec_ui.rec.as_ref().is_some_and(crate::outputs::Recording::is_paused) {
                    Err(Reply::code(status::OUTPUT_NOT_PAUSED))
                } else {
                    self.set_record_paused(false);
                    Ok(Reply::ok())
                }
            }
            "SplitRecordFile" => {
                if !self.recording_active() {
                    Err(Reply::code(status::OUTPUT_NOT_RUNNING))
                } else if self.rec_ui.rec.as_ref().is_none_or(|r| r.plan.split.is_none()) {
                    Err(Reply::err(
                        status::REQUEST_PROCESSING_FAILED,
                        "Verify that file splitting is enabled in the output settings.",
                    ))
                } else {
                    self.split_recording();
                    Ok(Reply::ok())
                }
            }
            "GetStudioModeEnabled" => Ok(Reply::data(json!({"studioModeEnabled": self.studio}))),
            "SetStudioModeEnabled" => req.boolean("studioModeEnabled").map(|on| {
                if on != self.studio {
                    self.set_studio(on);
                }
                Reply::ok()
            }),
            "OpenInputPropertiesDialog" => self.ws_input(req).map(|s| {
                self.open_properties(&s.s.uuid);
                Reply::ok()
            }),
            "OpenInputFiltersDialog" => self.ws_input(req).map(|s| {
                self.open_filters(&s.s.uuid);
                Reply::ok()
            }),
            "GetMonitorList" => Ok(Self::ws_monitors()),
            "OpenVideoMixProjector" => self.ws_open_mix_projector(req),
            "OpenSourceProjector" => self.ws_open_source_projector(req),
            _ => match self.ws_handle_more(req) {
                Some(r) => r,
                None => return ws::unknown_request(),
            },
        };
        r.unwrap_or_else(|e| e)
    }

    // -------------------------------------------------------- général

    fn ws_get_version(&self) -> Reply {
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        Reply::data(json!({
            "obsVersion": crate::doc::libobs_version(),
            "obsWebSocketVersion": ws::VERSION,
            "rpcVersion": ws::RPC_VERSION,
            "availableRequests": REQUESTS,
            "supportedImageFormats": more::IMAGE_FORMATS,
            "platform": std::env::consts::OS,
            "platformDescription": sysinfo::System::long_os_version().unwrap_or_default(),
        }))
    }

    /// `ObjectHelper::GetStats` : mesures de ce programme.
    fn ws_get_stats(&self, session: &Session) -> Reply {
        let m = &self.metrics;
        use std::sync::atomic::Ordering;
        // Images encodées par la diffusion, ou par l'enregistrement.
        let (total, skipped) = match (&self.stream_ui.stream, &self.rec_ui.rec) {
            (Some(s), _) => (s.stats.frames.load(Ordering::Relaxed), s.stats.dropped.load(Ordering::Relaxed)),
            (None, Some(r)) => (r.stats.frames.load(Ordering::Relaxed), r.stats.skipped.load(Ordering::Relaxed)),
            _ => (0, 0),
        };
        Reply::data(json!({
            "cpuUsage": f64::from(m.cpu.unwrap_or(0.0)),
            "memoryUsage": m.memory.map_or(0.0, |b| b as f64 / (1024.0 * 1024.0)),
            "availableDiskSpace": m.disk.as_ref().map_or(0.0, |d| d.free as f64 / (1024.0 * 1024.0)),
            "activeFps": f64::from(m.fps),
            "averageFrameRenderTime": f64::from(m.ui_ms),
            "renderSkippedFrames": 0,
            "renderTotalFrames": self.ws_frames,
            "outputSkippedFrames": skipped,
            "outputTotalFrames": total,
            "webSocketSessionIncomingMessages": session.incoming.load(Ordering::SeqCst),
            "webSocketSessionOutgoingMessages": session.outgoing.load(Ordering::SeqCst),
        }))
    }

    fn ws_custom_event(&mut self, req: &Request) -> R<Reply> {
        let data = req.object("eventData", false)?;
        let Some(s) = &self.ws else {
            return Err(Reply::err(status::REQUEST_PROCESSING_FAILED, "Unable to send event due to internal error."));
        };
        s.broadcast(sub::GENERAL, "CustomEvent", Some(Value::Object(data)));
        Ok(Reply::ok())
    }

    /// `CallVendorRequest` : obs-browser (`emit_event`) enregistre un
    /// vendeur quand son moteur est là (`obs_module_post_load`) ; Move
    /// enregistre « move », sans requête, pour les événements de « Move
    /// Action ».
    fn ws_vendor_request(&mut self, req: &Request) -> R<Reply> {
        let vendor = req.string("vendorName")?;
        let kind = req.string("requestType")?;
        let data = if req.contains("requestData") { req.opt_object("requestData", true)? } else { Map::new() };
        // Transition Table (`obs_module_post_load`) : `get_transition`,
        // `set_transition`, `get_table`.
        if vendor == crate::transition_table::MODULE {
            let d = Data::from_json(&Value::Object(data.clone()).to_string()).unwrap_or_default();
            let resp = match kind.as_str() {
                "get_transition" => {
                    let (t, ms) = self.transition_table_get(
                        d.get_string("canvas"),
                        d.get_string("from_scene"),
                        d.get_string("to_scene"),
                    );
                    json!({"transition": t, "duration": ms, "success": true})
                }
                // Appliqué au prochain changement de scène, comme le module.
                "set_transition" => match crate::transition_table::vendor_set(&mut self.ttable.stored.table, &d) {
                    Ok(()) => {
                        self.save_transition_table();
                        json!({"success": true})
                    }
                    Err(e) => json!({"error": e, "success": false}),
                },
                "get_table" => json!({
                    "success": true,
                    "transitions": crate::transition_table::table_json(&self.ttable.stored.table),
                }),
                _ => return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No request was found by that name.")),
            };
            return Ok(Reply::data(json!({"vendorName": vendor, "requestType": kind, "responseData": resp})));
        }
        // Downstream Keyer (`obs_module_post_load`).
        if vendor == crate::downstream_keyer::VENDOR {
            let d = Data::from_json(&Value::Object(data.clone()).to_string()).unwrap_or_default();
            let Some(r) = self.dsk_vendor(&kind, &d) else {
                return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No request was found by that name."));
            };
            let resp: Value = serde_json::from_str(&r.to_json()).unwrap_or_else(|_| json!({}));
            return Ok(Reply::data(json!({"vendorName": vendor, "requestType": kind, "responseData": resp})));
        }
        // Source Record (`obs_websocket_vendor_register_request`).
        if vendor == crate::source_record::VENDOR {
            let d = Data::from_json(&Value::Object(data.clone()).to_string()).unwrap_or_default();
            let Some(r) = self.source_record_vendor(&kind, &d) else {
                return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No request was found by that name."));
            };
            let resp: Value = serde_json::from_str(&r.to_json()).unwrap_or_else(|_| json!({}));
            return Ok(Reply::data(json!({"vendorName": vendor, "requestType": kind, "responseData": resp})));
        }
        let browser = vendor == "obs-browser" && crate::browser_source::init_config(self.dir.as_deref()).is_some();
        if !browser && vendor != "move" {
            return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No vendor was found by that name."));
        }
        if !browser || kind != "emit_event" {
            return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No request was found by that name."));
        }
        // `emit_event_request_cb` : `obs_data_get_json` de « event_data »,
        // « {} » sans lui.
        let name = data.get("event_name").and_then(Value::as_str).unwrap_or("");
        let event = match data.get("event_data") {
            Some(Value::Object(o)) => {
                Data::from_json(&Value::Object(o.clone()).to_string()).unwrap_or_default().to_json()
            }
            _ => "{}".to_owned(),
        };
        self.browser_event(name, &event);
        Ok(Reply::data(json!({"vendorName": vendor, "requestType": kind, "responseData": {}})))
    }

    // -------------------------------------------------------- configuration

    fn ws_get_persistent(&self, req: &Request) -> R<Reply> {
        let realm = req.string("realm")?;
        let slot = req.string("slotName")?;
        let path = self.ws_persistent_path(&realm)?;
        let value = ws::read_json(&path).and_then(|v| v.get(&slot).cloned()).unwrap_or(Value::Null);
        Ok(Reply::data(json!({"slotValue": value})))
    }

    fn ws_set_persistent(&self, req: &Request) -> R<Reply> {
        let realm = req.string("realm")?;
        let slot = req.string("slotName")?;
        req.basic("slotValue")?;
        let path = self.ws_persistent_path(&realm)?;
        let mut data = ws::read_json(&path).filter(Value::is_object).unwrap_or_else(|| json!({}));
        data[slot] = req.get("slotValue").clone();
        if !ws::write_json(&path, &data) {
            return Err(Reply::err(
                status::REQUEST_PROCESSING_FAILED,
                "Unable to write persistent data. No permissions?",
            ));
        }
        Ok(Reply::ok())
    }

    fn ws_set_collection(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("sceneCollectionName")?;
        let Some((_, path)) = self.collections.iter().find(|(n, _)| *n == name).cloned() else {
            return Err(Reply::code(status::RESOURCE_NOT_FOUND));
        };
        if self.ws_collection_name() != name {
            self.activate_collection(&crate::manage::Entry { name, path });
        }
        Ok(Reply::ok())
    }

    fn ws_create_collection(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("sceneCollectionName")?;
        if self.collections.iter().any(|(n, _)| *n == name) {
            return Err(Reply::code(status::RESOURCE_ALREADY_EXISTS));
        }
        let fail = || Reply::err(status::RESOURCE_CREATION_FAILED, "Failed to create the scene collection.");
        let Some(dir) = self.dir.clone().filter(|_| self.can_manage()) else { return Err(fail()) };
        let base = self.profile.as_ref().map_or((1920, 1080), |p| p.base);
        let path = crate::manage::new_collection(&dir, &name, base).map_err(|_| fail())?;
        self.activate_collection(&crate::manage::Entry { name, path });
        Ok(Reply::ok())
    }

    fn ws_set_profile(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("profileName")?;
        let Some(e) = self.profiles.iter().find(|e| e.name == name).cloned() else {
            return Err(Reply::code(status::RESOURCE_NOT_FOUND));
        };
        if self.ws_profile_name() != name {
            self.activate_profile(&e);
        }
        Ok(Reply::ok())
    }

    fn ws_create_profile(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("profileName")?;
        if self.profiles.iter().any(|e| e.name == name) {
            return Err(Reply::code(status::RESOURCE_ALREADY_EXISTS));
        }
        // `obs_frontend_create_profile` ne rend rien : un échec reste muet.
        if let Some(dir) = self.dir.clone().filter(|_| self.can_manage())
            && let Ok(path) = crate::manage::new_profile(&dir, &name)
        {
            self.activate_profile(&crate::manage::Entry { name, path });
        }
        Ok(Reply::ok())
    }

    fn ws_remove_profile(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("profileName")?;
        let Some(e) = self.profiles.iter().find(|e| e.name == name).cloned() else {
            return Err(Reply::code(status::RESOURCE_NOT_FOUND));
        };
        if self.profiles.len() < 2 {
            return Err(Reply::code(status::NOT_ENOUGH_RESOURCES));
        }
        if !self.can_manage() {
            return Ok(Reply::ok());
        }
        if self.ws_profile_name() == name {
            self.remove_current(crate::manage::Kind::Profile, &name);
        } else {
            if let Err(err) = std::fs::remove_dir_all(&e.path) {
                self.notify(format!("Suppression impossible : {err}"));
            }
            self.reload_lists();
        }
        Ok(Reply::ok())
    }

    fn ws_video_settings(&self) -> Reply {
        match &self.profile {
            Some(p) => Reply::data(json!({
                "fpsNumerator": p.fps_frac.0,
                "fpsDenominator": p.fps_frac.1,
                "baseWidth": p.base.0,
                "baseHeight": p.base.1,
                "outputWidth": p.output.0,
                "outputHeight": p.output.1,
            })),
            None => Reply::data(json!({
                "fpsNumerator": null, "fpsDenominator": null, "baseWidth": null,
                "baseHeight": null, "outputWidth": null, "outputHeight": null,
            })),
        }
    }

    /// `GetSourceActive` : montrée au programme (`obs_source_active`) ou
    /// dans l'aperçu (`obs_source_showing`).
    fn ws_source_active(&self, req: &Request) -> R<Reply> {
        let s = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        let shown_in = |scene: &str| -> bool {
            if scene.is_empty() {
                return false;
            }
            let Some(l) = self.loaded.as_ref().ok() else { return false };
            if l.scene(scene).is_some_and(|(sc, _)| sc.uuid == s.s.uuid) {
                return true;
            }
            l.sources_in_scene(scene).iter().any(|x| x.uuid == s.s.uuid)
        };
        let active = shown_in(&self.program);
        let showing = active || shown_in(&self.scene);
        Ok(Reply::data(json!({"videoActive": active, "videoShowing": showing})))
    }

    // -------------------------------------------------------- scènes

    fn ws_canvas(req: &Request) -> R<()> {
        if let Ok(c) = req.string("canvasUuid")
            && c != MAIN_CANVAS_UUID
        {
            return Err(Reply::err(status::RESOURCE_NOT_FOUND, format!("No canvas was found by the UUID of `{c}`.")));
        }
        Ok(())
    }

    fn ws_get_scene_list(&self, req: &Request) -> R<Reply> {
        Self::ws_canvas(req)?;
        let prog = self.ws_sources().into_iter().find(|s| s.ty == Ty::Scene && s.s.name == self.program);
        let prev = self.ws_sources().into_iter().find(|s| s.ty == Ty::Scene && s.s.name == self.scene);
        let pair = |s: Option<Src>| match s {
            Some(s) => (Value::from(s.s.name), Value::from(s.s.uuid)),
            None => (Value::Null, Value::Null),
        };
        let (pn, pu) = pair(prog);
        // Hors mode studio, OBS n'a pas de scène d'aperçu.
        let (vn, vu) = if self.studio { pair(prev) } else { (Value::Null, Value::Null) };
        Ok(Reply::data(json!({
            "currentProgramSceneName": pn,
            "currentProgramSceneUuid": pu,
            "currentPreviewSceneName": vn,
            "currentPreviewSceneUuid": vu,
            "scenes": self.ws_scene_list(),
        })))
    }

    fn ws_get_group_list(&self, req: &Request) -> R<Reply> {
        Self::ws_canvas(req)?;
        let groups: Vec<String> =
            self.ws_sources().into_iter().filter(|s| s.ty == Ty::Scene && s.group).map(|s| s.s.name).collect();
        Ok(Reply::data(json!({"groups": groups})))
    }

    fn ws_current_scene(&self, program: bool) -> Reply {
        let name = if program { &self.program } else { &self.scene };
        let uuid = self.ws_uuid_of_scene(name);
        let (a, b) = if program {
            ("currentProgramSceneName", "currentProgramSceneUuid")
        } else {
            ("currentPreviewSceneName", "currentPreviewSceneUuid")
        };
        Reply::data(json!({"sceneName": name, "sceneUuid": uuid, a: name, b: uuid}))
    }

    /// `obs_frontend_set_current_scene` : en mode studio, la scène passe au
    /// programme ; sinon elle devient la scène affichée.
    fn ws_set_program(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_scene(req, SceneFilter::SceneOnly)?;
        // Scène du canevas vertical : elle passe en sortie de celui-ci.
        let vertical = self.loaded.as_ref().is_ok_and(|l| l.canvas_of(&s.s.name).is_some());
        if self.studio && !vertical {
            self.program = s.s.name.clone();
            log::info!("User switched Program to scene '{}'", self.program);
            if let Some(d) = self.doc.as_mut() {
                d.set_current(&self.scene, &self.program);
            }
            self.rebuild_strips();
        } else {
            self.pick_scene(s.s.name);
        }
        Ok(Reply::ok())
    }

    fn ws_set_preview(&mut self, req: &Request) -> R<Reply> {
        if !self.studio {
            return Err(Reply::code(status::STUDIO_MODE_NOT_ACTIVE));
        }
        let s = self.ws_scene(req, SceneFilter::SceneOnly)?;
        self.pick_scene(s.s.name);
        Ok(Reply::ok())
    }

    fn ws_create_scene(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("sceneName")?;
        Self::ws_canvas(req)?;
        if self.ws_name_taken(&name) {
            return Err(Reply::err(status::RESOURCE_ALREADY_EXISTS, "A source already exists by that scene name."));
        }
        let Some(d) = self.doc.as_mut() else {
            return Err(Reply::err(status::RESOURCE_CREATION_FAILED, "Failed to create the scene."));
        };
        let created = d.add_scene(&name, None);
        self.refresh();
        Ok(Reply::data(json!({"sceneUuid": self.ws_uuid_of_scene(&created)})))
    }

    fn ws_remove_scene(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_scene(req, SceneFilter::SceneOrGroup)?;
        if self.ws_scene_order().len() < 2 && !s.group {
            return Err(Reply::err(
                status::NOT_ENOUGH_RESOURCES,
                "You cannot remove the last scene in the collection.",
            ));
        }
        if let Some(d) = self.doc.as_mut() {
            d.remove_scene(&s.s.name);
        }
        self.refresh();
        self.rebuild_strips();
        Ok(Reply::ok())
    }

    fn ws_set_scene_name(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_scene(req, SceneFilter::SceneOrGroup)?;
        let new = req.string("newSceneName")?;
        if self.ws_name_taken(&new) {
            return Err(Reply::err(status::RESOURCE_ALREADY_EXISTS, "A source already exists by that new scene name."));
        }
        self.ws_rename(&s.s.uuid, &s.s.name, &new);
        Ok(Reply::ok())
    }

    /// Renomme une source ; les scènes affichées suivent.
    fn ws_rename(&mut self, uuid: &str, old: &str, new: &str) {
        if let Some(d) = self.doc.as_mut()
            && d.rename(uuid, new).is_ok()
        {
            if self.scene == old {
                self.scene = new.to_owned();
            }
            if self.program == old {
                self.program = new.to_owned();
            }
        }
        self.refresh();
    }

    fn ws_get_override(&self, req: &Request) -> R<Reply> {
        let s = self.ws_scene(req, SceneFilter::SceneOrGroup)?;
        let p = &s.s.private_settings;
        let name = p.get_string("transition");
        Ok(Reply::data(json!({
            "transitionName": if name.is_empty() { Value::Null } else { name.into() },
            "transitionDuration": if p.has_user_value("transition_duration") { p.get_int("transition_duration").into() } else { Value::Null },
        })))
    }

    fn ws_set_override(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_scene(req, SceneFilter::SceneOrGroup)?;
        let has_name = req.data.get("transitionName").is_some();
        let has_duration = req.data.get("transitionDuration").is_some();
        if has_name && !req.get("transitionName").is_null() {
            let n = req.opt_string("transitionName", false)?;
            if !self.ws_transitions().iter().any(|t| t.0 == n) {
                return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No scene transition was found by that name."));
            }
        }
        if has_duration && !req.get("transitionDuration").is_null() {
            req.opt_number("transitionDuration", 50.0, 20000.0)?;
        }
        if !has_name && !has_duration {
            return Err(Reply::err(
                status::MISSING_REQUEST_FIELD,
                "Your request data must include either `transitionName` or `transitionDuration`.",
            ));
        }
        let name = req.get("transitionName").as_str().map(str::to_owned);
        let duration = req.get("transitionDuration").as_f64().map(|v| v as i64);
        if let Some(d) = self.doc.as_mut() {
            d.edit_source_quiet(&s.s.uuid, |src| {
                let p = &mut src.private_settings;
                if has_name {
                    match &name {
                        Some(n) => p.set_string("transition", n),
                        None => p.erase("transition"),
                    }
                }
                if has_duration {
                    match duration {
                        Some(ms) => p.set_int("transition_duration", ms),
                        None => p.erase("transition_duration"),
                    }
                }
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    // -------------------------------------------------------- entrées

    fn ws_input_list(&self, req: &Request) -> R<Reply> {
        let kind = if req.contains("inputKind") { req.opt_string("inputKind", false)? } else { String::new() };
        let list: Vec<Value> = self
            .ws_sources()
            .into_iter()
            .filter(|s| s.ty == Ty::Input && (kind.is_empty() || s.s.versioned_id == kind))
            .map(|s| {
                json!({
                    "inputName": s.s.name,
                    "inputUuid": s.s.uuid,
                    "inputKind": s.s.versioned_id,
                    "unversionedInputKind": s.s.id,
                    "inputKindCaps": output_flags(&s.s.versioned_id),
                })
            })
            .collect();
        Ok(Reply::data(json!({"inputs": list})))
    }

    fn ws_input_kinds(&self, req: &Request) -> R<Reply> {
        let unversioned = if req.contains("unversioned") { req.opt_bool("unversioned")? } else { false };
        let kinds: Vec<&str> = crate::doc::addable()
            .into_iter()
            .map(|(id, versioned, _)| if unversioned { id } else { versioned })
            .collect();
        Ok(Reply::data(json!({"inputKinds": kinds})))
    }

    fn ws_special_inputs(&self) -> Reply {
        let mut out = Map::new();
        let keys = ["desktop1", "desktop2", "mic1", "mic2", "mic3", "mic4"];
        for (k, global) in keys.iter().zip(crate::model::GLOBAL_AUDIO) {
            let name = self
                .doc
                .as_ref()
                .and_then(|d| d.coll.data.get_obj(global))
                .map(|o| Value::from(o.get_string("name").to_owned()))
                .unwrap_or(Value::Null);
            out.insert((*k).into(), name);
        }
        Reply::data(Value::Object(out))
    }

    fn ws_create_input(&mut self, req: &Request) -> R<Reply> {
        let scene = self.ws_scene(req, SceneFilter::SceneOnly)?;
        let name = req.string("inputName")?;
        let kind = req.string("inputKind")?;
        if self.ws_name_taken(&name) {
            return Err(Reply::err(status::RESOURCE_ALREADY_EXISTS, "A source already exists by that input name."));
        }
        let Some((id, _, _)) = crate::doc::addable().into_iter().find(|(_, v, _)| *v == kind) else {
            return Err(Reply::err(
                status::INVALID_INPUT_KIND,
                "Your specified input kind is not supported by OBS. Check that your specified kind is properly versioned and that any necessary plugins are loaded.",
            ));
        };
        let settings = if req.contains("inputSettings") { Some(req.opt_object("inputSettings", true)?) } else { None };
        let enabled = if req.contains("sceneItemEnabled") { req.opt_bool("sceneItemEnabled")? } else { true };
        let fail = || Reply::err(status::RESOURCE_CREATION_FAILED, "Creation of the input or scene item failed.");
        let d = self.doc.as_mut().ok_or_else(fail)?;
        let (uuid, item) = d.add_new_source(&scene.s.name, id, &name, true).ok_or_else(fail)?;
        if let Some(s) = &settings {
            let s = json_data(s);
            d.edit_source_quiet(&uuid, |src| src.settings.apply(&s));
        }
        if !enabled {
            d.set_visible_quiet(&scene.s.name, item, false);
        }
        self.refresh();
        self.rebuild_strips();
        Ok(Reply::data(json!({"inputUuid": uuid, "sceneItemId": item})))
    }

    fn ws_remove_input(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        if let Some(d) = self.doc.as_mut() {
            d.remove_source(&s.s.uuid);
        }
        self.refresh();
        self.rebuild_strips();
        Ok(Reply::ok())
    }

    fn ws_set_input_name(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let new = req.string("newInputName")?;
        if self.ws_name_taken(&new) {
            return Err(Reply::err(status::RESOURCE_ALREADY_EXISTS, "A source already exists by that new input name."));
        }
        self.ws_rename(&s.s.uuid, &s.s.name, &new);
        self.rebuild_strips();
        Ok(Reply::ok())
    }

    fn ws_input_defaults(&mut self, req: &Request) -> R<Reply> {
        let kind = req.string("inputKind")?;
        if !crate::doc::addable().iter().any(|(_, v, _)| *v == kind) {
            return Err(Reply::code(status::INVALID_INPUT_KIND));
        }
        if let Some(d) = self.script_type_defaults(&kind) {
            return Ok(Reply::data(json!({"defaultInputSettings": data_json_defaults(&d)})));
        }
        let mut d = Data::new();
        let base = self.profile.as_ref().map_or((1920, 1080), |p| p.base);
        crate::props::defaults(&kind, base, &mut d);
        Ok(Reply::data(json!({"defaultInputSettings": data_json_defaults(&d)})))
    }

    fn ws_set_input_settings(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let new = req.object("inputSettings", true)?;
        let overlay = if req.contains("overlay") { req.opt_bool("overlay")? } else { true };
        let new = json_data(&new);
        if let Some(d) = self.doc.as_mut() {
            d.edit_source_quiet(&s.s.uuid, |src| {
                if !overlay {
                    // `obs_source_reset_settings` : réglages remis à zéro.
                    src.settings = Data::new();
                }
                src.settings.apply(&new);
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_edit_input(&mut self, uuid: &str, f: impl FnOnce(&mut Source)) {
        if let Some(d) = self.doc.as_mut() {
            d.edit_source_quiet(uuid, f);
        }
        self.refresh();
    }

    fn ws_set_mute(&mut self, req: &Request, toggle: bool) -> R<Reply> {
        let s = self.ws_input(req)?;
        let muted = if toggle { !s.s.muted } else { req.boolean("inputMuted")? };
        Self::ws_has_audio(&s)?;
        self.ws_edit_input(&s.s.uuid, |src| src.muted = muted);
        Ok(if toggle { Reply::data(json!({"inputMuted": muted})) } else { Reply::ok() })
    }

    fn ws_set_volume(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_audio_input(req)?;
        let has_mul = req.contains("inputVolumeMul");
        let mul = if has_mul { Some(req.opt_number("inputVolumeMul", 0.0, 20.0)?) } else { None };
        let has_db = req.contains("inputVolumeDb");
        let db = if has_db { Some(req.opt_number("inputVolumeDb", -100.0, 26.0)?) } else { None };
        let v = match (mul, db) {
            (Some(_), Some(_)) => {
                return Err(Reply::err(status::TOO_MANY_REQUEST_FIELDS, "You may only specify one volume field."));
            }
            (None, None) => {
                return Err(Reply::err(status::MISSING_REQUEST_FIELD, "You must specify one volume field."));
            }
            (Some(m), None) => m as f32,
            (None, Some(db)) => db_to_mul(db as f32),
        };
        self.ws_edit_input(&s.s.uuid, |src| src.volume = v);
        Ok(Reply::ok())
    }

    fn ws_set_balance(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let b = req.number("inputAudioBalance", 0.0, 1.0)? as f32;
        Self::ws_has_audio(&s)?;
        self.ws_edit_input(&s.s.uuid, |src| src.balance = b);
        Ok(Reply::ok())
    }

    fn ws_set_sync(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let ms = req.number("inputAudioSyncOffset", -950.0, 20000.0)? as i64;
        Self::ws_has_audio(&s)?;
        self.ws_edit_input(&s.s.uuid, |src| src.sync = ms * 1_000_000);
        Ok(Reply::ok())
    }

    fn ws_set_monitor(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let t = req.string("monitorType")?;
        Self::ws_has_audio(&s)?;
        let on = match t.as_str() {
            "OBS_MONITORING_TYPE_NONE" => false,
            "OBS_MONITORING_TYPE_MONITOR_ONLY" | "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT" => true,
            _ => return Err(Reply::err(status::INVALID_REQUEST_FIELD, format!("Unknown monitor type: {t}"))),
        };
        // `obs_source_set_monitoring_type` est devenu
        // `obs_source_set_monitoring_enabled`.
        self.ws_edit_input(&s.s.uuid, |src| src.monitoring_enabled = on);
        Ok(Reply::ok())
    }

    fn ws_set_tracks(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let tracks = req.object("inputAudioTracks", false)?;
        Self::ws_has_audio(&s)?;
        let mut mixers = s.s.mixers;
        for i in 0..MAX_AUDIO_MIXES {
            let Some(v) = tracks.get(&(i + 1).to_string()).filter(|v| !v.is_null()) else { continue };
            let Some(on) = v.as_bool() else {
                return Err(Reply::err(
                    status::INVALID_REQUEST_FIELD_TYPE,
                    "The value of one of your tracks is not a boolean.",
                ));
            };
            if on {
                mixers |= 1 << i;
            } else {
                mixers &= !(1 << i);
            }
        }
        self.ws_edit_input(&s.s.uuid, |src| src.mixers = mixers);
        Ok(Reply::ok())
    }

    fn ws_set_deinterlace(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let v = req.string("inputDeinterlaceMode")?;
        Self::ws_is_async(&s)?;
        let Some(m) = DEINTERLACE_MODES.into_iter().find(|m| deinterlace_mode_name(*m) == v) else {
            return Err(Reply::err(
                status::INVALID_REQUEST_FIELD,
                "The field inputDeinterlaceMode has an invalid value.",
            ));
        };
        self.ws_edit_input(&s.s.uuid, |src| src.deinterlace_mode = m);
        Ok(Reply::ok())
    }

    fn ws_set_field_order(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_input(req)?;
        let v = req.string("inputDeinterlaceFieldOrder")?;
        Self::ws_is_async(&s)?;
        let o = match v.as_str() {
            "OBS_DEINTERLACE_FIELD_ORDER_TOP" => DeinterlaceFieldOrder::Top,
            "OBS_DEINTERLACE_FIELD_ORDER_BOTTOM" => DeinterlaceFieldOrder::Bottom,
            _ => {
                return Err(Reply::err(
                    status::INVALID_REQUEST_FIELD,
                    "The field inputDeinterlaceFieldOrder has an invalid value.",
                ));
            }
        };
        self.ws_edit_input(&s.s.uuid, |src| src.deinterlace_field_order = o);
        Ok(Reply::ok())
    }

    // -------------------------------------------------------- transitions

    fn ws_transition_list(&mut self) -> Reply {
        let list = self.ws_transitions();
        let (cur, _) = self.ws_current_transition();
        let current = list.iter().find(|t| t.0 == cur);
        let transitions: Vec<Value> = list
            .iter()
            .map(|t| {
                json!({
                    "transitionName": t.0,
                    "transitionUuid": t.1,
                    "transitionKind": t.2,
                    "transitionFixed": t.3,
                    "transitionConfigurable": t.4,
                })
            })
            .collect();
        Reply::data(json!({
            "currentSceneTransitionName": current.map(|t| Value::from(t.0.clone())).unwrap_or(Value::Null),
            "currentSceneTransitionUuid": current.map(|t| Value::from(t.1.clone())).unwrap_or(Value::Null),
            "currentSceneTransitionKind": current.map(|t| Value::from(t.2.clone())).unwrap_or(Value::Null),
            "transitions": transitions,
        }))
    }

    fn ws_get_transition(&mut self) -> Reply {
        let list = self.ws_transitions();
        let (cur, ms) = self.ws_current_transition();
        let Some(t) = list.iter().find(|t| t.0 == cur).or(list.first()) else {
            return Reply::err(status::INVALID_RESOURCE_STATE, "OBS does not currently have a scene transition set.");
        };
        Reply::data(json!({
            "transitionName": t.0,
            "transitionUuid": t.1,
            "transitionKind": t.2,
            "transitionFixed": t.3,
            "transitionDuration": if t.3 { Value::Null } else { ms.into() },
            "transitionConfigurable": t.4,
            "transitionSettings": if t.4 { data_json(&t.5) } else { Value::Null },
        }))
    }

    fn ws_set_transition(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("transitionName")?;
        if !self.ws_transitions().iter().any(|t| t.0 == name) {
            return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No scene transition was found by that name."));
        }
        let (_, ms) = self.ws_current_transition();
        if let Some(d) = self.doc.as_mut() {
            d.set_transition(&name, ms);
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_set_duration(&mut self, req: &Request) -> R<Reply> {
        let ms = req.number("transitionDuration", 50.0, 20000.0)? as i64;
        let (name, _) = self.ws_current_transition();
        if let Some(d) = self.doc.as_mut() {
            d.set_transition(&name, ms);
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_set_transition_settings(&mut self, req: &Request) -> R<Reply> {
        let new = req.object("transitionSettings", true)?;
        let (cur, _) = self.ws_current_transition();
        let list = self.ws_transitions();
        let Some(t) = list.iter().find(|t| t.0 == cur) else {
            return Err(Reply::err(
                status::INVALID_RESOURCE_STATE,
                "OBS does not currently have a scene transition set.",
            ));
        };
        if !t.4 {
            return Err(Reply::err(
                status::RESOURCE_NOT_CONFIGURABLE,
                "The current transition does not support custom settings.",
            ));
        }
        let overlay = if req.contains("overlay") { req.opt_bool("overlay")? } else { true };
        let new = json_data(&new);
        if let Some(d) = self.doc.as_mut() {
            d.edit_data("Transition", |data| {
                let Some(a) = data.get_array_mut("transitions") else { return false };
                let Some(tr) = a.iter_mut().find(|x| x.get_string("name") == cur) else { return false };
                let mut s = if overlay { tr.get_obj("settings").cloned().unwrap_or_default() } else { Data::new() };
                s.apply(&new);
                tr.set_obj("settings", s);
                true
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    // -------------------------------------------------------- filtres

    fn ws_filter_defaults(&self, req: &Request) -> R<Reply> {
        let kind = req.string("filterKind")?;
        if !crate::props_filters::registered().any(|t| t.versioned == kind) {
            return Err(Reply::code(status::INVALID_FILTER_KIND));
        }
        let mut d = Data::new();
        crate::props_filters::defaults(&kind, &mut d);
        Ok(Reply::data(json!({"defaultFilterSettings": data_json_defaults(&d)})))
    }

    fn ws_create_filter(&mut self, req: &Request) -> R<Reply> {
        let src = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        let name = req.string("filterName")?;
        let kind = req.string("filterKind")?;
        if src.s.filters.iter().any(|f| f.name == name) {
            return Err(Reply::err(status::RESOURCE_ALREADY_EXISTS, "A filter already exists by that name."));
        }
        let Some(t) = crate::props_filters::registered().find(|t| t.versioned == kind) else {
            return Err(Reply::err(
                status::INVALID_FILTER_KIND,
                "Your specified filter kind is not supported by OBS. Check that any necessary plugins are loaded.",
            ));
        };
        let settings =
            if req.contains("filterSettings") { Some(req.opt_object("filterSettings", true)?) } else { None };
        let fail = || Reply::err(status::RESOURCE_CREATION_FAILED, "Creation of the filter failed.");
        let d = self.doc.as_mut().ok_or_else(fail)?;
        let uuid = d.add_filter(&src.s.uuid, t.id, t.versioned, &name).ok_or_else(fail)?;
        if let Some(s) = settings {
            let s = json_data(&s);
            d.edit_filter_quiet(&src.s.uuid, &uuid, |x| x.apply(&s));
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_remove_filter(&mut self, req: &Request) -> R<Reply> {
        let (src, f) = self.ws_filter(req)?;
        if let Some(d) = self.doc.as_mut() {
            d.remove_filter(&src.s.uuid, &f.uuid);
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_rename_filter(&mut self, req: &Request) -> R<Reply> {
        let (src, f) = self.ws_filter(req)?;
        let new = req.string("newFilterName")?;
        if src.s.filters.iter().any(|x| x.name == new) {
            return Err(Reply::err(status::RESOURCE_ALREADY_EXISTS, "A filter already exists by that new name."));
        }
        if let Some(d) = self.doc.as_mut() {
            d.rename_filter(&src.s.uuid, &f.uuid, &new);
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_filter_index(&mut self, req: &Request) -> R<Reply> {
        let (src, f) = self.ws_filter(req)?;
        let index = req.number("filterIndex", 0.0, 8192.0)? as usize;
        if let Some(d) = self.doc.as_mut() {
            d.edit_source_quiet(&src.s.uuid, |s| {
                if let Some(i) = s.filters.iter().position(|x| x.uuid == f.uuid) {
                    let x = s.filters.remove(i);
                    let at = index.min(s.filters.len());
                    s.filters.insert(at, x);
                }
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_filter_settings(&mut self, req: &Request) -> R<Reply> {
        let (src, f) = self.ws_filter(req)?;
        let new = req.object("filterSettings", true)?;
        let overlay = if req.contains("overlay") { req.opt_bool("overlay")? } else { true };
        let new = json_data(&new);
        if let Some(d) = self.doc.as_mut() {
            d.edit_filter_quiet(&src.s.uuid, &f.uuid, |s| {
                if !overlay {
                    *s = Data::new();
                }
                s.apply(&new);
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_filter_enabled(&mut self, req: &Request) -> R<Reply> {
        let (src, f) = self.ws_filter(req)?;
        let on = req.boolean("filterEnabled")?;
        if let Some(d) = self.doc.as_mut() {
            d.edit_source_quiet(&src.s.uuid, |s| {
                if let Some(x) = s.filters.iter_mut().find(|x| x.uuid == f.uuid) {
                    x.enabled = on;
                }
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    // -------------------------------------------------------- éléments

    fn ws_item_id(&self, req: &Request) -> R<Reply> {
        let scene = self.ws_scene(req, SceneFilter::SceneOrGroup)?;
        let name = req.string("sourceName")?;
        let mut offset =
            if req.contains("searchOffset") { req.opt_number("searchOffset", -1.0, f64::INFINITY)? as i64 } else { 0 };
        let (_, sc) = self.ws_scene_data(&scene.s.uuid).ok_or_else(|| Reply::code(status::RESOURCE_NOT_FOUND))?;
        let all = self.ws_sources();
        let mut found = None;
        for it in &sc.items {
            let n = all.iter().find(|s| s.s.uuid == it.source_uuid).map_or(it.name.as_str(), |s| s.s.name.as_str());
            if n != name {
                continue;
            }
            if offset > 0 {
                offset -= 1;
            } else {
                found = Some(it.id);
                if offset == 0 {
                    break;
                }
            }
        }
        match found {
            Some(id) => Ok(Reply::data(json!({"sceneItemId": id}))),
            None => Err(Reply::err(
                status::RESOURCE_NOT_FOUND,
                "No scene items were found in the specified scene by that name or offset.",
            )),
        }
    }

    fn ws_create_item(&mut self, req: &Request) -> R<Reply> {
        let scene = self.ws_scene(req, SceneFilter::SceneOnly)?;
        let src = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        if src.s.uuid == scene.s.uuid {
            return Err(Reply::err(status::CANNOT_ACT, "You cannot create scene item of a scene within itself."));
        }
        let enabled = if req.contains("sceneItemEnabled") { req.opt_bool("sceneItemEnabled")? } else { true };
        let fail = || Reply::err(status::RESOURCE_CREATION_FAILED, "Failed to create the scene item.");
        let d = self.doc.as_mut().ok_or_else(fail)?;
        let id = d.add_item(&scene.s.name, &src.s.uuid).ok_or_else(fail)?;
        if !enabled {
            d.set_visible_quiet(&scene.s.name, id, false);
        }
        self.refresh();
        self.rebuild_strips();
        Ok(Reply::data(json!({"sceneItemId": id})))
    }

    fn ws_remove_item(&mut self, req: &Request) -> R<Reply> {
        let (scene, it, _) = self.ws_item(req, SceneFilter::SceneOnly)?;
        if let Some(d) = self.doc.as_mut() {
            d.remove_item(&scene.s.name, it.id);
        }
        self.refresh();
        self.rebuild_strips();
        Ok(Reply::ok())
    }

    fn ws_duplicate_item(&mut self, req: &Request) -> R<Reply> {
        let (scene, it, sc) = self.ws_item(req, SceneFilter::SceneOnly)?;
        let owner = scene.s.uuid.clone();
        let dest = if req.contains("destinationSceneName") || req.contains("destinationSceneUuid") {
            let d = self.ws_source(req, "destinationCanvasUuid", "destinationSceneName", "destinationSceneUuid")?;
            if d.ty != Ty::Scene {
                return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The specified source is not a scene."));
            }
            if d.group {
                return Err(Reply::err(
                    status::INVALID_RESOURCE_TYPE,
                    "The specified source is not a scene. (Is group)",
                ));
            }
            d
        } else {
            scene
        };
        if it.is_group && dest.s.uuid == owner {
            return Err(Reply::err(status::RESOURCE_CREATION_FAILED, "Scenes may only have one instance of a group."));
        }
        let canvas = sc.canvas(self.ws_base());
        let fail = || Reply::err(status::RESOURCE_CREATION_FAILED, "Failed to create the scene item.");
        let d = self.doc.as_mut().ok_or_else(fail)?;
        let copied = crate::doc::Copied { uuid: it.source_uuid.clone(), item: it.clone(), canvas };
        let (_, id) = d.paste(&dest.s.name, &copied, false).ok_or_else(fail)?;
        self.refresh();
        Ok(Reply::data(json!({"sceneItemId": id})))
    }

    fn ws_set_transform(&mut self, req: &Request) -> R<Reply> {
        let (scene, it, sc) = self.ws_item(req, SceneFilter::SceneOrGroup)?;
        req.object("sceneItemTransform", false)?;
        let r = Request::new("", req.get("sceneItemTransform").clone(), ws::exec::NONE);
        let canvas = sc.canvas(self.ws_base());
        let (sw, sh) = self.ws_source_size(&it.source_uuid);
        let mut pos = it.absolute_pos(canvas);
        let mut scale = it.canvas_scale(canvas);
        let mut bounds = it.absolute_bounds(canvas);
        let mut n = it.clone();
        let (mut transform, mut crop) = (false, false);
        if r.contains("positionX") {
            pos.x = r.opt_number("positionX", -90001.0, 90001.0)? as f32;
            transform = true;
        }
        if r.contains("positionY") {
            pos.y = r.opt_number("positionY", -90001.0, 90001.0)? as f32;
            transform = true;
        }
        if r.contains("rotation") {
            n.rot = r.opt_number("rotation", -360.0, 360.0)? as f32;
            transform = true;
        }
        if r.contains("scaleX") {
            let x = r.opt_number("scaleX", f64::NEG_INFINITY, f64::INFINITY)? as f32;
            let w = x * sw;
            if !(w > -90001.0 && w < 90001.0) {
                return Err(Reply::err(
                    status::REQUEST_FIELD_OUT_OF_RANGE,
                    "The field `scaleX` is too small or large for the current source resolution.",
                ));
            }
            scale.x = x;
            transform = true;
        }
        if r.contains("scaleY") {
            let y = r.opt_number("scaleY", -90001.0, 90001.0)? as f32;
            let h = y * sh;
            if !(h > -90001.0 && h < 90001.0) {
                return Err(Reply::err(
                    status::REQUEST_FIELD_OUT_OF_RANGE,
                    "The field `scaleY` is too small or large for the current source resolution.",
                ));
            }
            scale.y = y;
            transform = true;
        }
        if r.contains("alignment") {
            n.align = obs_scene::Alignment(r.opt_number("alignment", 0.0, f64::from(u32::MAX))? as u32);
            transform = true;
        }
        if r.contains("boundsType") {
            let b = r.opt_string("boundsType", false)?;
            let Some(t) = BOUNDS.into_iter().find(|t| bounds_name(*t) == b) else {
                return Err(Reply::err(status::INVALID_REQUEST_FIELD, "The field `boundsType` has an invalid value."));
            };
            n.bounds_type = t;
            transform = true;
        }
        if r.contains("boundsAlignment") {
            n.bounds_align = obs_scene::Alignment(r.opt_number("boundsAlignment", 0.0, f64::from(u32::MAX))? as u32);
            transform = true;
        }
        if r.contains("boundsWidth") {
            bounds.x = r.opt_number("boundsWidth", 1.0, 90001.0)? as f32;
            transform = true;
        }
        if r.contains("boundsHeight") {
            bounds.y = r.opt_number("boundsHeight", 1.0, 90001.0)? as f32;
            transform = true;
        }
        for (k, slot) in [
            ("cropLeft", &mut n.crop.left),
            ("cropRight", &mut n.crop.right),
            ("cropTop", &mut n.crop.top),
            ("cropBottom", &mut n.crop.bottom),
        ] {
            if r.contains(k) {
                *slot = r.opt_number(k, 0.0, 100000.0)? as u32;
                crop = true;
            }
        }
        if r.contains("cropToBounds") {
            n.crop_to_bounds = r.opt_bool("cropToBounds")?;
            transform = true;
        }
        if !transform && !crop {
            return Err(Reply::err(status::CANNOT_ACT, "You have not provided any valid transform changes."));
        }
        if transform {
            // `scene_item_set_info_internal` en coordonnées relatives.
            n.pos = obs_scene::item::pos_from_absolute(pos, canvas);
            n.bounds = obs_scene::item::size_from_absolute(bounds, canvas);
            if scale.x.is_finite() && scale.y.is_finite() {
                n.scale = if n.is_group || n.is_scene {
                    scale
                } else {
                    let f = n.scale_ref.y / canvas.height as f32;
                    let mut s = scale;
                    s.x *= f;
                    s.y *= f;
                    s
                };
            }
        } else {
            n.pos = it.pos;
            n.bounds = it.bounds;
            n.scale = it.scale;
        }
        if let Some(d) = self.doc.as_mut() {
            d.edit_item_quiet(&scene.s.name, it.id, |x| *x = n);
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_set_item_flag(&mut self, req: &Request, enabled: bool) -> R<Reply> {
        let (scene, it, _) = self.ws_item(req, SceneFilter::SceneOrGroup)?;
        let v = req.boolean(if enabled { "sceneItemEnabled" } else { "sceneItemLocked" })?;
        if let Some(d) = self.doc.as_mut() {
            if enabled {
                d.set_visible_quiet(&scene.s.name, it.id, v);
            } else {
                d.edit_item_quiet(&scene.s.name, it.id, |x| x.locked = v);
            }
        }
        self.refresh();
        Ok(Reply::ok())
    }

    /// `obs_sceneitem_set_order_position`
    fn ws_set_item_index(&mut self, req: &Request) -> R<Reply> {
        let (scene, it, _) = self.ws_item(req, SceneFilter::SceneOrGroup)?;
        let index = req.number("sceneItemIndex", 0.0, 8192.0)? as usize;
        if let Some(d) = self.doc.as_mut() {
            d.edit_scene_quiet(&scene.s.name, |s| {
                if let Some(i) = s.items.iter().position(|x| x.id == it.id) {
                    let x = s.items.remove(i);
                    let at = index.min(s.items.len());
                    s.items.insert(at, x);
                }
            });
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_set_blend(&mut self, req: &Request) -> R<Reply> {
        let (scene, it, _) = self.ws_item(req, SceneFilter::SceneOrGroup)?;
        let v = req.string("sceneItemBlendMode")?;
        let Some(b) = BLENDS.into_iter().find(|b| blend_name(*b) == v) else {
            return Err(Reply::err(
                status::INVALID_REQUEST_FIELD,
                "The field sceneItemBlendMode has an invalid value.",
            ));
        };
        if let Some(d) = self.doc.as_mut() {
            d.edit_item_quiet(&scene.s.name, it.id, |x| x.blend_type = b);
        }
        self.refresh();
        Ok(Reply::ok())
    }

    // -------------------------------------------------------- interface

    /// `GetMonitorList` : nom Qt de l'écran (`\\.\DISPLAYn`) et son rang.
    fn ws_monitors() -> Reply {
        let list: Vec<Value> = obs_platform::capture::monitors()
            .iter()
            .enumerate()
            .map(|(i, m)| {
                json!({
                    "monitorName": format!("{}({i})", m.device),
                    "monitorIndex": i,
                    "monitorWidth": m.width,
                    "monitorHeight": m.height,
                    "monitorPositionX": m.x,
                    "monitorPositionY": m.y,
                })
            })
            .collect();
        Reply::data(json!({"monitors": list}))
    }

    /// `monitorIndex` et `projectorGeometry`, exclusifs.
    fn ws_projector_place(req: &Request) -> R<(Option<usize>, Option<String>)> {
        let mut monitor = -1i64;
        if req.contains("monitorIndex") {
            monitor = req.opt_number("monitorIndex", -1.0, 9.0)? as i64;
        }
        let mut geometry = None;
        if req.contains("projectorGeometry") {
            let g = req.opt_string("projectorGeometry", false)?;
            if monitor != -1 {
                return Err(Reply::err(
                    status::TOO_MANY_REQUEST_FIELDS,
                    "`monitorIndex` and `projectorGeometry` are mutually exclusive.",
                ));
            }
            geometry = Some(g);
        }
        Ok((usize::try_from(monitor).ok(), geometry))
    }

    fn ws_open_projector(
        &mut self,
        kind: crate::projector::ProjKind,
        monitor: Option<usize>,
        geometry: Option<String>,
    ) {
        let n = crate::projector::screens().len();
        if let Some(p) = self.open_projector_in(kind, monitor, n)
            && let Some(g) = geometry
        {
            p.restore = crate::projector::QtGeometry::from_base64(&g);
        }
    }

    fn ws_open_mix_projector(&mut self, req: &Request) -> R<Reply> {
        use crate::projector::ProjKind;
        let t = req.string("videoMixType")?;
        let kind = match t.as_str() {
            "OBS_WEBSOCKET_VIDEO_MIX_TYPE_PREVIEW" => ProjKind::Preview,
            "OBS_WEBSOCKET_VIDEO_MIX_TYPE_PROGRAM" => ProjKind::Program,
            "OBS_WEBSOCKET_VIDEO_MIX_TYPE_MULTIVIEW" => ProjKind::Multiview,
            _ => {
                return Err(Reply::err(
                    status::INVALID_REQUEST_FIELD,
                    "The field `videoMixType` has an invalid enum value.",
                ));
            }
        };
        let (monitor, geometry) = Self::ws_projector_place(req)?;
        self.ws_open_projector(kind, monitor, geometry);
        Ok(Reply::ok())
    }

    fn ws_open_source_projector(&mut self, req: &Request) -> R<Reply> {
        use crate::projector::ProjKind;
        let s = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        let (monitor, geometry) = Self::ws_projector_place(req)?;
        let kind = if s.ty == Ty::Scene && !s.group { ProjKind::Scene(s.s.name) } else { ProjKind::Source(s.s.uuid) };
        self.ws_open_projector(kind, monitor, geometry);
        Ok(Reply::ok())
    }
}

// ------------------------------------------------------------ événements

/// États d'une sortie (`ObsOutputState`).
pub(crate) mod out_state {
    pub const STARTING: &str = "OBS_WEBSOCKET_OUTPUT_STARTING";
    pub const STARTED: &str = "OBS_WEBSOCKET_OUTPUT_STARTED";
    pub const STOPPING: &str = "OBS_WEBSOCKET_OUTPUT_STOPPING";
    pub const STOPPED: &str = "OBS_WEBSOCKET_OUTPUT_STOPPED";
    pub const RECONNECTING: &str = "OBS_WEBSOCKET_OUTPUT_RECONNECTING";
    pub const RECONNECTED: &str = "OBS_WEBSOCKET_OUTPUT_RECONNECTED";
    pub const PAUSED: &str = "OBS_WEBSOCKET_OUTPUT_PAUSED";
    pub const RESUMED: &str = "OBS_WEBSOCKET_OUTPUT_RESUMED";
}

/// Suivi des sorties entre deux images.
#[derive(Default)]
pub(crate) struct OutputTrack {
    pub live: bool,
    pub reconnecting: bool,
    pub files: usize,
}

impl App {
    /// `OnEvent` d'une sortie : l'événement part à la fin de l'image (ou
    /// avant la réponse de la requête qui l'a causé).
    pub(crate) fn ws_output(&mut self, kind: &'static str, data: Value) {
        // Événements du frontend et signaux des sorties pour les scripts.
        self.scripts_output(kind, &data);
        self.browser_output_event(kind, &data);
        if self.ws.is_some() {
            self.ws_out.push((sub::OUTPUTS, kind, data));
        }
    }

    /// `Handle*StateChanged` : `outputActive` selon l'état
    /// (`GetOutputStateActive`).
    pub(crate) fn ws_output_state(&mut self, kind: &'static str, state: &'static str) {
        use out_state::*;
        // Mêmes événements du frontend pour le minuteur de sortie.
        if kind == "StreamStateChanged" {
            self.output_timer_stream_event(state);
        }
        let active = matches!(state, STARTED | RECONNECTED | RESUMED);
        self.ws_output(kind, json!({"outputActive": active, "outputState": state}));
    }

    /// `HandleRecordStateChanged` : chemin du fichier au démarrage et à
    /// l'arrêt, `null` sinon.
    pub(crate) fn ws_record_state(&mut self, state: &'static str, path: Option<&str>) {
        use out_state::*;
        self.output_timer_record_event(state);
        let active = matches!(state, STARTED | RESUMED);
        self.ws_output("RecordStateChanged", json!({"outputActive": active, "outputState": state, "outputPath": path}));
    }
}

/// État observé d'une image à l'autre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WsState {
    collection: String,
    collections: Vec<String>,
    profile: String,
    profiles: Vec<String>,
    studio: bool,
    program: String,
    preview: String,
    /// UUID, nom, groupe.
    scenes: Vec<(String, String, bool)>,
    inputs: Vec<InputState>,
    /// Par scène (UUID, nom) : éléments dans l'ordre.
    items: Vec<(String, String, Vec<ItemState>)>,
    transition: String,
    duration: i64,
    /// Par source (UUID, nom) : filtres dans l'ordre.
    filters: Vec<(String, String, Vec<FilterState>)>,
}

#[derive(Clone, Debug, PartialEq)]
struct InputState {
    uuid: String,
    name: String,
    kind: String,
    unversioned: String,
    settings: Data,
    muted: bool,
    volume: f32,
    balance: f32,
    sync: i64,
    mixers: u32,
    monitoring: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ItemState {
    id: i64,
    source_uuid: String,
    source_name: String,
    visible: bool,
    locked: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct FilterState {
    uuid: String,
    name: String,
    kind: String,
    enabled: bool,
    settings: Data,
}

impl App {
    fn ws_state(&self) -> WsState {
        let all = self.ws_sources();
        let mut st = WsState {
            collection: self.ws_collection_name(),
            collections: self.collections.iter().map(|(n, _)| n.clone()).collect(),
            profile: self.ws_profile_name(),
            profiles: self.profiles.iter().map(|e| e.name.clone()).collect(),
            studio: self.studio,
            program: self.program.clone(),
            preview: self.scene.clone(),
            ..Default::default()
        };
        let (t, ms) = self.ws_current_transition();
        st.transition = t;
        st.duration = ms;
        st.scenes = self.ws_scene_order().into_iter().map(|s| (s.s.uuid, s.s.name, false)).collect();
        st.scenes.extend(
            all.iter().filter(|s| s.ty == Ty::Scene && s.group).map(|s| (s.s.uuid.clone(), s.s.name.clone(), true)),
        );
        for s in &all {
            if s.ty == Ty::Input {
                st.inputs.push(InputState {
                    uuid: s.s.uuid.clone(),
                    name: s.s.name.clone(),
                    kind: s.s.versioned_id.clone(),
                    unversioned: s.s.id.clone(),
                    settings: s.s.settings.clone(),
                    muted: s.s.muted,
                    volume: s.s.volume,
                    balance: s.s.balance,
                    sync: s.s.sync,
                    mixers: s.s.mixers,
                    monitoring: s.s.monitoring_enabled,
                });
            }
            if s.ty != Ty::Filter {
                st.filters.push((
                    s.s.uuid.clone(),
                    s.s.name.clone(),
                    s.s.filters
                        .iter()
                        .map(|f| FilterState {
                            uuid: f.uuid.clone(),
                            name: f.name.clone(),
                            kind: f.versioned_id.clone(),
                            enabled: f.enabled,
                            settings: f.settings.clone(),
                        })
                        .collect(),
                ));
            }
        }
        if let Some(d) = &self.doc {
            for (s, sc) in d.coll.scenes_at(d.base()) {
                let items = sc
                    .items
                    .iter()
                    .map(|i| ItemState {
                        id: i.id,
                        source_uuid: i.source_uuid.clone(),
                        source_name: all
                            .iter()
                            .find(|x| x.s.uuid == i.source_uuid)
                            .map_or(i.name.clone(), |x| x.s.name.clone()),
                        visible: i.visible,
                        locked: i.locked,
                    })
                    .collect();
                st.items.push((s.uuid, s.name, items));
            }
        }
        st
    }

    /// Démarre, arrête ou redémarre le serveur selon les réglages.
    pub(crate) fn ws_apply_config(&mut self) {
        if let Some(s) = self.ws.take() {
            s.stop();
        }
        if self.test || !self.ws_cfg.server_enabled {
            return;
        }
        // `obs_module_post_load` : pas de serveur en mode sans échec.
        if self.ws_off_safe {
            log::info!("[obs_module_post_load] OBS is in Safe Mode. WebSocket server will not be started.");
            return;
        }
        match ws::Server::start(&self.ws_cfg, Some(self.egui_ctx.clone())) {
            Ok(s) => {
                s.set_ready(true);
                s.set_alerts(self.ws_cfg.alerts_enabled);
                self.ws = Some(s);
            }
            // OBS ouvert tient sans doute le port : nouvel essai à sa
            // fermeture (`reload_from_disk` relance `ws_load`).
            Err(_) if self.obs_open => self.notify(format!(
                "Port {} occupé (OBS est ouvert) : le serveur WebSocket démarrera à la fermeture d'OBS.",
                self.ws_cfg.server_port
            )),
            Err(e) => self.notify(format!("Le serveur WebSocket n'a pas pu démarrer : {e}")),
        }
        self.ws_prev = None;
    }

    /// Une image : requêtes en attente, puis événements.
    pub(crate) fn ws_frame(&mut self) {
        self.ws_frames += 1;
        let Some(server) = self.ws.as_ref() else { return };
        server.tick_frame();
        let jobs = server.take_jobs();
        for mut job in jobs {
            let session = job.session.clone();
            let mut vars = std::mem::take(&mut job.variables);
            let halt = job.halt;
            let mut items = std::mem::take(&mut job.items);
            let replies = ws::run_items(&mut items, &mut vars, halt, |req| self.ws_handle(req, &session));
            // Les signaux d'OBS partent pendant la requête, avant la réponse.
            self.ws_events();
            job.answer(replies, vars);
        }
        self.ws_meters();
        self.ws_events();
        self.ws_alerts();
    }

    /// `SendTrayNotification` : bulles sur l'icône de la zone de
    /// notification (aucune si l'icône n'existe pas, comme OBS).
    fn ws_alerts(&mut self) {
        let Some(server) = self.ws.as_ref() else { return };
        for a in server.take_alerts() {
            if let Some(t) = &self.tray
                && !t.balloon(&a.title, &a.body, a.warning)
            {
                log::warn!("[obs-websocket] Tray notification failed: {}", a.title);
            }
        }
    }

    /// `InputVolumeMeters` : toutes les 50 ms, les niveaux des sources
    /// audio actives (au programme, ou globales), lus sur leur capture.
    fn ws_meters(&mut self) {
        let Some(server) = self.ws.as_ref() else { return };
        if !server.wants(sub::INPUT_VOLUME_METERS) {
            self.ws_meter_at = None;
            return;
        }
        self.egui_ctx.request_repaint_after(std::time::Duration::from_millis(50));
        let now = std::time::Instant::now();
        if self.ws_meter_at.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_millis(50)) {
            return;
        }
        self.ws_meter_at = Some(now);
        let Ok(l) = &self.loaded else { return };
        // `obs_source_active` : élément visible de la scène au programme,
        // scènes et groupes imbriqués compris.
        let mut active: Vec<&str> = l.globals.iter().map(|(_, s)| s.uuid.as_str()).collect();
        let mut stack = vec![self.program.clone()];
        let mut seen: Vec<String> = Vec::new();
        while let Some(n) = stack.pop() {
            if seen.contains(&n) {
                continue;
            }
            seen.push(n.clone());
            let Some((_, scene)) = l.scenes.iter().find(|(s, _)| s.name == n) else { continue };
            for item in scene.items.iter().filter(|i| i.visible) {
                let Some(src) = l.source(&item.source_uuid) else { continue };
                if src.is_scene() || src.is_group() {
                    stack.push(src.name.clone());
                } else if !active.contains(&src.uuid.as_str()) {
                    active.push(src.uuid.as_str());
                }
            }
        }
        let ns = crate::audio::now_ns();
        let inputs: Vec<Value> = self
            .audio_ctl
            .iter()
            .filter(|c| active.contains(&c.uuid.as_str()))
            .map(|c| {
                let mut m = c.meter.lock().unwrap_or_else(|e| e.into_inner());
                let (volume, muted) = (m.volmeter.volume(), m.ws_muted);
                // nlohmann::json garde les `float` en double.
                let levels: Vec<[f64; 3]> = m.ws.levels(volume, muted, ns).iter().map(|l| l.map(f64::from)).collect();
                json!({"inputName": c.name, "inputUuid": c.uuid, "inputLevelsMul": levels})
            })
            .collect();
        server.broadcast(sub::INPUT_VOLUME_METERS, "InputVolumeMeters", Some(json!({"inputs": inputs})));
    }

    /// Compare l'état à celui de l'image précédente et prévient les clients.
    fn ws_events(&mut self) {
        let out = std::mem::take(&mut self.ws_out);
        if !out.is_empty() {
            self.ws_send(out);
        }
        let Some(server) = self.ws.as_ref() else { return };
        if !server.wants(sub::ALL) {
            self.ws_prev = None;
            return;
        }
        let now = self.ws_state();
        let Some(prev) = self.ws_prev.replace(now.clone()) else { return };
        if prev == now {
            return;
        }
        let mut ev: Vec<(u64, &str, Value)> = Vec::new();
        // Changement de collection : les signaux de l'ancienne ne partent pas.
        if prev.collection != now.collection {
            ev.push((sub::CONFIG, "CurrentSceneCollectionChanging", json!({"sceneCollectionName": prev.collection})));
            ev.push((sub::CONFIG, "CurrentSceneCollectionChanged", json!({"sceneCollectionName": now.collection})));
            ev.push((sub::SCENES, "SceneListChanged", json!({"scenes": self.ws_scene_list()})));
            if prev.collections != now.collections {
                ev.push((sub::CONFIG, "SceneCollectionListChanged", json!({"sceneCollections": now.collections})));
            }
            self.ws_send(ev);
            return;
        }
        if prev.collections != now.collections {
            ev.push((sub::CONFIG, "SceneCollectionListChanged", json!({"sceneCollections": now.collections})));
        }
        if prev.profile != now.profile {
            ev.push((sub::CONFIG, "CurrentProfileChanging", json!({"profileName": prev.profile})));
            ev.push((sub::CONFIG, "CurrentProfileChanged", json!({"profileName": now.profile})));
        }
        if prev.profiles != now.profiles {
            ev.push((sub::CONFIG, "ProfileListChanged", json!({"profiles": now.profiles})));
        }
        // Scènes et groupes créés, supprimés, renommés.
        for s in &now.scenes {
            match prev.scenes.iter().find(|p| p.0 == s.0) {
                None => {
                    ev.push((sub::SCENES, "SceneCreated", json!({"sceneName": s.1, "sceneUuid": s.0, "isGroup": s.2})))
                }
                Some(p) if p.1 != s.1 => ev.push((
                    sub::SCENES,
                    "SceneNameChanged",
                    json!({"sceneUuid": s.0, "oldSceneName": p.1, "sceneName": s.1}),
                )),
                _ => {}
            }
        }
        for p in &prev.scenes {
            if !now.scenes.iter().any(|s| s.0 == p.0) {
                ev.push((sub::SCENES, "SceneRemoved", json!({"sceneName": p.1, "sceneUuid": p.0, "isGroup": p.2})));
            }
        }
        let list = |v: &[(String, String, bool)]| -> Vec<(String, String)> {
            v.iter().filter(|s| !s.2).map(|s| (s.0.clone(), s.1.clone())).collect()
        };
        if list(&prev.scenes) != list(&now.scenes) {
            ev.push((sub::SCENES, "SceneListChanged", json!({"scenes": self.ws_scene_list()})));
        }
        if prev.program != now.program {
            ev.push((
                sub::SCENES,
                "CurrentProgramSceneChanged",
                json!({"sceneName": now.program, "sceneUuid": self.ws_uuid_of_scene(&now.program)}),
            ));
        }
        if now.studio && (prev.preview != now.preview || !prev.studio) {
            ev.push((
                sub::SCENES,
                "CurrentPreviewSceneChanged",
                json!({"sceneName": now.preview, "sceneUuid": self.ws_uuid_of_scene(&now.preview)}),
            ));
        }
        if prev.studio != now.studio {
            ev.push((sub::UI, "StudioModeStateChanged", json!({"studioModeEnabled": now.studio})));
        }
        // Entrées.
        for i in &now.inputs {
            let Some(p) = prev.inputs.iter().find(|p| p.uuid == i.uuid) else {
                let mut defaults = Data::new();
                let base = self.profile.as_ref().map_or((1920, 1080), |p| p.base);
                crate::props::defaults(&i.kind, base, &mut defaults);
                ev.push((
                    sub::INPUTS,
                    "InputCreated",
                    json!({
                        "inputName": i.name,
                        "inputUuid": i.uuid,
                        "inputKind": i.kind,
                        "unversionedInputKind": i.unversioned,
                        "inputKindCaps": output_flags(&i.kind),
                        "inputSettings": data_json(&i.settings),
                        "defaultInputSettings": data_json_defaults(&defaults),
                    }),
                ));
                continue;
            };
            let who = |extra: Value| -> Value {
                let mut v = json!({"inputName": i.name, "inputUuid": i.uuid});
                if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
                    o.extend(e.clone());
                }
                v
            };
            if p.name != i.name {
                ev.push((
                    sub::INPUTS,
                    "InputNameChanged",
                    json!({"inputUuid": i.uuid, "oldInputName": p.name, "inputName": i.name}),
                ));
            }
            if p.settings != i.settings {
                ev.push((sub::INPUTS, "InputSettingsChanged", who(json!({"inputSettings": data_json(&i.settings)}))));
            }
            if p.muted != i.muted {
                ev.push((sub::INPUTS, "InputMuteStateChanged", who(json!({"inputMuted": i.muted}))));
            }
            if p.volume != i.volume {
                let mut db = mul_to_db(i.volume);
                if db == f32::NEG_INFINITY {
                    db = -100.0;
                }
                ev.push((
                    sub::INPUTS,
                    "InputVolumeChanged",
                    who(json!({"inputVolumeMul": i.volume, "inputVolumeDb": db})),
                ));
            }
            if p.balance != i.balance {
                ev.push((sub::INPUTS, "InputAudioBalanceChanged", who(json!({"inputAudioBalance": i.balance}))));
            }
            if p.sync != i.sync {
                ev.push((
                    sub::INPUTS,
                    "InputAudioSyncOffsetChanged",
                    who(json!({"inputAudioSyncOffset": i.sync / 1_000_000})),
                ));
            }
            if p.mixers != i.mixers {
                let mut t = Map::new();
                for k in 0..MAX_AUDIO_MIXES {
                    t.insert((k + 1).to_string(), ((i.mixers >> k) & 1 == 1).into());
                }
                ev.push((sub::INPUTS, "InputAudioTracksChanged", who(json!({"inputAudioTracks": t}))));
            }
            if p.monitoring != i.monitoring {
                let t =
                    if i.monitoring { "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT" } else { "OBS_MONITORING_TYPE_NONE" };
                ev.push((sub::INPUTS, "InputAudioMonitorTypeChanged", who(json!({"monitorType": t}))));
            }
        }
        for p in &prev.inputs {
            if !now.inputs.iter().any(|i| i.uuid == p.uuid) {
                ev.push((sub::INPUTS, "InputRemoved", json!({"inputName": p.name, "inputUuid": p.uuid})));
            }
        }
        // Éléments de scène.
        for (uuid, name, items) in &now.items {
            let Some((_, _, before)) = prev.items.iter().find(|p| &p.0 == uuid) else { continue };
            for (idx, it) in items.iter().enumerate() {
                let scene = json!({"sceneName": name, "sceneUuid": uuid, "sceneItemId": it.id});
                let with = |k: &str, v: Value| -> Value {
                    let mut s = scene.clone();
                    s[k] = v;
                    s
                };
                match before.iter().find(|b| b.id == it.id) {
                    None => {
                        let mut v = with("sourceName", it.source_name.clone().into());
                        v["sourceUuid"] = it.source_uuid.clone().into();
                        v["sceneItemIndex"] = idx.into();
                        ev.push((sub::SCENE_ITEMS, "SceneItemCreated", v));
                    }
                    Some(b) => {
                        if b.visible != it.visible {
                            ev.push((
                                sub::SCENE_ITEMS,
                                "SceneItemEnableStateChanged",
                                with("sceneItemEnabled", it.visible.into()),
                            ));
                        }
                        if b.locked != it.locked {
                            ev.push((
                                sub::SCENE_ITEMS,
                                "SceneItemLockStateChanged",
                                with("sceneItemLocked", it.locked.into()),
                            ));
                        }
                    }
                }
            }
            for b in before {
                if !items.iter().any(|i| i.id == b.id) {
                    ev.push((
                        sub::SCENE_ITEMS,
                        "SceneItemRemoved",
                        json!({"sceneName": name, "sceneUuid": uuid, "sourceName": b.source_name, "sourceUuid": b.source_uuid, "sceneItemId": b.id}),
                    ));
                }
            }
            let kept_now: Vec<i64> =
                items.iter().map(|i| i.id).filter(|id| before.iter().any(|b| b.id == *id)).collect();
            let kept_before: Vec<i64> =
                before.iter().map(|b| b.id).filter(|id| items.iter().any(|i| i.id == *id)).collect();
            if kept_now != kept_before {
                let list: Vec<Value> = items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| json!({"sceneItemId": it.id, "sceneItemIndex": i}))
                    .collect();
                ev.push((
                    sub::SCENE_ITEMS,
                    "SceneItemListReindexed",
                    json!({"sceneName": name, "sceneUuid": uuid, "sceneItems": list}),
                ));
            }
        }
        // Transitions.
        if prev.transition != now.transition {
            let uuid =
                self.ws_transitions().into_iter().find(|t| t.0 == now.transition).map(|t| t.1).unwrap_or_default();
            ev.push((
                sub::TRANSITIONS,
                "CurrentSceneTransitionChanged",
                json!({"transitionName": now.transition, "transitionUuid": uuid}),
            ));
        }
        if prev.duration != now.duration {
            ev.push((
                sub::TRANSITIONS,
                "CurrentSceneTransitionDurationChanged",
                json!({"transitionDuration": now.duration}),
            ));
        }
        // Filtres.
        for (uuid, name, filters) in &now.filters {
            let Some((_, _, before)) = prev.filters.iter().find(|p| &p.0 == uuid) else { continue };
            for (idx, f) in filters.iter().enumerate() {
                match before.iter().find(|b| b.uuid == f.uuid) {
                    None => {
                        let mut defaults = Data::new();
                        crate::props_filters::defaults(&f.kind, &mut defaults);
                        ev.push((
                            sub::FILTERS,
                            "SourceFilterCreated",
                            json!({
                                "sourceName": name,
                                "filterName": f.name,
                                "filterKind": f.kind,
                                "filterIndex": idx,
                                "filterSettings": data_json(&f.settings),
                                "defaultFilterSettings": data_json_defaults(&defaults),
                            }),
                        ));
                    }
                    Some(b) => {
                        if b.name != f.name {
                            ev.push((
                                sub::FILTERS,
                                "SourceFilterNameChanged",
                                json!({"sourceName": name, "oldFilterName": b.name, "filterName": f.name}),
                            ));
                        }
                        if b.enabled != f.enabled {
                            ev.push((
                                sub::FILTERS,
                                "SourceFilterEnableStateChanged",
                                json!({"sourceName": name, "filterName": f.name, "filterEnabled": f.enabled}),
                            ));
                        }
                        if b.settings != f.settings {
                            ev.push((
                                sub::FILTERS,
                                "SourceFilterSettingsChanged",
                                json!({"sourceName": name, "filterName": f.name, "filterSettings": data_json(&f.settings)}),
                            ));
                        }
                    }
                }
            }
            for b in before {
                if !filters.iter().any(|f| f.uuid == b.uuid) {
                    ev.push((sub::FILTERS, "SourceFilterRemoved", json!({"sourceName": name, "filterName": b.name})));
                }
            }
            let kept_now: Vec<&str> =
                filters.iter().map(|f| f.uuid.as_str()).filter(|u| before.iter().any(|b| b.uuid == *u)).collect();
            let kept_before: Vec<&str> =
                before.iter().map(|b| b.uuid.as_str()).filter(|u| filters.iter().any(|f| f.uuid == *u)).collect();
            if kept_now != kept_before {
                let list: Vec<Value> = filters
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        json!({"filterEnabled": f.enabled, "filterIndex": i, "filterKind": f.kind, "filterName": f.name, "filterSettings": data_json(&f.settings)})
                    })
                    .collect();
                ev.push((sub::FILTERS, "SourceFilterListReindexed", json!({"sourceName": name, "filters": list})));
            }
        }
        self.ws_send(ev);
    }

    fn ws_send(&self, ev: Vec<(u64, &str, Value)>) {
        let Some(server) = self.ws.as_ref() else { return };
        for (intent, kind, data) in ev {
            server.broadcast(intent, kind, Some(data));
        }
    }

    /// `ExitStarted`, puis arrêt du serveur.
    pub(crate) fn ws_exit(&mut self) {
        if let Some(s) = self.ws.take() {
            s.broadcast(sub::GENERAL, "ExitStarted", None);
            // Laisse partir l'événement avant la fermeture.
            std::thread::sleep(std::time::Duration::from_millis(50));
            s.stop();
        }
    }

    /// Chargement des réglages au démarrage (`obs_module_load`).
    pub(crate) fn ws_load(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        if self.test {
            return;
        }
        // Au chargement du module seulement, pas à la relecture.
        if self.ws_frames == 0 {
            wslog!(
                "[obs_module_load] you can haz websockets (Version: {} | RPC Version: {})",
                ws::VERSION,
                ws::RPC_VERSION
            );
        }
        let args: Vec<String> = std::env::args().collect();
        let key = |c: &ws::Config| (c.server_enabled, c.server_port, c.auth_required, c.server_password.clone());
        let before = key(&self.ws_cfg);
        self.ws_cfg = ws::Config::load(&dir, &args);
        // Serveur déjà lancé avec les mêmes réglages : les clients restent.
        if let Some(s) = self.ws.as_ref().filter(|_| key(&self.ws_cfg) == before) {
            s.set_alerts(self.ws_cfg.alerts_enabled);
            return;
        }
        // OBS ouvert peut tenir le port : le serveur réessaie à sa fermeture.
        self.obs_open = crate::doc::obs_running(&mut self.obs_sys);
        self.obs_check = Some(std::time::Instant::now());
        self.ws_apply_config();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_d_obs() {
        assert_eq!(output_flags("wasapi_input_capture"), 130);
        assert_eq!(output_flags("ffmpeg_source"), 8327);
        assert_eq!(output_flags("inconnu"), 0);
        assert_eq!(blend_name(BlendType::Multiply), "OBS_BLEND_MULTIPLY");
        assert_eq!(timecode(3_723_004), "01:02:03.004");
        assert_eq!(mul_to_db(1.0), 0.0);
        assert!((db_to_mul(-6.0) - 0.501_187_2).abs() < 1e-6);
    }
}
