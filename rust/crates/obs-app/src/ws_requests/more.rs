//! Suite des requêtes d'obs-websocket : raccourcis, paramètres du profil,
//! service de diffusion, captures d'image, propriétés d'une source, barre
//! de transition, sorties, sous-titres et repères d'enregistrement.

use super::*;
use crate::scripting_lua::LOutput;
use obs_hotkey::{Key, KeyCombination, modifiers};
use obs_properties::{ListValue, PropertyKind};
use std::sync::atomic::Ordering::Relaxed;

/// Formats d'image que ce programme sait écrire.
pub(super) const IMAGE_FORMATS: [&str; 7] = ["bmp", "gif", "jpeg", "jpg", "png", "tga", "webp"];

/// Jetons de compte que `basic.ini` garde à côté des réglages : jamais
/// donnés (obs-websocket les rendrait).
const SECRETS: [&str; 5] = ["Token", "RefreshToken", "CookieId", "ClientSecret", "Key"];

/// `InitBasicConfigDefaults` : valeurs par défaut du profil (« @videos » :
/// le dossier Vidéos de Windows).
const DEFAULTS: &[(&str, &str, &str)] = &[
    ("Output", "Mode", "Simple"),
    ("Stream1", "IgnoreRecommended", "false"),
    ("Stream1", "EnableMultitrackVideo", "false"),
    ("Stream1", "MultitrackVideoMaximumAggregateBitrateAuto", "true"),
    ("Stream1", "MultitrackVideoMaximumVideoTracksAuto", "true"),
    ("SimpleOutput", "FilePath", "@videos"),
    ("SimpleOutput", "RecFormat2", "hybrid_mp4"),
    ("SimpleOutput", "VBitrate", "6000"),
    ("SimpleOutput", "ABitrate", "160"),
    ("SimpleOutput", "UseAdvanced", "false"),
    ("SimpleOutput", "Preset", "veryfast"),
    ("SimpleOutput", "NVENCPreset2", "p5"),
    ("SimpleOutput", "RecQuality", "Stream"),
    ("SimpleOutput", "RecRB", "false"),
    ("SimpleOutput", "RecRBTime", "20"),
    ("SimpleOutput", "RecRBSize", "512"),
    ("SimpleOutput", "RecRBPrefix", "Replay"),
    ("SimpleOutput", "StreamAudioEncoder", "aac"),
    ("SimpleOutput", "RecAudioEncoder", "aac"),
    ("SimpleOutput", "RecTracks", "1"),
    ("AdvOut", "ApplyServiceSettings", "true"),
    ("AdvOut", "UseRescale", "false"),
    ("AdvOut", "TrackIndex", "1"),
    ("AdvOut", "VodTrackIndex", "2"),
    ("AdvOut", "Encoder", "obs_x264"),
    ("AdvOut", "RecType", "Standard"),
    ("AdvOut", "RecFilePath", "@videos"),
    ("AdvOut", "RecFormat2", "hybrid_mp4"),
    ("AdvOut", "RecUseRescale", "false"),
    ("AdvOut", "RecTracks", "1"),
    ("AdvOut", "RecEncoder", "none"),
    ("AdvOut", "FLVTrack", "1"),
    ("AdvOut", "StreamMultiTrackAudioMixes", "1"),
    ("AdvOut", "FFOutputToFile", "true"),
    ("AdvOut", "FFFilePath", "@videos"),
    ("AdvOut", "FFExtension", "mp4"),
    ("AdvOut", "FFVBitrate", "6000"),
    ("AdvOut", "FFVGOPSize", "250"),
    ("AdvOut", "FFUseRescale", "false"),
    ("AdvOut", "FFIgnoreCompat", "false"),
    ("AdvOut", "FFABitrate", "160"),
    ("AdvOut", "FFAudioMixes", "1"),
    ("AdvOut", "Track1Bitrate", "160"),
    ("AdvOut", "Track2Bitrate", "160"),
    ("AdvOut", "Track3Bitrate", "160"),
    ("AdvOut", "Track4Bitrate", "160"),
    ("AdvOut", "Track5Bitrate", "160"),
    ("AdvOut", "Track6Bitrate", "160"),
    ("AdvOut", "RecSplitFileTime", "15"),
    ("AdvOut", "RecSplitFileSize", "2048"),
    ("AdvOut", "RecRB", "false"),
    ("AdvOut", "RecRBTime", "20"),
    ("AdvOut", "RecRBSize", "512"),
    ("Output", "FilenameFormatting", "%CCYY-%MM-%DD %hh-%mm-%ss"),
    ("Output", "DelayEnable", "false"),
    ("Output", "DelaySec", "20"),
    ("Output", "DelayPreserve", "true"),
    ("Output", "Reconnect", "true"),
    ("Output", "RetryDelay", "2"),
    ("Output", "MaxRetries", "25"),
    ("Output", "BindIP", "default"),
    ("Output", "IPFamily", "IPv4+IPv6"),
    ("Output", "NewSocketLoopEnable", "false"),
    ("Output", "LowLatencyEnable", "false"),
    ("Video", "FPSType", "0"),
    ("Video", "FPSCommon", "30"),
    ("Video", "FPSInt", "30"),
    ("Video", "FPSNum", "30"),
    ("Video", "FPSDen", "1"),
    ("Video", "ScaleType", "bicubic"),
    ("Video", "ColorFormat", "NV12"),
    ("Video", "ColorSpace", "709"),
    ("Video", "ColorRange", "Partial"),
    ("Video", "SdrWhiteLevel", "300"),
    ("Video", "HdrNominalPeakLevel", "1000"),
    ("Audio", "MonitoringDeviceId", "default"),
    ("Audio", "MonitoringDeviceName", "Par défaut"),
    ("Audio", "SampleRate", "48000"),
    ("Audio", "ChannelSetup", "Stereo"),
    ("Audio", "MeterDecayRate", "23.53"),
    ("Audio", "PeakMeterType", "0"),
    ("AdvOut", "AudioEncoder", "ffmpeg_aac"),
    ("AdvOut", "RecAudioEncoder", "ffmpeg_aac"),
];

