/* Banc d'essai audio : le vrai moteur audio de libobs, sans fil ni périphérique.
 *
 * - media-io/audio-io.c et obs-audio.c sont inclus tels quels (fonctions
 *   statiques comprises : input_and_output, clamp_audio_output, mix_audio…) ;
 * - les fonctions audio d'obs-source.c (mise en tampon, horodatage, volume,
 *   balance, mono, rendu) sont recopiées telles quelles par build.rs dans
 *   source_audio_extract.c ;
 * - l'horloge (os_gettime_ns) est remplacée par une horloge pilotée par le
 *   test, pour que le C et le Rust voient les mêmes instants.
 *
 * `obs` vient du shim des raccourcis ; le verrou côté Rust empêche les deux
 * bancs de s'en servir en même temps. */

#include "obs-internal.h"
#include "util/util_uint64.h"
#include "graphics/math-defs.h"

static uint64_t harness_time = 0;
static uint64_t harness_now(void)
{
	return harness_time;
}

/* ------------------------------------------------------------ bouchons */

audio_resampler_t *audio_resampler_create(const struct resample_info *dst, const struct resample_info *src)
{
	UNUSED_PARAMETER(dst);
	UNUSED_PARAMETER(src);
	return NULL;
}
void audio_resampler_destroy(audio_resampler_t *rs)
{
	UNUSED_PARAMETER(rs);
}
bool audio_resampler_resample(audio_resampler_t *rs, uint8_t *output[], uint32_t *out_frames, uint64_t *ts_offset,
			      const uint8_t *const input[], uint32_t in_frames)
{
	UNUSED_PARAMETER(rs);
	UNUSED_PARAMETER(output);
	UNUSED_PARAMETER(out_frames);
	UNUSED_PARAMETER(ts_offset);
	UNUSED_PARAMETER(input);
	UNUSED_PARAMETER(in_frames);
	return false;
}

/* ------------------------------------------------------------ moteur */

#include "media-io/audio-io.c"

#define os_gettime_ns() harness_now()
#include "source_audio_extract.c"
#include "obs-audio.c"
#undef os_gettime_ns

/* Fonctions d'obs-source.c sans rapport avec l'audio, réduites à ce que le
 * moteur audio en attend pour des entrées simples. */
const char *obs_source_get_name(const obs_source_t *source)
{
	return source->context.name;
}
bool obs_source_active(const obs_source_t *source)
{
	return source->activate_refs != 0;
}
bool obs_source_removed(const obs_source_t *source)
{
	return source->removed;
}
obs_source_t *obs_source_get_ref(obs_source_t *source)
{
	return source;
}
void obs_source_release(obs_source_t *source)
{
	UNUSED_PARAMETER(source);
}
void obs_source_enum_active_tree(obs_source_t *source, obs_source_enum_proc_t cb, void *param)
{
	/* une entrée n'a pas d'enfants */
	UNUSED_PARAMETER(source);
	UNUSED_PARAMETER(cb);
	UNUSED_PARAMETER(param);
}

/* ------------------------------------------------------------ banc */

#define AU_MAX_SOURCES 32

static struct obs_source *au_sources[AU_MAX_SOURCES];
static size_t au_source_count = 0;
static struct obs_core_video_mix *au_mix = NULL;
static struct obs_view *au_view = NULL;

/* Ce que reçoit chaque sortie à chaque tic. */
struct au_capture {
	uint32_t calls;
	uint32_t frames;
	uint64_t timestamp;
	float data[MAX_AUDIO_CHANNELS][AUDIO_OUTPUT_FRAMES];
};
static struct au_capture au_captures[MAX_AUDIO_MIXES][2];

static void au_output_cb(void *param, size_t mix_idx, struct audio_data *data)
{
	struct au_capture *c = param;
	size_t planes = obs->audio.audio->planes;
	c->calls++;
	c->frames = data->frames;
	c->timestamp = data->timestamp;
	for (size_t p = 0; p < planes; p++)
		memcpy(c->data[p], data->data[p], sizeof(float) * data->frames);
	UNUSED_PARAMETER(mix_idx);
}

