/* Gain, inversion de polarité, noise gate, égaliseur trois bandes. */
#include "filters_prelude.h"

#include "gain-filter.c"
#include "invert-audio-polarity.c"
#include "noise-gate-filter.c"
#include "eq-filter.c"

static void no_update(void *f, obs_data_t *s)
{
	(void)f;
	(void)s;
}

FLT_EXPORT(gain, gain_defaults, gain_create, gain_update, gain_filter_audio, gain_destroy)
FLT_EXPORT(invert, NULL, invert_polarity_create, no_update, invert_polarity_filter_audio, invert_polarity_destroy)
FLT_EXPORT(gate, noise_gate_defaults, noise_gate_create, noise_gate_update, noise_gate_filter_audio,
	   noise_gate_destroy)
FLT_EXPORT(eq, eq_defaults, eq_create, eq_update, eq_filter_audio, eq_destroy)
