#include "filters_prelude.h"
#include "compressor-filter.c"
FLT_EXPORT(compressor, compressor_defaults, compressor_create, compressor_update, compressor_filter_audio,
	   compressor_destroy)

void flt_c_compressor_tick(void *f)
{
	compressor_tick(f, 0.0f);
}

/* Audio filtré de « Micro » vers le compresseur qui l'écoute. */
void flt_c_sidechain_capture(float **planes, size_t nplanes, uint32_t frames, bool muted)
{
	struct audio_data ad = {0};
	for (size_t i = 0; i < nplanes && i < MAX_AV_PLANES; i++)
		ad.data[i] = (uint8_t *)planes[i];
	ad.frames = frames;
	if (flt_sc_cb)
		flt_sc_cb(flt_sc_param, flt_sc_source, &ad, muted);
}
