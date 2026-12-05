#include "filters_prelude.h"
#include "compressor-filter.c"
FLT_EXPORT(compressor, compressor_defaults, compressor_create, compressor_update, compressor_filter_audio,
	   compressor_destroy)