void au_c_init(uint32_t sample_rate, int speakers, uint32_t max_buffering_ticks, bool fixed_buffer)
{
	struct audio_output *out = bzalloc(sizeof(struct audio_output));
	out->info.name = "banc";
	out->info.samples_per_sec = sample_rate;
	out->info.format = AUDIO_FORMAT_FLOAT_PLANAR;
	out->info.speakers = (enum speaker_layout)speakers;
	out->info.input_callback = audio_callback;
	out->channels = get_audio_channels(out->info.speakers);
	out->planes = out->channels;
	out->block_size = get_audio_bytes_per_channel(out->info.format);
	out->input_cb = audio_callback;
	pthread_mutex_init_recursive(&out->input_mutex);

	obs->audio.audio = out;
	obs->audio.max_buffering_ticks = (int)max_buffering_ticks;
	obs->audio.fixed_buffer = fixed_buffer;
	obs->audio.total_buffering_ticks = 0;
	obs->audio.buffering_wait_ticks = 0;
	pthread_mutex_init(&obs->audio.task_mutex, NULL);
	pthread_mutex_init(&obs->data.audio_sources_mutex, NULL);
	pthread_mutex_init(&obs->video.mixes_mutex, NULL);

	au_view = bzalloc(sizeof(struct obs_view));
	pthread_mutex_init(&au_view->channels_mutex, NULL);
	au_mix = bzalloc(sizeof(struct obs_core_video_mix));
	au_mix->view = au_view;
	au_mix->mix_audio = true;
	da_push_back(obs->video.mixes, &au_mix);

	memset(au_captures, 0, sizeof(au_captures));
	au_source_count = 0;
	harness_time = 0;
}

void au_c_free(void)
{
	for (size_t i = 0; i < au_source_count; i++) {
		struct obs_source *s = au_sources[i];
		for (size_t ch = 0; ch < MAX_AUDIO_CHANNELS; ch++)
			deque_free(&s->audio_input_buf[ch]);
		for (size_t p = 0; p < MAX_AV_PLANES; p++)
			bfree(s->audio_data.data[p]);
		bfree(s->audio_output_buf[0][0]);
		da_free(s->audio_actions);
		bfree(s);
	}
	au_source_count = 0;
	obs->data.first_audio_source = NULL;

	struct audio_output *out = obs->audio.audio;
	for (size_t i = 0; i < MAX_AUDIO_MIXES; i++)
		da_free(out->mixes[i].inputs);
	bfree(out);
	obs->audio.audio = NULL;
	deque_free(&obs->audio.buffered_timestamps);
	da_free(obs->audio.render_order);
	da_free(obs->audio.root_nodes);
	da_free(obs->video.mixes);
	bfree(au_mix);
	bfree(au_view);
	memset(&obs->audio, 0, sizeof(obs->audio));
}

void au_c_set_time(uint64_t t)
{
	harness_time = t;
}

/* Une sortie sur la piste `mix` : `clipping` donne le mixage non borné. */
bool au_c_connect(size_t mix, bool clipping)
{
	struct audio_convert_info conv = {0};
	conv.allow_clipping = clipping;
	return audio_output_connect(obs->audio.audio, mix, &conv, au_output_cb, &au_captures[mix][clipping ? 1 : 0]);
}