fn default_of(category: &str, name: &str) -> Option<String> {
    let (_, _, v) =
        DEFAULTS.iter().find(|(c, n, _)| c.eq_ignore_ascii_case(category) && n.eq_ignore_ascii_case(name))?;
    Some(if *v == "@videos" { crate::settings_output::default_video_path() } else { (*v).to_owned() })
}

fn output_flags_json(video: bool, encoded: bool, multi: bool, service: bool) -> Value {
    json!({
        "OBS_OUTPUT_AUDIO": true,
        "OBS_OUTPUT_VIDEO": video,
        "OBS_OUTPUT_ENCODED": encoded,
        "OBS_OUTPUT_MULTI_TRACK": multi,
        "OBS_OUTPUT_SERVICE": service,
    })
}

const OUTPUTS: [LOutput; 4] = [LOutput::Stream, LOutput::Record, LOutput::Replay, LOutput::VirtualCam];

/// `TakeSourceScreenshot` : taille de l'image d'après celle de la source
/// et celle demandée (0 : à déduire).
fn shot_size((w, h): (u32, u32), (rw, rh): (u32, u32)) -> (u32, u32) {
    let aspect = f64::from(w) / f64::from(h.max(1));
    match (rw, rh) {
        (0, 0) => (w, h),
        (rw, 0) => (rw, (f64::from(rw) / aspect) as u32),
        (0, rh) => ((f64::from(rh) * aspect) as u32, rh),
        s => s,
    }
}

/// Image écrite dans le format demandé ; `quality` de -1 (choix de Qt, 75
/// en JPEG) à 100.
fn encode_image(img: image::RgbaImage, format: &str, quality: i32) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    let kind = image::ImageFormat::from_extension(format)?;
    if kind == image::ImageFormat::Jpeg {
        let q = if quality < 0 { 75 } else { quality.clamp(1, 100) as u8 };
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q).encode_image(&rgb).ok()?;
    } else if kind == image::ImageFormat::Bmp {
        image::DynamicImage::ImageRgba8(img).to_rgb8().write_to(&mut out, kind).ok()?;
    } else {
        img.write_to(&mut out, kind).ok()?;
    }
    Some(out.into_inner())
}

