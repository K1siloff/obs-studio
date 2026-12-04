/* Propriétés construites comme celles de deux vraies sources d'OBS : la
 * source média (plugins/obs-ffmpeg/obs-ffmpeg-source.c, à l'identique) et
 * une capture vidéo (sur le modèle de win-dshow : périphériques,
 * résolutions, fréquences d'images, groupe audio). La même construction
 * est écrite en Rust dans src/fixtures.rs. */

#include "obs-properties.h"
#include "util/dstr.h"

#include <stdio.h>

static const char *media_filter =
	"All media files (*.mp4 *.m4v *.ts *.mov *.mxf *.flv *.mkv *.avi *.mp3 *.ogg *.aac *.wav *.gif *.webm);;"
	"Video files (*.mp4 *.m4v *.ts *.mov *.mxf *.flv *.mkv *.avi *.gif *.webm);;"
	"Audio files (*.mp3 *.aac *.ogg *.wav);;All files (*.*)";

static volatile long long bench_modified_count;

static bool bench_count_modified(obs_properties_t *props, obs_property_t *p, obs_data_t *settings)
{
	(void)props;
	(void)p;
	(void)settings;
	bench_modified_count = bench_modified_count + 1;
	return true;
}

long long bench_c_props_modified_count(void)
{
	return bench_modified_count;
}

static void add_media(obs_properties_t *props)
{
	obs_property_t *prop;

	obs_properties_set_flags(props, OBS_PROPERTIES_DEFER_UPDATE);

	prop = obs_properties_add_bool(props, "is_local_file", "Local File");
	obs_property_set_modified_callback(prop, bench_count_modified);
	obs_properties_add_path(props, "local_file", "Local File", OBS_PATH_FILE, media_filter, "C:/Videos/");
	obs_properties_add_bool(props, "looping", "Loop");
	obs_properties_add_bool(props, "restart_on_activate", "Restart playback when source becomes active");
	prop = obs_properties_add_int_slider(props, "buffering_mb", "Network Buffering", 0, 16, 1);
	obs_property_int_set_suffix(prop, " MB");
	obs_properties_add_text(props, "input", "Input", OBS_TEXT_DEFAULT);
	obs_properties_add_text(props, "input_format", "Input Format", OBS_TEXT_DEFAULT);
	prop = obs_properties_add_int_slider(props, "reconnect_delay_sec", "Reconnect Delay", 1, 60, 1);
	obs_property_int_set_suffix(prop, " S");
	obs_properties_add_bool(props, "hw_decode", "Use hardware decoding when available");
	obs_properties_add_bool(props, "clear_on_media_end", "Show nothing when playback ends");
	prop = obs_properties_add_bool(props, "close_when_inactive", "Close file when inactive");
	obs_property_set_long_description(prop, "When the source isn't being displayed on stream or recording, "
						"close the file.");
	prop = obs_properties_add_int_slider(props, "speed_percent", "Speed", 1, 200, 1);
	obs_property_int_set_suffix(prop, "%");
	prop = obs_properties_add_list(props, "color_range", "YUV Color Range", OBS_COMBO_TYPE_LIST,
				       OBS_COMBO_FORMAT_INT);
	obs_property_list_add_int(prop, "Auto", 0);
	obs_property_list_add_int(prop, "Limited", 1);
	obs_property_list_add_int(prop, "Full", 2);
	obs_properties_add_bool(props, "linear_alpha", "Apply alpha in linear space");
	obs_properties_add_bool(props, "seekable", "Seekable");
	prop = obs_properties_add_text(props, "ffmpeg_options", "FFmpeg Options", OBS_TEXT_DEFAULT);
	obs_property_set_long_description(prop, "Options to pass to FFmpeg, as key=value pairs separated by spaces.");
}

static const int widths[] = {640, 800, 960, 1024, 1280, 1280, 1366, 1600, 1920, 2560};
static const int heights[] = {360, 450, 540, 576, 720, 800, 768, 900, 1080, 1440};

