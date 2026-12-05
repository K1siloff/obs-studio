#include "filters_prelude.h"
#include "expander-filter.c"
FLT_EXPORT(expander, expander_defaults, expander_create, expander_update, expander_filter_audio, expander_destroy)
FLT_EXPORT(upward, upward_compressor_defaults, upward_compressor_create, expander_update, expander_filter_audio,
	   expander_destroy)