impl App {
    /// `None` : requête inconnue ici aussi.
    pub(super) fn ws_handle_more(&mut self, req: &Request) -> Option<R<Reply>> {
        Some(match req.kind.as_str() {
            "GetHotkeyList" => {
                let l: Vec<String> = self.hotkeys.hotkeys().iter().map(|h| h.name.to_string()).collect();
                Ok(Reply::data(json!({"hotkeys": l})))
            }
            "TriggerHotkeyByName" => self.ws_hotkey_name(req),
            "TriggerHotkeyByKeySequence" => self.ws_hotkey_keys(req),
            "GetProfileParameter" => self.ws_get_parameter(req),
            "SetProfileParameter" => self.ws_set_parameter(req),
            "SetVideoSettings" => self.ws_set_video(req),
            "GetStreamServiceSettings" => Ok(self.ws_get_service()),
            "SetStreamServiceSettings" => self.ws_set_service(req),
            "SetRecordDirectory" => self.ws_set_record_dir(req),
            "GetCanvasList" => Ok(self.ws_canvases()),
            "GetSourceScreenshot" => self.ws_get_shot(req),
            "SaveSourceScreenshot" => self.ws_save_shot(req),
            "GetSourcePrivateSettings" => self
                .ws_source(req, "canvasUuid", "sourceName", "sourceUuid")
                .map(|s| Reply::data(json!({"sourceSettings": data_json(&s.s.private_settings)}))),
            "SetSourcePrivateSettings" => self.ws_source_private(req),
            "GetSceneItemPrivateSettings" => self
                .ws_item(req, SceneFilter::SceneOrGroup)
                .map(|(_, it, _)| Reply::data(json!({"sceneItemSettings": data_json(&it.private_settings)}))),
            "SetSceneItemPrivateSettings" => self.ws_item_private(req),
            "GetInputPropertiesListPropertyItems" => self.ws_property_items(req),
            "PressInputPropertiesButton" => self.ws_press_button(req),
            "GetCurrentSceneTransitionCursor" => {
                let t = self.video.as_ref().map_or(1.0, |v| v.program_cursor());
                Ok(Reply::data(json!({"transitionCursor": t})))
            }
            "SetTBarPosition" => self.ws_tbar(req),
            "GetOutputList" => Ok(self.ws_outputs()),
            "GetOutputStatus" => self.ws_output_named(req).map(|o| self.ws_output_status(o)),
            "ToggleOutput" => self.ws_output_named(req).map(|o| {
                let on = !self.ws_output_active(o);
                self.ws_output_set(o, on);
                Reply::data(json!({"outputActive": on}))
            }),
            "StartOutput" | "StopOutput" => self.ws_output_named(req).and_then(|o| {
                let on = req.kind == "StartOutput";
                if self.ws_output_active(o) == on {
                    return Err(Reply::code(if on { status::OUTPUT_RUNNING } else { status::OUTPUT_NOT_RUNNING }));
                }
                self.ws_output_set(o, on);
                Ok(Reply::ok())
            }),
            "GetOutputSettings" => self.ws_output_named(req).map(|o| self.ws_output_settings(o)),
            "SetOutputSettings" => self.ws_output_named(req).and_then(|_| {
                req.object("outputSettings", true)?;
                // Les sorties d'ici sont réglées par le profil à chaque
                // démarrage : rien ne garderait ces valeurs.
                Err(Reply::err(
                    status::REQUEST_PROCESSING_FAILED,
                    "This output takes its settings from the profile. Use SetProfileParameter instead.",
                ))
            }),
            "SendStreamCaption" => req.opt_string("captionText", true).and_then(|t| {
                if !self.streaming_active() {
                    return Err(Reply::code(status::OUTPUT_NOT_RUNNING));
                }
                crate::captions::caption_text(&t);
                Ok(Reply::ok())
            }),
            "CreateRecordChapter" => self.ws_chapter(req),
            "OpenInputInteractDialog" => self.ws_input(req).and_then(|s| {
                if !crate::interaction::interactive(&s.s.id) {
                    return Err(Reply::err(
                        status::INVALID_RESOURCE_STATE,
                        "The specified input does not support interaction.",
                    ));
                }
                self.open_interaction(&s.s.uuid);
                Ok(Reply::ok())
            }),
            _ => return None,
        })
    }

    // ---------------------------------------------------- raccourcis

    /// Source à laquelle appartient un raccourci.
    fn hotkey_source(&self, id: obs_hotkey::HotkeyId) -> Option<&str> {
        let scene = self.scene_hk.iter().find(|h| h.ids().contains(&id)).map(|h| h.name.as_str());
        let audio = || {
            let c = self.audio_ctl.iter().find(|c| c.hotkeys.as_ref().is_some_and(|h| h.ids.contains(&id)))?;
            Some(c.name.as_str())
        };
        let source = || self.source_hk.iter().find(|h| h.ids.contains(&id)).map(|h| h.name.as_str());
        scene.or_else(audio).or_else(source)
    }