int au_c_source_create(const char *name)
{
	if (au_source_count == AU_MAX_SOURCES)
		return -1;
	struct obs_source *s = bzalloc(sizeof(struct obs_source));
	s->context.name = (char *)name;
	s->info.type = OBS_SOURCE_TYPE_INPUT;
	s->info.output_flags = OBS_SOURCE_AUDIO;
	s->user_volume = 1.0f;
	s->volume = 1.0f;
	s->balance = 0.5f;
	s->enabled = true;
	s->audio_mixers = 0xFF;
	s->activate_refs = 1;
	pthread_mutex_init(&s->audio_buf_mutex, NULL);
	pthread_mutex_init(&s->audio_actions_mutex, NULL);
	pthread_mutex_init(&s->audio_mutex, NULL);
	pthread_mutex_init(&s->audio_cb_mutex, NULL);
	pthread_mutex_init_recursive(&s->filter_mutex);

	/* allocate_audio_output_buffer */
	size_t size = sizeof(float) * AUDIO_OUTPUT_FRAMES * MAX_AUDIO_CHANNELS * MAX_AUDIO_MIXES;
	float *ptr = bzalloc(size);
	for (size_t mix = 0; mix < MAX_AUDIO_MIXES; mix++) {
		size_t mix_pos = mix * AUDIO_OUTPUT_FRAMES * MAX_AUDIO_CHANNELS;
		for (size_t i = 0; i < MAX_AUDIO_CHANNELS; i++)
			s->audio_output_buf[mix][i] = ptr + mix_pos + AUDIO_OUTPUT_FRAMES * i;
	}

	/* obs_source_init_finalize : en tête de la liste des sources audio */
	s->next_audio_source = obs->data.first_audio_source;
	s->prev_next_audio_source = &obs->data.first_audio_source;
	if (obs->data.first_audio_source)
		obs->data.first_audio_source->prev_next_audio_source = &s->next_audio_source;
	obs->data.first_audio_source = s;

	au_sources[au_source_count] = s;
	return (int)au_source_count++;
}

/* obs_set_output_source sur la vue principale (-1 : vide). */
void au_c_set_channel(uint32_t channel, int src)
{
	au_view->channels[channel] = src < 0 ? NULL : au_sources[src];
}

/* Réglages, comme les fonctions publiques d'obs-source.c (sans signaux). */
void au_c_set_volume(int src, float volume)
{
	struct obs_source *s = au_sources[src];
	struct audio_action action = {.timestamp = harness_now(), .type = AUDIO_ACTION_VOL, .vol = volume};
	da_push_back(s->audio_actions, &action);
	s->user_volume = volume;
}
void au_c_set_muted(int src, bool muted)
{
	struct obs_source *s = au_sources[src];
	struct audio_action action = {.timestamp = harness_now(), .type = AUDIO_ACTION_MUTE, .set = muted};
	s->user_muted = muted;
	da_push_back(s->audio_actions, &action);
}
void au_c_push_to_mute(int src, bool pressed)
{
	struct obs_source *s = au_sources[src];
	struct audio_action action = {.timestamp = harness_now(), .type = AUDIO_ACTION_PTM, .set = pressed};
	da_push_back(s->audio_actions, &action);
	s->user_push_to_mute_pressed = pressed;
}
void au_c_push_to_talk(int src, bool pressed)
{
	struct obs_source *s = au_sources[src];
	struct audio_action action = {.timestamp = harness_now(), .type = AUDIO_ACTION_PTT, .set = pressed};
	da_push_back(s->audio_actions, &action);
	s->user_push_to_talk_pressed = pressed;
}
void au_c_enable_push_to_mute(int src, bool enabled)
{
	au_sources[src]->push_to_mute_enabled = enabled;
}
void au_c_enable_push_to_talk(int src, bool enabled)
{
	au_sources[src]->push_to_talk_enabled = enabled;
}
void au_c_set_push_delays(int src, uint64_t mute_ms, uint64_t talk_ms)
{
	au_sources[src]->push_to_mute_delay = mute_ms;
	au_sources[src]->push_to_talk_delay = talk_ms;
}
void au_c_set_enabled(int src, bool enabled)
{
	au_sources[src]->enabled = enabled;
}
void au_c_set_sync_offset(int src, int64_t offset)
{
	au_sources[src]->sync_offset = offset;
}
void au_c_set_balance(int src, float balance)
{
	au_sources[src]->balance = balance;
}
void au_c_set_force_mono(int src, bool mono)
{
	struct obs_source *s = au_sources[src];
	if (mono)
		s->flags |= OBS_SOURCE_FLAG_FORCE_MONO;
	else
		s->flags &= ~OBS_SOURCE_FLAG_FORCE_MONO;
}
void au_c_set_mixers(int src, uint32_t mixers)
{
	au_sources[src]->audio_mixers = mixers;
}
void au_c_set_monitoring_type(int src, int type)
{
	au_sources[src]->monitoring_type = (enum obs_monitoring_type)type;
}
void au_c_set_active(int src, bool active)
{
	au_sources[src]->activate_refs = active ? 1 : 0;
}

