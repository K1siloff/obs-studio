/* Petites fonctions d'appui pour le banc d'essai. Tout le travail mesuré se
 * fait dans le code C d'OBS ; ces fonctions évitent seulement de
 * reproduire les structures C côté Rust. */

#include "obs-data.h"
#include "util/config-file.h"
#include "util/base.h"

#include <string.h>

/* Coupe les journaux pendant les mesures. */
static void silent_log(int level, const char *format, va_list args, void *param)
{
	(void)level;
	(void)format;
	(void)args;
	(void)param;
}

void bench_c_init(void)
{
	base_set_log_handler(silent_log, NULL);
}

config_t *bench_c_config_parse(const char *text)
{
	config_t *config = NULL;
	if (config_open_string(&config, text) != CONFIG_SUCCESS)
		return NULL;
	return config;
}

/* Utilisée uniquement par os_generate_formatted_filename (platform.c), hors
 * du périmètre mesuré : il n'y a pas de pipeline vidéo dans le banc d'essai. */
struct obs_video_info;
bool obs_get_video_info(struct obs_video_info *ovi)
{
	(void)ovi;
	return false;
}