    fn ws_hotkey_name(&mut self, req: &Request) -> R<Reply> {
        let name = req.string("hotkeyName")?;
        let context = if req.contains("contextName") { req.opt_string("contextName", false)? } else { String::new() };
        let found = self.hotkeys.hotkeys().into_iter().find(|h| {
            h.name == name && (context.is_empty() || self.hotkey_source(h.id).is_none_or(|source| source == context))
        });
        let Some(h) = found else {
            return Err(Reply::err(status::RESOURCE_NOT_FOUND, "No hotkeys were found by that name."));
        };
        self.hotkeys.trigger_routed_callback(h.id, true);
        self.hotkeys.trigger_routed_callback(h.id, false);
        Ok(Reply::ok())
    }

    fn ws_hotkey_keys(&mut self, req: &Request) -> R<Reply> {
        let key = if req.contains("keyId") { Key::from_name(&req.opt_string("keyId", false)?) } else { Key::NONE };
        let mut m = 0;
        if req.contains("keyModifiers") {
            let o = req.opt_object("keyModifiers", true)?;
            for (name, flag) in [
                ("shift", modifiers::SHIFT),
                ("control", modifiers::CONTROL),
                ("alt", modifiers::ALT),
                ("command", modifiers::COMMAND),
            ] {
                if o.get(name).and_then(Value::as_bool) == Some(true) {
                    m |= flag;
                }
            }
        }
        if m == 0 && (key == Key::NONE || !key.is_valid()) {
            return Err(Reply::err(
                status::CANNOT_ACT,
                "Your provided request fields cannot be used to trigger a hotkey.",
            ));
        }
        let combo = KeyCombination::new(m, key);
        for pressed in [false, true, false] {
            self.hotkeys.inject_event(combo, pressed);
        }
        Ok(Reply::ok())
    }

    // -------------------------------------------------------- profil

    fn ws_profile_config(&self) -> R<obs_config::Config> {
        self.profile_ini()
            .and_then(|p| obs_config::Config::open(p, obs_config::OpenType::Always).ok())
            .ok_or_else(|| Reply::code(status::REQUEST_PROCESSING_FAILED))
    }

    /// Profil enregistré, puis relu.
    fn ws_save_profile(&mut self, c: &obs_config::Config) -> R<()> {
        if c.save_safe("tmp", None).is_err() {
            return Err(Reply::err(status::REQUEST_PROCESSING_FAILED, "basic.ini could not be written."));
        }
        if let (Some(dir), Some(folder)) = (self.dir.clone(), self.profile_dir.clone()) {
            self.profile = crate::model::profile(&dir, &folder);
        }
        self.settings = None;
        self.refresh();
        Ok(())
    }

    fn ws_get_parameter(&self, req: &Request) -> R<Reply> {
        let (cat, name) = (req.string("parameterCategory")?, req.string("parameterName")?);
        let c = self.ws_profile_config()?;
        let secret = SECRETS.iter().any(|s| s.eq_ignore_ascii_case(&name));
        let own = c.get_string(&cat, &name).filter(|_| !secret).map(str::to_owned);
        let def = default_of(&cat, &name);
        Ok(Reply::data(json!({
            "parameterValue": own.or_else(|| def.clone()),
            "defaultParameterValue": def,
        })))
    }

    fn ws_set_parameter(&mut self, req: &Request) -> R<Reply> {
        let (cat, name) = (req.string("parameterCategory")?, req.string("parameterName")?);
        let mut c = self.ws_profile_config()?;
        match req.get("parameterValue") {
            Value::Null => {
                if !c.remove_value(&cat, &name) {
                    return Err(Reply::err(
                        status::RESOURCE_NOT_FOUND,
                        "There are no existing instances of that profile parameter.",
                    ));
                }
            }
            Value::String(v) => c.set_string(&cat, &name, v),
            _ => {
                return Err(Reply::err(
                    status::INVALID_REQUEST_FIELD_TYPE,
                    "The field `parameterValue` must be a string.",
                ));
            }
        }
        self.ws_save_profile(&c)?;
        Ok(Reply::ok())
    }

    /// `obs_video_active`
    fn ws_video_active(&self) -> bool {
        self.streaming_active() || self.recording_active() || self.replay_active() || self.vcam_active()
    }

