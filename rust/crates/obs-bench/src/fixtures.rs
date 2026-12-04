//! Données de test déterministes, construites sur le modèle de vrais fichiers
//! d'OBS (mêmes clés, mêmes types, mêmes profondeurs), sans donnée personnelle.

use obs_data::{Data, DataArray, Vec2};

/// Générateur pseudo-aléatoire simple et reproductible.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn range(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn float(&mut self) -> f64 {
        (self.next() % 1_000_000) as f64 / 1_000_000.0
    }
}

fn uuid(rng: &mut Lcg) -> String {
    let a = rng.next();
    let b = rng.next();
    let c = rng.next();
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a & 0xffff_ffff,
        b & 0xffff,
        (b >> 16) & 0xfff,
        0x8000 | (c & 0x3fff),
        (c >> 14) * 0x1000 + (a >> 20)
    )
}

const KINDS: [&str; 8] = [
    "image_source",
    "ffmpeg_source",
    "browser_source",
    "text_gdiplus",
    "dshow_input",
    "wasapi_input_capture",
    "game_capture",
    "color_source",
];

fn source_settings(kind: &str, i: usize, rng: &mut Lcg) -> Data {
    let mut s = Data::new();
    match kind {
        "image_source" => {
            s.set_string("file", &format!("C:/Users/streamer/Images/overlay_{i}.png"));
            s.set_bool("unload", false);
        }
        "ffmpeg_source" => {
            s.set_string("local_file", &format!("C:/Users/streamer/Videos/clip_{i}.mp4"));
            s.set_bool("looping", true);
            s.set_bool("restart_on_activate", rng.range(2) == 0);
            s.set_int("speed_percent", 100);
            s.set_bool("hw_decode", true);
        }
        "browser_source" => {
            s.set_string("url", &format!("https://widgets.example.com/alert-box/v3/{:016x}", rng.next()));
            s.set_int("width", 800 + rng.range(4) as i64 * 160);
            s.set_int("height", 600);
            s.set_int("fps", 60);
            s.set_bool("reroute_audio", true);
            s.set_bool("shutdown", true);
            s.set_string("css", "body { background-color: rgba(0, 0, 0, 0); margin: 0px auto; overflow: hidden; }");
        }
        "text_gdiplus" => {
            s.set_string("text", &format!("Dernier abonné : spectateur_{i} — merci pour le soutien !"));
            let mut font = Data::new();
            font.set_string("face", "Montserrat");
            font.set_string("style", "Bold");
            font.set_int("size", 48 + rng.range(5) as i64 * 8);
            font.set_int("flags", 1);
            s.set_obj("font", font);
            s.set_int("color", 0xFFFF_FFFF);
            s.set_bool("outline", true);
            s.set_int("outline_size", 4);
            s.set_double("opacity", 100.0);
        }
        "dshow_input" => {
            s.set_string(
                "video_device_id",
                &format!("Webcam HD {i}:\\\\?\\usb#vid_046d&pid_085e&mi_00#{:x}", rng.next()),
            );
            s.set_int("res_type", 1);
            s.set_string("resolution", "1920x1080");
            s.set_int("frame_interval", 166_666);
            s.set_int("video_format", 0);
            s.set_bool("active", true);
        }
        "wasapi_input_capture" => {
            s.set_string("device_id", &format!("{{0.0.1.00000000}}.{{{}}}", uuid(rng)));
            s.set_bool("use_device_timing", false);
        }
        "game_capture" => {
            s.set_string("capture_mode", "window");
            s.set_string("window", &format!("Jeu {i}:UnrealWindow:Game-Win64-Shipping.exe"));
            s.set_bool("capture_cursor", true);
            s.set_bool("allow_transparency", false);
            s.set_bool("limit_framerate", false);
        }
        _ => {
            s.set_int("color", 0xFF20_2020 + rng.range(255) as i64);
            s.set_int("width", 1920);
            s.set_int("height", 1080);
        }
    }
    s
}

