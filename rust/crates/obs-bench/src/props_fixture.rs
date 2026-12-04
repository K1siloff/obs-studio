//! Propriétés d'une source média et d'une capture vidéo, construites
//! exactement comme `c/props_fixture.c` (même ordre, mêmes textes).

use obs_properties::*;
use obs_util::math::FramesPerSecond;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MEDIA_FILTER: &str = "All media files (*.mp4 *.m4v *.ts *.mov *.mxf *.flv *.mkv *.avi *.mp3 *.ogg *.aac *.wav *.gif *.webm);;\
Video files (*.mp4 *.m4v *.ts *.mov *.mxf *.flv *.mkv *.avi *.gif *.webm);;\
Audio files (*.mp3 *.aac *.ogg *.wav);;All files (*.*)";

/// Noms de toutes les propriétés, dans l'ordre des recherches.
pub const NAMES: [&str; 30] = [
    "is_local_file",
    "local_file",
    "looping",
    "restart_on_activate",
    "buffering_mb",
    "input",
    "input_format",
    "reconnect_delay_sec",
    "hw_decode",
    "clear_on_media_end",
    "close_when_inactive",
    "speed_percent",
    "color_range",
    "linear_alpha",
    "seekable",
    "ffmpeg_options",
    "video_device_id",
    "video_config",
    "xbar_config",
    "deactivate_when_not_showing",
    "res_type",
    "resolution",
    "frame_interval",
    "video_format",
    "chroma_key_color",
    "audio",
    "audio_output_mode",
    "use_custom_audio_device",
    "audio_device_id",
    "audio_delay",
];

/// Rappel « modifié » qui compte ses appels (comme `bench_count_modified`).
fn counter(
    count: &Arc<AtomicU64>,
) -> impl Fn(&mut Properties, &str, &mut obs_data::Data) -> bool + Send + Sync + 'static {
    let count = count.clone();
    move |_, _, _| {
        count.store(count.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        true
    }
}

fn add_media(p: &mut Properties, count: &Arc<AtomicU64>) {
    p.set_flags(DEFER_UPDATE);
    p.add_bool("is_local_file", "Local File").unwrap().set_modified_callback(counter(count));
    p.add_path("local_file", "Local File", PathType::File, Some(MEDIA_FILTER), Some("C:/Videos/"));
    p.add_bool("looping", "Loop");
    p.add_bool("restart_on_activate", "Restart playback when source becomes active");
    p.add_int_slider("buffering_mb", "Network Buffering", 0, 16, 1).unwrap().int_set_suffix(Some(" MB"));
    p.add_text("input", "Input", TextType::Default);
    p.add_text("input_format", "Input Format", TextType::Default);
    p.add_int_slider("reconnect_delay_sec", "Reconnect Delay", 1, 60, 1).unwrap().int_set_suffix(Some(" S"));
    p.add_bool("hw_decode", "Use hardware decoding when available");
    p.add_bool("clear_on_media_end", "Show nothing when playback ends");
    p.add_bool("close_when_inactive", "Close file when inactive")
        .unwrap()
        .set_long_description(Some("When the source isn't being displayed on stream or recording, close the file."));
    p.add_int_slider("speed_percent", "Speed", 1, 200, 1).unwrap().int_set_suffix(Some("%"));
    let l = p.add_list("color_range", "YUV Color Range", ComboType::List, ComboFormat::Int).unwrap();
    l.list_add_int("Auto", 0);
    l.list_add_int("Limited", 1);
    l.list_add_int("Full", 2);
    p.add_bool("linear_alpha", "Apply alpha in linear space");
    p.add_bool("seekable", "Seekable");
    p.add_text("ffmpeg_options", "FFmpeg Options", TextType::Default)
        .unwrap()
        .set_long_description(Some("Options to pass to FFmpeg, as key=value pairs separated by spaces."));
}