    fn ws_set_video(&mut self, req: &Request) -> R<Reply> {
        if self.ws_video_active() {
            return Err(Reply::err(
                status::OUTPUT_RUNNING,
                "Video settings cannot be changed while an output is active.",
            ));
        }
        let pair = |a: &str, b: &str, min: f64, max: f64| -> R<Option<(u64, u64)>> {
            if !(req.contains(a) && req.contains(b)) {
                return Ok(None);
            }
            Ok(Some((req.opt_number(a, min, max)? as u64, req.opt_number(b, min, max)? as u64)))
        };
        let fps = pair("fpsNumerator", "fpsDenominator", 1.0, f64::INFINITY)?;
        let base = pair("baseWidth", "baseHeight", 8.0, 4096.0)?;
        let out = pair("outputWidth", "outputHeight", 8.0, 4096.0)?;
        if fps.is_none() && base.is_none() && out.is_none() {
            return Err(Reply::err(
                status::MISSING_REQUEST_FIELD,
                "You must specify at least one video-changing pair.",
            ));
        }
        let mut c = self.ws_profile_config()?;
        if let Some((n, d)) = fps {
            c.set_uint("Video", "FPSType", 2);
            c.set_uint("Video", "FPSNum", n);
            c.set_uint("Video", "FPSDen", d);
        }
        for (v, x, y) in [(base, "BaseCX", "BaseCY"), (out, "OutputCX", "OutputCY")] {
            if let Some((w, h)) = v {
                c.set_uint("Video", x, w);
                c.set_uint("Video", y, h);
            }
        }
        self.ws_save_profile(&c)?;
        Ok(Reply::ok())
    }

    fn ws_set_record_dir(&mut self, req: &Request) -> R<Reply> {
        if self.recording_active() {
            return Err(Reply::code(status::OUTPUT_RUNNING));
        }
        let dir = req.string("recordDirectory")?;
        let mut c = self.ws_profile_config()?;
        c.set_string("AdvOut", "RecFilePath", &dir);
        c.set_string("SimpleOutput", "FilePath", &dir);
        self.ws_save_profile(&c)?;
        Ok(Reply::ok())
    }

    fn ws_service(&self) -> (String, Data) {
        let d = self
            .profile_ini()
            .and_then(|p| Data::from_json_file_safe(p.with_file_name("service.json"), Some("bak")).ok())
            .unwrap_or_default();
        let kind = d.get_string("type");
        let kind = if kind.is_empty() { "rtmp_common" } else { kind };
        (kind.to_owned(), d.get_obj("settings").cloned().unwrap_or_default())
    }

    fn ws_get_service(&self) -> Reply {
        let (kind, s) = self.ws_service();
        Reply::data(json!({"streamServiceType": kind, "streamServiceSettings": data_json_defaults(&s)}))
    }

    fn ws_set_service(&mut self, req: &Request) -> R<Reply> {
        if self.streaming_active() {
            return Err(Reply::err(
                status::OUTPUT_RUNNING,
                "You cannot change stream service settings while streaming.",
            ));
        }
        let kind = req.string("streamServiceType")?;
        let asked = json_data(&req.object("streamServiceSettings", false)?);
        if !["rtmp_common", "rtmp_custom", "whip_custom"].contains(&kind.as_str()) {
            return Err(Reply::err(
                status::RESOURCE_CREATION_FAILED,
                "Failed to create the stream service with the requested streamServiceType. It may be an invalid type.",
            ));
        }
        let (current, mut settings) = self.ws_service();
        if current == kind {
            settings.apply(&asked);
        } else {
            settings = asked;
        }
        let path = self.profile_ini().ok_or_else(|| Reply::code(status::REQUEST_PROCESSING_FAILED))?;
        let mut d = Data::new();
        d.set_string("type", &kind);
        d.set_obj("settings", settings);
        if d.save_json_safe(path.with_file_name("service.json"), "tmp", Some("bak")).is_err() {
            return Err(Reply::err(status::REQUEST_PROCESSING_FAILED, "service.json could not be written."));
        }
        // La page Stream des paramètres relit le fichier.
        self.settings = None;
        Ok(Reply::ok())
    }

    // ------------------------------------------------------ canevas