fn hotkeys(kind: &str) -> Data {
    let mut h = Data::new();
    if kind.contains("input") || kind == "ffmpeg_source" {
        for name in ["libobs.mute", "libobs.unmute", "libobs.push-to-mute", "libobs.push-to-talk"] {
            h.set_array(name, DataArray::new());
        }
    }
    let mut key = Data::new();
    key.set_string("key", "OBS_KEY_F5");
    key.set_bool("control", true);
    h.set_array("libobs.show_scene_item", std::iter::once(key).collect());
    h
}

fn source(name: &str, kind: &str, settings: Data, rng: &mut Lcg) -> Data {
    let mut s = Data::new();
    s.set_int("prev_ver", 553_648_130);
    s.set_string("name", name);
    s.set_string("uuid", &uuid(rng));
    s.set_string("id", kind);
    s.set_string("versioned_id", if kind == "text_gdiplus" { "text_gdiplus_v3" } else { kind });
    s.set_obj("settings", settings);
    s.set_int("mixers", 255);
    s.set_int("sync", 0);
    s.set_int("flags", 0);
    s.set_double("volume", 1.0 - rng.range(10) as f64 * 0.05);
    s.set_double("balance", 0.5);
    s.set_bool("enabled", true);
    s.set_bool("muted", rng.range(8) == 0);
    s.set_bool("push-to-mute", false);
    s.set_int("push-to-mute-delay", 0);
    s.set_bool("push-to-talk", false);
    s.set_int("push-to-talk-delay", 0);
    s.set_obj("hotkeys", hotkeys(kind));
    s.set_int("deinterlace_mode", 0);
    s.set_int("deinterlace_field_order", 0);
    s.set_int("monitoring_type", 0);
    s.set_bool("monitoring_enabled", false);
    s.set_obj("private_settings", Data::new());
    s
}

fn filter(kind: &str, name: &str, rng: &mut Lcg) -> Data {
    let mut settings = Data::new();
    match kind {
        "noise_suppress_filter_v2" => settings.set_string("method", "rnnoise"),
        "compressor_filter" => {
            settings.set_double("ratio", 4.0);
            settings.set_double("threshold", -18.0);
            settings.set_int("attack_time", 6);
            settings.set_int("release_time", 60);
        }
        _ => {
            settings.set_double("brightness", rng.float() * 0.2 - 0.1);
            settings.set_double("contrast", rng.float() * 0.4 - 0.2);
            settings.set_double("saturation", rng.float() * 0.6 - 0.3);
        }
    }
    source(name, kind, settings, rng)
}

fn scene_item(id: i64, src: &Data, rng: &mut Lcg) -> Data {
    let mut it = Data::new();
    let (w, h) = (1920.0_f32, 1080.0_f32);
    let pos = Vec2::new((rng.range(1920) as f32 * 2.0).floor() / 2.0, (rng.range(1080) as f32 * 2.0).floor() / 2.0);
    let scale = (rng.range(100) as f32 + 20.0) / 100.0;
    let pos_rel = Vec2::new((2.0 * pos.x - w) / h, 2.0 * pos.y / h - 1.0);

    it.set_string("name", src.get_string("name"));
    it.set_string("source_uuid", src.get_string("uuid"));
    it.set_bool("visible", rng.range(6) != 0);
    it.set_bool("locked", rng.range(4) == 0);
    it.set_double("rot", 0.0);
    it.set_vec2("scale_ref", Vec2::new(w, h));
    it.set_int("align", 5);
    it.set_int("bounds_type", 0);
    it.set_int("bounds_align", 0);
    it.set_bool("bounds_crop", false);
    for k in ["crop_left", "crop_top", "crop_right", "crop_bottom"] {
        it.set_int(k, 0);
    }
    it.set_int("id", id);
    it.set_bool("group_item_backup", false);
    it.set_vec2("pos", pos);
    it.set_vec2("pos_rel", pos_rel);
    it.set_vec2("scale", Vec2::new(scale, scale));
    it.set_vec2("scale_rel", Vec2::new(scale, scale));
    it.set_vec2("bounds", Vec2::new(0.0, 0.0));
    it.set_vec2("bounds_rel", Vec2::new(0.0, 0.0));
    it.set_string("scale_filter", "disable");
    it.set_string("blend_method", "default");
    it.set_string("blend_type", "normal");
    let mut tr = Data::new();
    tr.set_int("duration", 300);
    it.set_obj("show_transition", tr.clone());
    it.set_obj("hide_transition", tr);
    it.set_obj("private_settings", Data::new());
    it
}