const WIDTHS: [i32; 10] = [640, 800, 960, 1024, 1280, 1280, 1366, 1600, 1920, 2560];
const HEIGHTS: [i32; 10] = [360, 450, 540, 576, 720, 800, 768, 900, 1080, 1440];

fn add_capture(p: &mut Properties, count: &Arc<AtomicU64>) {
    let l = p.add_list("video_device_id", "Device", ComboType::List, ComboFormat::String).unwrap();
    l.set_modified_callback(counter(count));
    for i in 0..8 {
        let id = format!("USB Video Device {i}:\\\\?\\usb#vid_046d&pid_08{:02}#{i}", 40 + i);
        l.list_add_string(&format!("USB Video Device {i}"), &id);
    }

    let button = || ButtonData { button_type: ButtonType::Default, url: None, clicked: None };
    p.add(Property::new("video_config", Some("Configure Video"), PropertyKind::Button(button())));
    p.add(Property::new("xbar_config", Some("Configure Crossbar"), PropertyKind::Button(button())));
    p.add_bool("deactivate_when_not_showing", "Deactivate when not showing");

    let l = p.add_list("res_type", "Resolution/FPS Type", ComboType::List, ComboFormat::Int).unwrap();
    l.set_modified_callback(counter(count));
    l.list_add_int("Device Default", 0);
    l.list_add_int("Custom", 1);

    let l = p.add_list("resolution", "Resolution", ComboType::Editable, ComboFormat::String).unwrap();
    l.set_modified_callback(counter(count));
    for i in 0..10 {
        for j in 0..4 {
            let r = format!("{}x{}", WIDTHS[i] - j * 16, HEIGHTS[i] - j * 9);
            l.list_add_string(&r, &r);
        }
    }

    let f = p.add_frame_rate("frame_interval", "FPS").unwrap();
    f.frame_rate_option_add(Some("match"), Some("Match Output FPS"));
    f.frame_rate_option_add(Some("highest"), Some("Highest FPS"));
    f.frame_rate_fps_range_add(FramesPerSecond::new(1, 1), FramesPerSecond::new(60, 1));
    f.frame_rate_fps_range_add(FramesPerSecond::new(30000, 1001), FramesPerSecond::new(60000, 1001));

    let l = p.add_list("video_format", "Video Format", ComboType::List, ComboFormat::Int).unwrap();
    l.list_add_int("Any", 0);
    l.list_add_int("NV12", 2);
    l.list_add_int("YUY2", 102);
    l.list_add_int("MJPEG", 200);

    p.add_color_alpha("chroma_key_color", "Key Color");

    let mut audio = Properties::new();
    let l = audio.add_list("audio_output_mode", "Audio Output Mode", ComboType::List, ComboFormat::Int).unwrap();
    l.list_add_int("Capture audio only", 0);
    l.list_add_int("Output desktop audio (DirectSound)", 1);
    l.list_add_int("Output desktop audio (WaveOut)", 2);
    audio.add_bool("use_custom_audio_device", "Use custom audio device");
    let l = audio.add_list("audio_device_id", "Audio Device", ComboType::List, ComboFormat::String).unwrap();
    l.list_add_string("Microphone (USB Audio)", "{0.0.1.00000000}.{a1b2c3d4}");
    audio.add_float_slider("audio_delay", "Audio Delay", -1000.0, 1000.0, 0.5).unwrap().float_set_suffix(Some(" ms"));
    p.add_group("audio", "Audio", GroupType::Checkable, audio).unwrap().set_modified_callback(counter(count));
}

/// Les deux sources ; `count` compte les appels des rappels « modifié ».
pub fn build(count: &Arc<AtomicU64>) -> Properties {
    let mut p = Properties::new();
    add_media(&mut p, count);
    add_capture(&mut p, count);
    p
}

/// Cherche chaque propriété par son nom ; somme des types.
pub fn lookup_all(p: &Properties) -> i64 {
    NAMES.iter().map(|n| p.get(n).map_or(0, |p| i64::from(p.property_type().to_int()))).sum()
}