static void add_capture(obs_properties_t *props)
{
	obs_property_t *prop;
	char name[64], id[96];

	prop = obs_properties_add_list(props, "video_device_id", "Device", OBS_COMBO_TYPE_LIST,
				       OBS_COMBO_FORMAT_STRING);
	obs_property_set_modified_callback(prop, bench_count_modified);
	for (int i = 0; i < 8; i++) {
		snprintf(name, sizeof(name), "USB Video Device %d", i);
		snprintf(id, sizeof(id), "USB Video Device %d:\\\\?\\usb#vid_046d&pid_08%02d#%d", i, 40 + i, i);
		obs_property_list_add_string(prop, name, id);
	}

	obs_properties_add_button2(props, "video_config", "Configure Video", NULL, NULL);
	obs_properties_add_button2(props, "xbar_config", "Configure Crossbar", NULL, NULL);
	obs_properties_add_bool(props, "deactivate_when_not_showing", "Deactivate when not showing");

	prop = obs_properties_add_list(props, "res_type", "Resolution/FPS Type", OBS_COMBO_TYPE_LIST,
				       OBS_COMBO_FORMAT_INT);
	obs_property_set_modified_callback(prop, bench_count_modified);
	obs_property_list_add_int(prop, "Device Default", 0);
	obs_property_list_add_int(prop, "Custom", 1);

	prop = obs_properties_add_list(props, "resolution", "Resolution", OBS_COMBO_TYPE_EDITABLE,
				       OBS_COMBO_FORMAT_STRING);
	obs_property_set_modified_callback(prop, bench_count_modified);
	for (int i = 0; i < 10; i++) {
		for (int j = 0; j < 4; j++) {
			snprintf(name, sizeof(name), "%dx%d", widths[i] - j * 16, heights[i] - j * 9);
			obs_property_list_add_string(prop, name, name);
		}
	}

	prop = obs_properties_add_frame_rate(props, "frame_interval", "FPS");
	obs_property_frame_rate_option_add(prop, "match", "Match Output FPS");
	obs_property_frame_rate_option_add(prop, "highest", "Highest FPS");
	obs_property_frame_rate_fps_range_add(prop, (struct media_frames_per_second){1, 1},
					      (struct media_frames_per_second){60, 1});
	obs_property_frame_rate_fps_range_add(prop, (struct media_frames_per_second){30000, 1001},
					      (struct media_frames_per_second){60000, 1001});

	prop = obs_properties_add_list(props, "video_format", "Video Format", OBS_COMBO_TYPE_LIST,
				       OBS_COMBO_FORMAT_INT);
	obs_property_list_add_int(prop, "Any", 0);
	obs_property_list_add_int(prop, "NV12", 2);
	obs_property_list_add_int(prop, "YUY2", 102);
	obs_property_list_add_int(prop, "MJPEG", 200);

	obs_properties_add_color_alpha(props, "chroma_key_color", "Key Color");

	obs_properties_t *audio = obs_properties_create();
	prop = obs_properties_add_list(audio, "audio_output_mode", "Audio Output Mode", OBS_COMBO_TYPE_LIST,
				       OBS_COMBO_FORMAT_INT);
	obs_property_list_add_int(prop, "Capture audio only", 0);
	obs_property_list_add_int(prop, "Output desktop audio (DirectSound)", 1);
	obs_property_list_add_int(prop, "Output desktop audio (WaveOut)", 2);
	obs_properties_add_bool(audio, "use_custom_audio_device", "Use custom audio device");
	prop = obs_properties_add_list(audio, "audio_device_id", "Audio Device", OBS_COMBO_TYPE_LIST,
				       OBS_COMBO_FORMAT_STRING);
	obs_property_list_add_string(prop, "Microphone (USB Audio)", "{0.0.1.00000000}.{a1b2c3d4}");
	prop = obs_properties_add_float_slider(audio, "audio_delay", "Audio Delay", -1000.0, 1000.0, 0.5);
	obs_property_float_set_suffix(prop, " ms");
	prop = obs_properties_add_group(props, "audio", "Audio", OBS_GROUP_CHECKABLE, audio);
	obs_property_set_modified_callback(prop, bench_count_modified);
}

obs_properties_t *bench_c_props_build(void)
{
	obs_properties_t *props = obs_properties_create();
	add_media(props);
	add_capture(props);
	return props;
}

/* Les noms de toutes les propriétés, dans l'ordre où le Rust les cherche. */
const char *bench_props_names[] = {
	"is_local_file",   "local_file",      "looping",         "restart_on_activate",
	"buffering_mb",    "input",           "input_format",    "reconnect_delay_sec",
	"hw_decode",       "clear_on_media_end", "close_when_inactive", "speed_percent",
	"color_range",     "linear_alpha",    "seekable",        "ffmpeg_options",
	"video_device_id", "video_config",    "xbar_config",     "deactivate_when_not_showing",
	"res_type",        "resolution",      "frame_interval",  "video_format",
	"chroma_key_color", "audio",          "audio_output_mode", "use_custom_audio_device",
	"audio_device_id", "audio_delay",     NULL,
};

/* Cherche chaque propriété par son nom ; renvoie la somme des types. */
long long bench_c_props_lookup_all(obs_properties_t *props)
{
	long long n = 0;
	for (const char **name = bench_props_names; *name; name++)
		n += obs_property_get_type(obs_properties_get(props, *name));
	return n;
}