/// Collection de scènes : `sources` sources (dont des filtres) et `scenes`
/// scènes de `items` éléments, au format exact d'OBS.
pub fn scene_collection(sources: usize, scenes: usize, items: usize) -> Data {
    let mut rng = Lcg(0x0b5_0b5_0b5);
    let mut all = DataArray::new();
    for i in 0..sources {
        let kind = KINDS[i % KINDS.len()];
        let mut s = source(&format!("{kind} {i}"), kind, source_settings(kind, i, &mut rng), &mut rng);
        if i % 3 == 0 {
            let f: DataArray = [
                filter("color_filter_v2", "Correction colorimétrique", &mut rng),
                filter("noise_suppress_filter_v2", "Suppression du bruit", &mut rng),
                filter("compressor_filter", "Compresseur", &mut rng),
            ]
            .into_iter()
            .collect();
            s.set_array("filters", f);
        }
        all.push(s);
    }

    let mut order = DataArray::new();
    let mut scene_sources = Vec::new();
    for sc in 0..scenes {
        let mut array = DataArray::new();
        for id in 1..=items {
            let src = all.get(rng.range(sources as u64) as usize).unwrap().clone();
            array.push(scene_item(id as i64, &src, &mut rng));
        }
        let mut settings = Data::new();
        settings.set_int("id_counter", items as i64);
        settings.set_bool("custom_size", false);
        settings.set_array("items", array);
        let name = format!("Scène {sc}");
        let mut entry = Data::new();
        entry.set_string("name", &name);
        order.push(entry);
        scene_sources.push(source(&name, "scene", settings, &mut rng));
    }
    for s in scene_sources {
        all.push(s);
    }

    let mut root = Data::new();
    root.set_string("name", "Collection de test");
    root.set_array("sources", all);
    root.set_array("groups", DataArray::new());
    root.set_array("scene_order", order);
    root.set_string("current_scene", "Scène 0");
    root.set_string("current_program_scene", "Scène 0");
    root.set_string("current_transition", "Fondu");
    root.set_int("transition_duration", 300);
    let mut res = Data::new();
    res.set_int("x", 1920);
    res.set_int("y", 1080);
    root.set_obj("resolution", res);
    root.set_int("version", 2);
    root
}

/// Petit objet de réglages, comme les réglages d'un encodeur ou d'une source.
pub fn small_settings() -> Data {
    let mut d = Data::new();
    d.set_string("rate_control", "CBR");
    d.set_int("bitrate", 6000);
    d.set_int("keyint_sec", 2);
    d.set_string("preset", "p5");
    d.set_string("profile", "high");
    d.set_bool("psycho_aq", true);
    d.set_double("lookahead_frames", 20.0);
    let mut extra = Data::new();
    extra.set_string("tune", "hq");
    extra.set_string("multipass", "qres");
    d.set_obj("advanced", extra);
    d
}

