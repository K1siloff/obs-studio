/* Faders et vumètres : les fonctions d'obs-audio-controls.c, recopiées
 * telles quelles par build.rs (generated/controls_extract.c), appelées sans
 * source attachée. */

#include "util/sse-intrin.h"
#include "util/threading.h"
#include "util/bmem.h"
#include "media-io/audio-math.h"
#include "obs.h"
#include "obs-internal.h"
#include "obs-audio-controls.h"

#ifdef _MSC_VER
#pragma warning(disable : 4056)
#pragma warning(disable : 4756)
#endif

/* obs_fader_set_db règle la source attachée ; il n'y en a pas ici. */
#define obs_source_set_volume(s, v) ((void)(s), (void)(v))

#include "controls_extract.c"

float ac_c_conv(int which, float x)
{
	switch (which) {
	case 0:
		return cubic_def_to_db(x);
	case 1:
		return cubic_db_to_def(x);
	case 2:
		return iec_def_to_db(x);
	case 3:
		return iec_db_to_def(x);
	case 4:
		return log_def_to_db(x);
	default:
		return log_db_to_def(x);
	}
}

/* obs_fader_create, sans la gestion d'erreur. */
struct obs_fader *ac_c_fader_new(int type)
{
	struct obs_fader *f = bzalloc(sizeof(struct obs_fader));
	pthread_mutex_init(&f->mutex, NULL);
	pthread_mutex_init(&f->callback_mutex, NULL);
	switch (type) {
	case OBS_FADER_CUBIC:
		f->def_to_db = cubic_def_to_db;
		f->db_to_def = cubic_db_to_def;
		f->max_db = 0.0f;
		f->min_db = -INFINITY;
		break;
	case OBS_FADER_IEC:
		f->def_to_db = iec_def_to_db;
		f->db_to_def = iec_db_to_def;
		f->max_db = 0.0f;
		f->min_db = -INFINITY;
		break;
	default:
		f->def_to_db = log_def_to_db;
		f->db_to_def = log_db_to_def;
		f->max_db = 0.0f;
		f->min_db = -96.0f;
		break;
	}
	f->type = type;
	return f;
}

void ac_c_fader_free(struct obs_fader *f)
{
	pthread_mutex_destroy(&f->mutex);
	pthread_mutex_destroy(&f->callback_mutex);
	bfree(f);
}

bool ac_c_fader_op(struct obs_fader *f, int op, float v)
{
	switch (op) {
	case 0:
		return obs_fader_set_db(f, v);
	case 1:
		return obs_fader_set_deflection(f, v);
	default:
		return obs_fader_set_mul(f, v);
	}
}

void ac_c_fader_get(struct obs_fader *f, float *out)
{
	out[0] = obs_fader_get_db(f);
	out[1] = obs_fader_get_deflection(f);
	out[2] = obs_fader_get_mul(f);
}

struct obs_volmeter *ac_c_vol_new(int type, int peak_type)
{
	struct obs_volmeter *v = bzalloc(sizeof(struct obs_volmeter));
	pthread_mutex_init(&v->mutex, NULL);
	pthread_mutex_init(&v->callback_mutex, NULL);
	v->type = type;
	v->peak_meter_type = peak_type;
	return v;
}

void ac_c_vol_free(struct obs_volmeter *v)
{
	pthread_mutex_destroy(&v->mutex);
	pthread_mutex_destroy(&v->callback_mutex);
	bfree(v);
}

/* Le signal « volume » de la source (volmeter_source_volume_changed). */
void ac_c_vol_set_volume(struct obs_volmeter *v, float mul)
{
	v->cur_db = mul_to_db(mul);
}

/* volmeter_source_data_received sans source : `silenced` tient lieu de
 * `muted && !obs_source_muted(source)`. Les plans sont recopiés dans des
 * tampons alignés, comme ceux que donne le moteur audio. */
void ac_c_vol_process(struct obs_volmeter *v, const float *const *planes, int nplanes, uint32_t frames,
		      bool silenced, float *magnitude, float *peak, float *input_peak)
{
	struct audio_data data = {0};
	for (int i = 0; i < nplanes; i++) {
		float *copy = bmalloc(sizeof(float) * (frames ? frames : 1));
		memcpy(copy, planes[i], sizeof(float) * frames);
		data.data[i] = (uint8_t *)copy;
	}
	data.frames = frames;

	volmeter_process_audio_data(v, &data);

	float mul = silenced ? 0.0f : db_to_mul(v->cur_db);
	for (int ch = 0; ch < MAX_AUDIO_CHANNELS; ch++) {
		magnitude[ch] = mul_to_db(v->magnitude[ch] * mul);
		peak[ch] = mul_to_db(v->peak[ch] * mul);
		input_peak[ch] = mul_to_db(v->peak[ch]);
	}

	for (int i = 0; i < nplanes; i++)
		bfree(data.data[i]);
}
