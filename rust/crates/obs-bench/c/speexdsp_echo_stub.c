/* speex_preprocess_run ne lit le résidu d'écho que si un état d'écho est
 * attaché (SPEEX_PREPROCESS_SET_ECHO_STATE), ce que le filtre d'OBS ne fait
 * jamais : mdf.c n'est pas compilé, et cet appel interromprait le test. */
#include <stdlib.h>
#include "speex/speex_echo.h"

void speex_echo_get_residual(SpeexEchoState *st, spx_int32_t *Yout, int len)
{
	(void)st;
	(void)Yout;
	(void)len;
	abort();
}