/// Fichier `basic.ini` réaliste d'un profil.
pub fn basic_ini() -> String {
    let mut out = String::new();
    let sections: [(&str, &[(&str, &str)]); 8] = [
        ("General", &[("Name", "Profil de test"), ("ConfigVersion", "2")]),
        (
            "Video",
            &[
                ("BaseCX", "1920"),
                ("BaseCY", "1080"),
                ("OutputCX", "1920"),
                ("OutputCY", "1080"),
                ("FPSType", "0"),
                ("FPSCommon", "60"),
                ("ScaleType", "lanczos"),
                ("ColorFormat", "NV12"),
                ("ColorSpace", "709"),
                ("ColorRange", "Partial"),
                ("SdrWhiteLevel", "300"),
                ("HdrNominalPeakLevel", "1000"),
            ],
        ),
        (
            "Audio",
            &[
                ("SampleRate", "48000"),
                ("ChannelSetup", "Stereo"),
                ("MeterDecayRate", "23.53"),
                ("PeakMeterType", "0"),
                ("MonitoringDeviceId", "default"),
                ("MonitoringDeviceName", "Par défaut"),
            ],
        ),
        (
            "Output",
            &[
                ("Mode", "Advanced"),
                ("FilenameFormatting", "%CCYY-%MM-%DD %hh-%mm-%ss"),
                ("DelayEnable", "false"),
                ("Reconnect", "true"),
                ("RetryDelay", "2"),
                ("MaxRetries", "25"),
            ],
        ),
        (
            "SimpleOutput",
            &[
                ("FilePath", "C:\\\\Users\\\\streamer\\\\Videos"),
                ("RecFormat2", "mkv"),
                ("VBitrate", "6000"),
                ("ABitrate", "160"),
                ("Preset", "veryfast"),
                ("StreamEncoder", "nvenc"),
                ("RecQuality", "Stream"),
                ("RecRB", "false"),
                ("RecRBTime", "20"),
            ],
        ),
        (
            "AdvOut",
            &[
                ("TrackIndex", "1"),
                ("RecType", "Standard"),
                ("RecFilePath", "C:\\\\Users\\\\streamer\\\\Videos"),
                ("RecFormat2", "hybrid_mp4"),
                ("RecTracks", "1"),
                ("FLVTrack", "1"),
                ("FFOutputToFile", "true"),
                ("FFFormat", ""),
                ("FFVBitrate", "2500"),
                ("FFVGOPSize", "250"),
                ("FFUseRescale", "false"),
                ("FFIgnoreCompat", "false"),
                ("FFABitrate", "160"),
                ("FFAudioMixes", "1"),
                ("Track1Bitrate", "160"),
                ("Track2Bitrate", "160"),
                ("Track3Bitrate", "160"),
                ("Track4Bitrate", "160"),
                ("Track5Bitrate", "160"),
                ("Track6Bitrate", "160"),
                ("RecSplitFileTime", "15"),
                ("RecSplitFileSize", "2048"),
                ("RecRB", "false"),
                ("RecRBTime", "20"),
                ("RecRBSize", "512"),
                ("AudioEncoder", "ffmpeg_aac"),
                ("RecAudioEncoder", "ffmpeg_aac"),
                ("Encoder", "obs_nvenc_h264_tex"),
                ("RecEncoder", "none"),
            ],
        ),
        (
            "Stream1",
            &[
                ("IgnoreRecommended", "false"),
                ("EnableMultitrackVideo", "false"),
                ("MultitrackVideoMaximumAggregateBitrateAuto", "true"),
            ],
        ),
        (
            "Panels",
            &[
                ("CookieId", "C0FFEE0123456789"),
                (
                    "DockState",
                    "AAAA/wAAAAD9AAAAAQAAAAMAAAeAAAAA+fwBAAAABfsAAAAUAHMAYwBlAG4AZQBzAEQAbwBjAGsBAAAAAAAAAPoAAACgAP///w==",
                ),
            ],
        ),
    ];
    for (i, (name, items)) in sections.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!("[{name}]\n"));
        for (k, v) in *items {
            out.push_str(&format!("{k}={v}\n"));
        }
    }
    out
}

/// Clés lues dans [`basic_ini`] pendant le banc d'essai « lookup ».
pub const INI_LOOKUPS: [(&str, &str); 12] = [
    ("Video", "BaseCX"),
    ("Video", "BaseCY"),
    ("Video", "FPSCommon"),
    ("Audio", "SampleRate"),
    ("Output", "Mode"),
    ("AdvOut", "Encoder"),
    ("AdvOut", "Track1Bitrate"),
    ("AdvOut", "RecFormat2"),
    ("SimpleOutput", "VBitrate"),
    ("Stream1", "IgnoreRecommended"),
    ("Output", "Absent"),
    ("Inconnue", "Clé"),
];