    fn ws_canvases(&self) -> Reply {
        let video = |base: Option<(u32, u32)>, out: Option<(u32, u32)>| {
            let fps = self.profile.as_ref().map(|p| p.fps_frac);
            json!({
                "fpsNumerator": fps.map(|f| f.0),
                "fpsDenominator": fps.map(|f| f.1),
                "baseWidth": base.map(|s| s.0),
                "baseHeight": base.map(|s| s.1),
                "outputWidth": out.map(|s| s.0),
                "outputHeight": out.map(|s| s.1),
            })
        };
        let one = |name: &str, uuid: &str, flags: i64, v: Value| {
            let f = |bit: i64| flags & (1 << bit) != 0;
            json!({
                "canvasName": name,
                "canvasUuid": uuid,
                "canvasFlags": {
                    "MAIN": f(0), "ACTIVATE": f(1), "MIX_AUDIO": f(2), "SCENE_REF": f(3), "EPHEMERAL": f(4),
                },
                "canvasVideoSettings": v,
            })
        };
        let p = self.profile.as_ref();
        let main = video(p.map(|p| p.base), p.map(|p| p.output));
        let mut list = vec![one(MAIN_CANVAS_NAME, MAIN_CANVAS_UUID, 0b1111, main)];
        if let Ok(l) = &self.loaded {
            for (c, _) in &l.canvases {
                let size = Some((c.size.width, c.size.height));
                list.push(one(&c.name, &c.uuid, c.flags, video(size, size)));
            }
        }
        Reply::data(json!({"canvases": list}))
    }

    // ----------------------------------------------- captures d'image

    /// Source et image demandées (`GetSourceScreenshot`), encodée.
    fn ws_shot(&mut self, req: &Request, src: &Src, format: &str) -> R<Vec<u8>> {
        let opt = |k: &str, min: f64, max: f64, none: f64| -> R<f64> {
            if req.contains(k) { req.opt_number(k, min, max) } else { Ok(none) }
        };
        let asked = (opt("imageWidth", 8.0, 4096.0, 0.0)? as u32, opt("imageHeight", 8.0, 4096.0, 0.0)? as u32);
        let quality = opt("imageCompressionQuality", -1.0, 100.0, -1.0)? as i32;
        let fail = |m: &str| Reply::err(status::REQUEST_PROCESSING_FAILED, m);
        let shot = match (&self.loaded, self.video.as_mut()) {
            (Ok(l), Some(v)) => v.source_rgba(l, &src.s.uuid),
            _ => None,
        };
        let img = shot
            .filter(|(w, h, _)| *w > 0 && *h > 0)
            .and_then(|(w, h, px)| image::RgbaImage::from_raw(w, h, px))
            .ok_or_else(|| fail("Failed to render screenshot."))?;
        let (w, h) = shot_size(img.dimensions(), asked);
        let img = if (w, h) == img.dimensions() || w == 0 || h == 0 {
            img
        } else {
            image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
        };
        encode_image(img, format, quality).ok_or_else(|| fail("Failed to encode screenshot."))
    }

    /// `AcquireSource` et format d'image d'une capture.
    fn ws_shot_source(&self, req: &Request) -> R<(Src, String)> {
        let s = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        let f = req.string("imageFormat")?;
        if s.ty == Ty::Filter {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The specified source is not an input or a scene."));
        }
        if !IMAGE_FORMATS.contains(&f.as_str()) {
            return Err(Reply::err(
                status::INVALID_REQUEST_FIELD,
                "Your specified image format is invalid or not supported by this system.",
            ));
        }
        Ok((s, f))
    }

    fn ws_get_shot(&mut self, req: &Request) -> R<Reply> {
        use base64::Engine as _;
        let (s, f) = self.ws_shot_source(req)?;
        let bytes = self.ws_shot(req, &s, &f)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(Reply::data(json!({"imageData": format!("data:image/{f};base64,{b64}")})))
    }

    fn ws_save_shot(&mut self, req: &Request) -> R<Reply> {
        let (s, f) = self.ws_shot_source(req)?;
        let path = std::path::PathBuf::from(req.string("imageFilePath")?);
        if !path.parent().is_some_and(std::path::Path::is_dir) {
            return Err(Reply::err(status::RESOURCE_NOT_FOUND, "The directory for your file path does not exist."));
        }
        let bytes = self.ws_shot(req, &s, &f)?;
        std::fs::write(path, bytes)
            .map_err(|_| Reply::err(status::REQUEST_PROCESSING_FAILED, "Failed to save screenshot."))?;
        Ok(Reply::ok())
    }

    // ------------------------------------------- réglages et propriétés

    fn ws_source_private(&mut self, req: &Request) -> R<Reply> {
        let s = self.ws_source(req, "canvasUuid", "sourceName", "sourceUuid")?;
        let d = json_data(&req.object("sourceSettings", true)?);
        if let Some(doc) = self.doc.as_mut() {
            doc.edit_source_quiet(&s.s.uuid, |x| x.private_settings.apply(&d));
        }
        self.refresh();
        Ok(Reply::ok())
    }

