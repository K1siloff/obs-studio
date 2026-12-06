/* Filtres audio d'obs-filters : chaque fichier C d'OBS est inclus tel quel
 * après ces en-têtes. Seuls les appels au reste du moteur sont remplacés :
 * le format de la sortie audio (passé à la création), le texte traduit et
 * la source de la chaîne latérale (« Micro », nourrie à la main). Les réglages passent par
 * le vrai obs-data.c. */

#include <stdint.h>
#include <inttypes.h>
#include <math.h>
#include <obs-module.h>
#include <media-io/audio-math.h>
#include <util/platform.h>
#include <util/deque.h>
#include <util/threading.h>

#ifdef _MSC_VER
#pragma warning(disable : 4005)
#pragma warning(disable : 4056)
#pragma warning(disable : 4756)
#endif

static uint32_t flt_rate = 48000;
static size_t flt_channels = 2;

#define obs_get_audio() NULL
#define audio_output_get_sample_rate(a) ((void)(a), flt_rate)
#define audio_output_get_channels(a) ((void)(a), flt_channels)
#define obs_module_text(x) (x)
#define obs_source_get_name(s) ((void)(s), "filtre")
/* Chaîne latérale : une seule source, « Micro », dont le rappel de capture
 * est gardé ici ; `flt_c_sidechain_capture` lui donne de l'audio. */
static obs_source_audio_capture_t flt_sc_cb;
static void *flt_sc_param;
static obs_source_t *flt_sc_source = (obs_source_t *)&flt_sc_cb;
static inline void flt_sc_remove(obs_source_audio_capture_t cb, void *param)
{
	if (flt_sc_cb == cb && flt_sc_param == param) {
		flt_sc_cb = NULL;
		flt_sc_param = NULL;
	}
}
#define obs_weak_source_get_source(w) ((obs_source_t *)(w))
#define obs_source_get_weak_source(s) ((obs_weak_source_t *)(s))
#define obs_get_source_by_name(n) (strcmp((n), "Micro") == 0 ? flt_sc_source : (obs_source_t *)NULL)
#define obs_source_remove_audio_capture_callback(s, c, p) ((void)(s), flt_sc_remove((c), (p)))
#define obs_source_add_audio_capture_callback(s, c, p) ((void)(s), flt_sc_cb = (c), flt_sc_param = (p))
#define obs_source_release(s) ((void)(s))
#define obs_weak_source_release(w) ((void)(w))
#define obs_filter_get_parent(f) ((void)(f), (obs_source_t *)NULL)
#define obs_enum_sources(cb, p) ((void)(p))
#define obs_source_get_output_flags(s) ((void)(s), 0u)

/* Réglages : JSON, puis valeurs par défaut du filtre. */
static obs_data_t *flt_settings(const char *json, void (*defaults)(obs_data_t *))
{
	obs_data_t *s = obs_data_create_from_json(json);
	if (!s)
		s = obs_data_create();
	if (defaults)
		defaults(s);
	return s;
}

static void flt_run(void *f, struct obs_audio_data *(*fn)(void *, struct obs_audio_data *), float **planes,
		    size_t nplanes, uint32_t frames)
{
	struct obs_audio_data audio = {0};
	for (size_t i = 0; i < nplanes && i < MAX_AV_PLANES; i++)
		audio.data[i] = (uint8_t *)planes[i];
	audio.frames = frames;
	fn(f, &audio);
}

/* Les quatre fonctions exportées d'un filtre. */
#define FLT_EXPORT(name, defaults_fn, create_fn, update_fn, filter_fn, destroy_fn)                     \
	void *flt_c_##name##_new(const char *json, uint32_t rate, size_t channels)                     \
	{                                                                                               \
		flt_rate = rate;                                                                        \
		flt_channels = channels;                                                                \
		obs_data_t *s = flt_settings(json, defaults_fn);                                        \
		void *f = create_fn(s, NULL);                                                           \
		obs_data_release(s);                                                                    \
		return f;                                                                               \
	}                                                                                               \
	void flt_c_##name##_update(void *f, const char *json, uint32_t rate, size_t channels)          \
	{                                                                                               \
		flt_rate = rate;                                                                        \
		flt_channels = channels;                                                                \
		obs_data_t *s = flt_settings(json, defaults_fn);                                        \
		update_fn(f, s);                                                                        \
		obs_data_release(s);                                                                    \
	}                                                                                               \
	void flt_c_##name##_filter(void *f, float **planes, size_t nplanes, uint32_t frames)           \
	{                                                                                               \
		flt_run(f, filter_fn, planes, nplanes, frames);                                         \
	}                                                                                               \
	void flt_c_##name##_free(void *f)                                                               \
	{                                                                                               \
		destroy_fn(f);                                                                          \
	}