// ------------------------------------------------------------ callback/

/// Signaux d'une source (`source_signals` dans `libobs/obs-source.c`).
pub const SOURCE_SIGNALS: [&str; 40] = [
    "void destroy(ptr source)",
    "void remove(ptr source)",
    "void update(ptr source)",
    "void save(ptr source)",
    "void load(ptr source)",
    "void activate(ptr source)",
    "void deactivate(ptr source)",
    "void show(ptr source)",
    "void hide(ptr source)",
    "void mute(ptr source, bool muted)",
    "void push_to_mute_changed(ptr source, bool enabled)",
    "void push_to_mute_delay(ptr source, int delay)",
    "void push_to_talk_changed(ptr source, bool enabled)",
    "void push_to_talk_delay(ptr source, int delay)",
    "void enable(ptr source, bool enabled)",
    "void rename(ptr source, string new_name, string prev_name)",
    "void volume(ptr source, in out float volume)",
    "void update_properties(ptr source)",
    "void update_flags(ptr source, int flags)",
    "void audio_sync(ptr source, int out int offset)",
    "void audio_balance(ptr source, in out float balance)",
    "void audio_mixers(ptr source, in out int mixers)",
    "void audio_monitoring(ptr source, int type)",
    "void monitor(ptr source, bool monitor)",
    "void audio_activate(ptr source)",
    "void audio_deactivate(ptr source)",
    "void filter_add(ptr source, ptr filter)",
    "void filter_remove(ptr source, ptr filter)",
    "void reorder_filters(ptr source)",
    "void transition_start(ptr source)",
    "void transition_video_stop(ptr source)",
    "void transition_stop(ptr source)",
    "void media_play(ptr source)",
    "void media_pause(ptr source)",
    "void media_restart(ptr source)",
    "void media_stopped(ptr source)",
    "void media_next(ptr source)",
    "void media_previous(ptr source)",
    "void media_started(ptr source)",
    "void media_ended(ptr source)",
];

/// Toutes les déclarations de signaux et de procédures écrites en dur dans
/// le code d'OBS (libobs, plugins, interface), triées et sans doublon.
pub fn real_declarations() -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut out = std::collections::BTreeSet::new();
    for dir in ["libobs", "plugins", "frontend", "shared", "UI", "deps"] {
        scan_dir(&root.join(dir), &mut out);
    }
    out.into_iter().collect()
}

fn scan_dir(dir: &std::path::Path, out: &mut std::collections::BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            scan_dir(&path, out);
        } else if matches!(path.extension().and_then(|x| x.to_str()), Some("c" | "h" | "cpp" | "hpp"))
            && let Ok(text) = std::fs::read(&path)
        {
            for line in String::from_utf8_lossy(&text).lines() {
                let mut rest = line;
                while let Some(start) = rest.find('"') {
                    let after = &rest[start + 1..];
                    let Some(end) = after.find('"') else { break };
                    let lit = &after[..end];
                    if looks_like_decl(lit) {
                        out.insert(lit.to_owned());
                    }
                    rest = &after[end + 1..];
                }
            }
        }
    }
}