    fn ws_item_private(&mut self, req: &Request) -> R<Reply> {
        let (scene, it, _) = self.ws_item(req, SceneFilter::SceneOrGroup)?;
        let d = json_data(&req.object("sceneItemSettings", true)?);
        if let Some(doc) = self.doc.as_mut() {
            doc.edit_item_quiet(&scene.s.name, it.id, |x| x.private_settings.apply(&d));
        }
        self.refresh();
        Ok(Reply::ok())
    }

    /// Propriétés d'une entrée, et celle demandée.
    fn ws_property(&self, req: &Request) -> R<(Src, obs_properties::Property)> {
        let s = self.ws_input(req)?;
        let name = req.string("propertyName")?;
        let base = self.profile.as_ref().map_or((1920, 1080), |p| p.base);
        let p = crate::props::build(&s.s.versioned_id, &s.s.settings, base)
            .and_then(|(p, _)| p.get(&name).cloned())
            .ok_or_else(|| Reply::err(status::RESOURCE_NOT_FOUND, "Unable to find a property by that name."))?;
        Ok((s, p))
    }

    fn ws_property_items(&self, req: &Request) -> R<Reply> {
        let (_, p) = self.ws_property(req)?;
        let PropertyKind::List(list) = p.kind() else {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The property found is not a list."));
        };
        let items: Vec<Value> = list
            .items
            .iter()
            .map(|i| {
                let value = match &i.value {
                    ListValue::Int(v) => json!(v),
                    ListValue::Float(v) => json!(v),
                    ListValue::String(v) => json!(v.as_ref().map_or("", |s| s.as_str())),
                    ListValue::Bool(_) => Value::Null,
                };
                json!({
                    "itemName": i.name.as_ref().map(|s| s.as_str()),
                    "itemEnabled": !i.disabled,
                    "itemValue": value,
                })
            })
            .collect();
        Ok(Reply::data(json!({"propertyItems": items})))
    }

    fn ws_press_button(&mut self, req: &Request) -> R<Reply> {
        let (s, p) = self.ws_property(req)?;
        if !matches!(p.kind(), PropertyKind::Button(_)) {
            return Err(Reply::err(status::INVALID_RESOURCE_TYPE, "The property found is not a button."));
        }
        if !p.enabled() {
            return Err(Reply::err(status::INVALID_RESOURCE_STATE, "The property item found is not enabled."));
        }
        if let Some((key, edit)) = self.property_button(&s.s.uuid, p.name()) {
            let changed = self
                .doc
                .as_mut()
                .is_some_and(|d| d.edit_source_quiet(&s.s.uuid, |x| crate::props::apply(&mut x.settings, &key, edit)));
            if changed {
                self.refresh();
            }
        }
        Ok(Reply::ok())
    }

    // ------------------------------------------------- transitions

    fn ws_tbar(&mut self, req: &Request) -> R<Reply> {
        if !self.studio {
            return Err(Reply::code(status::STUDIO_MODE_NOT_ACTIVE));
        }
        let position = req.number("position", 0.0, 1.0)?;
        let release = if req.contains("release") { req.opt_bool("release")? } else { true };
        self.tbar = ((position * 1024.0).round() as i32).min(1023);
        self.tbar_changed(self.tbar);
        if release {
            self.tbar_released();
        }
        Ok(Reply::ok())
    }

    // ----------------------------------------------------- sorties

    fn ws_output_active(&self, o: LOutput) -> bool {
        match o {
            LOutput::Stream => self.streaming_active(),
            LOutput::Record => self.recording_active(),
            LOutput::Replay => self.replay_active(),
            LOutput::VirtualCam => self.vcam_active(),
        }
    }

    /// Sorties que l'interface d'OBS aurait créées.
    fn ws_output_list(&self) -> Vec<LOutput> {
        OUTPUTS
            .into_iter()
            .filter(|o| match o {
                LOutput::Stream => self.profile.is_some(),
                LOutput::Record => self.profile.is_some(),
                LOutput::Replay => self.replay_available() || self.replay_active(),
                LOutput::VirtualCam => self.vcam_enabled(),
            })
            .collect()
    }

    fn ws_outputs(&self) -> Reply {
        let list: Vec<Value> = self
            .ws_output_list()
            .into_iter()
            .map(|o| {
                let (name, kind) = self.script_output_names(o);
                let active = self.ws_output_active(o);
                let (w, h) = match &self.profile {
                    Some(p) if active => p.output,
                    _ => (0, 0),
                };
                let cam = o == LOutput::VirtualCam;
                json!({
                    "outputName": name,
                    "outputKind": kind,
                    "outputWidth": w,
                    "outputHeight": h,
                    "outputActive": active,
                    "outputFlags": output_flags_json(true, !cam, !cam, o == LOutput::Stream),
                })
            })
            .collect();
        Reply::data(json!({"outputs": list}))
    }

