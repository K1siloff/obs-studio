/* Suppression du bruit (noise-suppress-filter.c) avec speexdsp et RNNoise,
 * compilé tel quel. Seuls les appels au moteur sont remplacés ; le
 * rééchantillonneur n'est appelé que par RNNoise hors de 48 kHz, jamais
 * comparé (Speex seul l'est à 44,1 kHz). */
#include "filters_prelude.h"
#include <media-io/audio-resampler.h>

#define LIBRNNOISE_ENABLED
#define LIBSPEEXDSP_ENABLED
#define obs_source_get_speaker_layout(s) ((void)(s), SPEAKERS_STEREO)
#define audio_resampler_create(dst, src) ((void)(dst), (void)(src), (audio_resampler_t *)NULL)
#define audio_resampler_destroy(r) ((void)(r))
#define audio_resampler_resample(r, out, out_frames, ts_offset, in, in_frames) \
	((void)(r), (void)(out), (void)(out_frames), (void)(ts_offset), (void)(in), (void)(in_frames), false)

#include "noise-suppress-filter.c"

FLT_EXPORT(ns, noise_suppress_defaults_v2, noise_suppress_create, noise_suppress_update, noise_suppress_filter_audio,
	   noise_suppress_destroy)

/* Un paquet avec son horodatage. Renvoie 0 si le filtre retient l'audio,
 * sinon 1 et le paquet rendu (plans valables jusqu'à l'appel suivant). */
int flt_c_ns_packet(void *f, float **planes, size_t nplanes, uint32_t frames, uint64_t ts, float **out,
		    uint32_t *out_frames, uint64_t *out_ts)
{
	struct obs_audio_data audio = {0};
	for (size_t i = 0; i < nplanes && i < MAX_AV_PLANES; i++)
		audio.data[i] = (uint8_t *)planes[i];
	audio.frames = frames;
	audio.timestamp = ts;
	struct obs_audio_data *r = noise_suppress_filter_audio(f, &audio);
	if (!r)
		return 0;
	for (size_t i = 0; i < MAX_AV_PLANES; i++)
		out[i] = (float *)r->data[i];
	*out_frames = r->frames;
	*out_ts = r->timestamp;
	return 1;
}