fn looks_like_decl(s: &str) -> bool {
    let Some((ty, rest)) = s.split_once(' ') else { return false };
    matches!(ty, "void" | "int" | "bool" | "float" | "ptr" | "string")
        && rest.ends_with(')')
        && rest.find('(').is_some_and(|i| i > 0 && rest[..i].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// Variantes abîmées des déclarations réelles (suppressions, insertions,
/// coupures) pour comparer les refus et les cas limites des deux parseurs.
pub fn declaration_variants(real: &[String], count: usize) -> Vec<String> {
    const PIECES: [&str; 26] = [
        ",", "(", ")", " ", "\n", "\t", "in ", "out ", "{", "}", "/*", "*/", "//", "\\\n", "\"", "'", "1", ".", "_",
        "x", "int ", "void", "return", ", ,", "\r\n", "ptr",
    ];
    let mut rng = Lcg(0x5EED_CA11);
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let base = &real[rng.range(real.len() as u64) as usize];
        let mut s: Vec<char> = base.chars().collect();
        for _ in 0..=rng.range(3) {
            let at = rng.range(s.len() as u64 + 1) as usize;
            match rng.range(4) {
                0 if !s.is_empty() => {
                    s.remove(at.min(s.len() - 1));
                }
                1 => s.truncate(at),
                _ => {
                    let piece = PIECES[rng.range(PIECES.len() as u64) as usize];
                    s.splice(at..at, piece.chars());
                }
            }
        }
        let v: String = s.into_iter().collect();
        // Une coupure de ligne en toute fin fait lire le C au-delà de la
        // chaîne (comportement indéfini) : on l'évite.
        if v.ends_with("\\\n") || v.ends_with("\\\r\n") || v.ends_with('\\') {
            continue;
        }
        out.push(v);
    }
    out
}

/// Une DLL PE32+ minimale : `.text`, `.edata` qui exporte `names` dans cet
/// ordre, puis `.reloc` (sans section après les exports, `get_plugin_info`
/// lit un en-tête de section vide et rejette le fichier).
pub fn pe_with_exports(names: &[String]) -> Vec<u8> {
    const NT: usize = 0x80;
    const OPT: usize = 240;
    const ALIGN: usize = 0x200;
    let table = NT + 24 + OPT;
    let mut out = vec![0u8; (table + 3 * 40).div_ceil(ALIGN) * ALIGN];
    let put16 = |o: &mut Vec<u8>, at: usize, v: u16| o[at..at + 2].copy_from_slice(&v.to_le_bytes());
    let put32 = |o: &mut Vec<u8>, at: usize, v: u32| o[at..at + 4].copy_from_slice(&v.to_le_bytes());
    out[..2].copy_from_slice(b"MZ");
    put32(&mut out, 0x3C, NT as u32);
    out[NT..NT + 4].copy_from_slice(b"PE\0\0");
    put16(&mut out, NT + 4, 0x8664);
    put16(&mut out, NT + 6, 3);
    put16(&mut out, NT + 20, OPT as u16);
    put16(&mut out, NT + 24, 0x20B);

    // .text : du remplissage.
    let text_raw = out.len();
    out.resize(text_raw + ALIGN, 0xCC);
    // .edata : répertoire, table des noms, chaînes.
    let (va, raw) = (0x2000u32, out.len());
    let mut edata = vec![0u8; 40 + names.len() * 4];
    put32(&mut edata, 24, names.len() as u32);
    put32(&mut edata, 32, va + 40);
    for (j, n) in names.iter().enumerate() {
        let off = edata.len() as u32;
        put32(&mut edata, 40 + j * 4, va + off);
        edata.extend_from_slice(n.as_bytes());
        edata.push(0);
    }
    let size = edata.len();
    out.extend_from_slice(&edata);
    out.resize(out.len().div_ceil(ALIGN) * ALIGN, 0);
    let reloc_va = va + (size.div_ceil(0x1000) * 0x1000) as u32;
    let reloc_raw = out.len();
    out.resize(reloc_raw + ALIGN, 0);
    let sections =
        [(b".text\0", 0x1000u32, text_raw, ALIGN), (b".edata", va, raw, size), (b".reloc", reloc_va, reloc_raw, ALIGN)];
    for (i, (name, va, raw, len)) in sections.into_iter().enumerate() {
        let h = table + i * 40;
        out[h..h + 6].copy_from_slice(name);
        put32(&mut out, h + 8, len as u32);
        put32(&mut out, h + 12, va);
        put32(&mut out, h + 16, len.div_ceil(ALIGN) as u32 * ALIGN as u32);
        put32(&mut out, h + 20, raw as u32);
    }
    put32(&mut out, NT + 24 + 112, va);
    put32(&mut out, NT + 24 + 116, size as u32);
    out
}