    /// `AcquireOutput`
    fn ws_output_named(&self, req: &Request) -> R<LOutput> {
        let name = req.string("outputName")?;
        self.ws_output_list().into_iter().find(|o| self.script_output_names(*o).0 == name).ok_or_else(|| {
            Reply::err(status::RESOURCE_NOT_FOUND, format!("No output was found with the name `{name}`."))
        })
    }

    fn ws_output_set(&mut self, o: LOutput, on: bool) {
        match (o, on) {
            (LOutput::Stream, true) => self.start_streaming(),
            (LOutput::Stream, false) => self.stop_streaming(false),
            (LOutput::Record, true) => self.start_recording(),
            (LOutput::Record, false) => self.stop_recording(),
            (LOutput::Replay, true) => self.start_replay(),
            (LOutput::Replay, false) => self.stop_replay(),
            (LOutput::VirtualCam, true) => self.start_vcam(),
            (LOutput::VirtualCam, false) => self.stop_vcam(),
        }
    }

    fn ws_output_status(&self, o: LOutput) -> Reply {
        if o == LOutput::Stream {
            return self.ws_stream_status();
        }
        let r = self.rec_ui.rec.as_ref().filter(|_| o == LOutput::Record);
        let frames = r.map_or(0, |r| r.stats.frames.load(Relaxed));
        let ms = r.map_or(0, |r| {
            let (n, d) = r.plan.canvas.fps;
            frames * 1000 * u64::from(d) / u64::from(n.max(1))
        });
        Reply::data(json!({
            "outputActive": self.ws_output_active(o),
            "outputReconnecting": false,
            "outputTimecode": timecode(ms),
            "outputDuration": ms,
            "outputCongestion": 0.0,
            "outputBytes": if r.is_some() { self.rec_ui.total_bytes() } else { 0 },
            "outputSkippedFrames": 0,
            "outputTotalFrames": frames,
        }))
    }

    /// Réglages de la sortie (le fichier écrit ; rien pour les autres, la
    /// clé de diffusion n'y est jamais).
    fn ws_output_settings(&self, o: LOutput) -> Reply {
        let path = match o {
            LOutput::Record => self.rec_ui.rec.as_ref().map(|r| r.plan.spec.url.clone()),
            _ => None,
        };
        let mut m = Map::new();
        if let Some(p) = path {
            m.insert("path".into(), p.into());
        }
        Reply::data(json!({"outputSettings": m}))
    }

    /// `CreateRecordChapter`
    fn ws_chapter(&mut self, req: &Request) -> R<Reply> {
        let name = if req.contains("chapterName") { req.opt_string("chapterName", false)? } else { String::new() };
        if !self.recording_active() {
            return Err(Reply::code(status::OUTPUT_NOT_RUNNING));
        }
        if !self.add_marker(Some(name.as_str()).filter(|n| !n.is_empty())) {
            return Err(Reply::err(
                status::REQUEST_PROCESSING_FAILED,
                "Verify that the output being used supports chapter markers.",
            ));
        }
        Ok(Reply::ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taille_et_format_des_captures() {
        assert_eq!(shot_size((1920, 1080), (0, 0)), (1920, 1080));
        assert_eq!(shot_size((1920, 1080), (640, 0)), (640, 360));
        assert_eq!(shot_size((1920, 1080), (0, 360)), (640, 360));
        assert_eq!(shot_size((1920, 1080), (100, 100)), (100, 100));
        for f in IMAGE_FORMATS {
            let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 10, 10, 255]));
            let b = encode_image(img, f, -1).unwrap_or_else(|| panic!("format {f}"));
            let kind = image::ImageFormat::from_extension(f).unwrap();
            assert_eq!(image::load_from_memory_with_format(&b, kind).unwrap().width(), 8, "{f}");
        }
    }

    #[test]
    fn valeurs_par_defaut_du_profil() {
        assert_eq!(default_of("Output", "Mode").as_deref(), Some("Simple"));
        assert_eq!(default_of("Video", "FPSCommon").as_deref(), Some("30"));
        assert_eq!(default_of("Video", "Inconnu"), None);
        assert!(!default_of("SimpleOutput", "FilePath").unwrap().starts_with('@'));
    }
}