/* obs_source_output_audio en float planaire à la fréquence de sortie. */
void au_c_output(int src, const float *const *planes, uint32_t frames, uint64_t timestamp)
{
	struct obs_source_audio audio = {0};
	size_t channels = obs->audio.audio->channels;
	for (size_t i = 0; i < channels; i++)
		audio.data[i] = (const uint8_t *)planes[i];
	audio.frames = frames;
	audio.timestamp = timestamp;
	audio.format = AUDIO_FORMAT_FLOAT_PLANAR;
	audio.samples_per_sec = obs->audio.audio->info.samples_per_sec;
	audio.speakers = obs->audio.audio->info.speakers;
	obs_source_output_audio(au_sources[src], &audio);
}

/* Un tic du fil audio (input_and_output). */
void au_c_tick(uint64_t audio_time, uint64_t prev_time)
{
	for (size_t m = 0; m < MAX_AUDIO_MIXES; m++)
		au_captures[m][0].calls = au_captures[m][1].calls = 0;
	input_and_output(obs->audio.audio, audio_time, prev_time);
}

/* Sortie reçue au dernier tic : nombre d'appels (0 si rien), horodatage,
 * et les `channels` plans dans `out`. */
uint32_t au_c_capture(size_t mix, bool clipping, uint64_t *timestamp, float *out)
{
	struct au_capture *c = &au_captures[mix][clipping ? 1 : 0];
	if (!c->calls)
		return 0;
	*timestamp = c->timestamp;
	size_t channels = obs->audio.audio->channels;
	for (size_t ch = 0; ch < channels; ch++)
		memcpy(out + ch * AUDIO_OUTPUT_FRAMES, c->data[ch], sizeof(float) * AUDIO_OUTPUT_FRAMES);
	return c->calls;
}

struct au_state {
	uint64_t audio_ts;
	uint64_t next_audio_ts_min;
	uint64_t next_audio_sys_ts_min;
	uint64_t timing_adjust;
	uint64_t input_size;
	uint64_t last_input_size;
	uint32_t pending;
	uint32_t timing_set;
	uint32_t pending_stop;
	uint32_t actions;
	float volume;
	uint32_t muted;
};

void au_c_source_state(int src, struct au_state *st)
{
	struct obs_source *s = au_sources[src];
	st->audio_ts = s->audio_ts;
	st->next_audio_ts_min = s->next_audio_ts_min;
	st->next_audio_sys_ts_min = s->next_audio_sys_ts_min;
	st->timing_adjust = s->timing_adjust;
	st->input_size = s->audio_input_buf[0].size;
	st->last_input_size = s->last_audio_input_buf_size;
	st->pending = s->audio_pending;
	st->timing_set = s->timing_set;
	st->pending_stop = s->pending_stop;
	st->actions = (uint32_t)s->audio_actions.num;
	st->volume = s->volume;
	st->muted = s->muted;
}

void au_c_core_state(int *total_ticks, uint64_t *wait_ticks, uint64_t *buffered)
{
	*total_ticks = obs->audio.total_buffering_ticks;
	*wait_ticks = obs->audio.buffering_wait_ticks;
	*buffered = obs->audio.buffered_timestamps.size / sizeof(struct ts_info);
}

/* Les tampons d'entrée d'une source, canal `ch` : nombre de flottants copiés. */
size_t au_c_source_input(int src, size_t ch, float *out, size_t max)
{
	struct deque *dq = &au_sources[src]->audio_input_buf[ch];
	size_t n = dq->size / sizeof(float);
	if (n > max)
		n = max;
	deque_peek_front(dq, out, n * sizeof(float));
	return n;
}

/* Gains de balance tels que les calcule process_audio_balancing. */
void au_c_balance_gains(float balance, float *left, float *right)
{
	*left = sinf((1.0f - balance) * (M_PI / 2.0f));
	*right = sinf(balance * (M_PI / 2.0f));
}
