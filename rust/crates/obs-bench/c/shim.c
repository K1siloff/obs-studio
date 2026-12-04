/* Petites fonctions d'appui pour le banc d'essai. Tout le travail mesuré se
 * fait dans le code C d'OBS ; ces fonctions évitent seulement de
 * reproduire les structures C côté Rust. */

#include "obs-data.h"
#include "util/config-file.h"
#include "util/base.h"
#include "util/dstr.h"
#include "callback/decl.h"
#include "callback/signal.h"
#include "callback/proc.h"
#include "obs-properties.h"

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

/* ---------------------------------------------------------- callback/ */

/* Analyse puis libère une déclaration (ce que mesure le banc d'essai). */
bool bench_c_decl_parse(const char *decl)
{
	struct decl_info info = {0};
	bool ok = parse_decl_string(&info, decl);
	if (ok)
		decl_info_free(&info);
	return ok;
}

/* Forme canonique « nom(type:drapeaux:paramètre,…) » pour les tests de
 * parité ; renvoie 0 si la déclaration est refusée. */
size_t bench_c_decl_canon(const char *decl, char *out, size_t cap)
{
	struct decl_info info = {0};
	struct dstr s = {0};
	size_t len;

	if (!parse_decl_string(&info, decl))
		return 0;

	dstr_copy(&s, info.name);
	dstr_cat_ch(&s, '(');
	for (size_t i = 0; i < info.params.num; i++) {
		struct decl_param *p = info.params.array + i;
		if (i)
			dstr_cat_ch(&s, ',');
		dstr_catf(&s, "%d:%u:%s", (int)p->type, p->flags, p->name);
	}
	dstr_cat_ch(&s, ')');

	len = s.len < cap - 1 ? s.len : cap - 1;
	memcpy(out, s.array, len);
	out[len] = 0;

	dstr_free(&s);
	decl_info_free(&info);
	return len;
}

/* Ce que fait libobs à chaque signal « volume » d'une source : une pile
 * fixe de 128 octets, deux paramètres, puis la lecture par un abonné. */
double bench_c_calldata_volume(void *source, double volume)
{
	uint8_t stack[128];
	calldata_t cd;
	calldata_init_fixed(&cd, stack, sizeof(stack));
	calldata_set_ptr(&cd, "source", source);
	calldata_set_float(&cd, "volume", volume);
	return calldata_float(&cd, "volume") + (calldata_ptr(&cd, "source") ? 1.0 : 0.0);
}

/* Signal « rename » : pointeur et deux chaînes, pile sur le tas. */
size_t bench_c_calldata_rename(void *source, const char *new_name, const char *prev_name)
{
	calldata_t cd;
	size_t n;
	calldata_init(&cd);
	calldata_set_ptr(&cd, "source", source);
	calldata_set_string(&cd, "new_name", new_name);
	calldata_set_string(&cd, "prev_name", prev_name);
	n = strlen(calldata_string(&cd, "new_name")) + strlen(calldata_string(&cd, "prev_name")) +
	    (calldata_ptr(&cd, "source") ? 1 : 0);
	calldata_free(&cd);
	return n;
}

static volatile double bench_sink;

static void bench_volume_cb(void *data, calldata_t *cd)
{
	(void)data;
	void *source = calldata_ptr(cd, "source");
	bench_sink = bench_sink + calldata_float(cd, "volume") + (source ? 1.0 : 0.0);
}

/* Gestionnaire avec les déclarations données et `subscribers` abonnés à
 * `signal` (données distinctes pour ne pas être fusionnés). */
signal_handler_t *bench_c_signals_create(const char **decls, size_t count, const char *signal, size_t subscribers)
{
	signal_handler_t *h = signal_handler_create();
	for (size_t i = 0; i < count; i++)
		signal_handler_add(h, decls[i]);
	for (size_t i = 0; i < subscribers; i++)
		signal_handler_connect(h, signal, bench_volume_cb, (void *)(uintptr_t)(i + 1));
	return h;
}

bool bench_c_signal_add(signal_handler_t *h, const char *decl)
{
	return signal_handler_add(h, decl);
}

void bench_c_signal_volume(signal_handler_t *h, void *source, double volume)
{
	uint8_t stack[128];
	calldata_t cd;
	calldata_init_fixed(&cd, stack, sizeof(stack));
	calldata_set_ptr(&cd, "source", source);
	calldata_set_float(&cd, "volume", volume);
	signal_handler_signal(h, "volume", &cd);
}

double bench_c_sink(void)
{
	return bench_sink;
}

static void bench_proc_add(void *data, calldata_t *cd)
{
	(void)data;
	calldata_set_int(cd, "return", calldata_int(cd, "a") + calldata_int(cd, "b"));
}

proc_handler_t *bench_c_procs_create(const char **decls, size_t count)
{
	proc_handler_t *h = proc_handler_create();
	for (size_t i = 0; i < count; i++)
		proc_handler_add(h, decls[i], bench_proc_add, NULL);
	return h;
}

long long bench_c_proc_call(proc_handler_t *h, const char *name, long long a, long long b)
{
	uint8_t stack[128];
	calldata_t cd;
	calldata_init_fixed(&cd, stack, sizeof(stack));
	calldata_set_int(&cd, "a", a);
	calldata_set_int(&cd, "b", b);
	proc_handler_call(h, name, &cd);
	return calldata_int(&cd, "return");
}

/* ------------------------------------------------------- obs-properties */

static void dump_str(struct dstr *s, const char *key, const char *v)
{
	dstr_catf(s, "|%s=%s", key, v ? v : "~");
}

static void dump_f64(struct dstr *s, const char *key, double v)
{
	unsigned long long bits;
	memcpy(&bits, &v, sizeof(bits));
	dstr_catf(s, "|%s=%016llx", key, bits);
}

static void dump_props(struct dstr *s, obs_properties_t *props, int depth)
{
	obs_property_t *p = obs_properties_first(props);
	while (p) {
		enum obs_property_type t = obs_property_get_type(p);
		for (int i = 0; i < depth; i++)
			dstr_cat(s, "  ");
		dstr_catf(s, "%s|t=%d", obs_property_name(p), (int)t);
		dump_str(s, "d", obs_property_description(p));
		dump_str(s, "ld", obs_property_long_description(p));
		dstr_catf(s, "|v=%d|e=%d", obs_property_visible(p), obs_property_enabled(p));

		switch (t) {
		case OBS_PROPERTY_INT:
			dstr_catf(s, "|%d|%d|%d|%d", obs_property_int_min(p), obs_property_int_max(p),
				  obs_property_int_step(p), (int)obs_property_int_type(p));
			dump_str(s, "sfx", obs_property_int_suffix(p));
			break;
		case OBS_PROPERTY_FLOAT:
			dump_f64(s, "min", obs_property_float_min(p));
			dump_f64(s, "max", obs_property_float_max(p));
			dump_f64(s, "step", obs_property_float_step(p));
			dstr_catf(s, "|%d", (int)obs_property_float_type(p));
			dump_str(s, "sfx", obs_property_float_suffix(p));
			break;
		case OBS_PROPERTY_TEXT:
			dstr_catf(s, "|%d|%d|%d|%d", (int)obs_property_text_type(p), obs_property_text_monospace(p),
				  (int)obs_property_text_info_type(p), obs_property_text_info_word_wrap(p));
			break;
		case OBS_PROPERTY_PATH:
			dstr_catf(s, "|%d", (int)obs_property_path_type(p));
			dump_str(s, "f", obs_property_path_filter(p));
			dump_str(s, "dp", obs_property_path_default_path(p));
			break;
		case OBS_PROPERTY_LIST: {
			enum obs_combo_format fmt = obs_property_list_format(p);
			dstr_catf(s, "|%d|%d", (int)obs_property_list_type(p), (int)fmt);
			for (size_t i = 0; i < obs_property_list_item_count(p); i++) {
				dstr_catf(s, "\n");
				for (int d = 0; d <= depth; d++)
					dstr_cat(s, "  ");
				dstr_catf(s, "- %d", obs_property_list_item_disabled(p, i));
				dump_str(s, "n", obs_property_list_item_name(p, i));
				if (fmt == OBS_COMBO_FORMAT_INT)
					dstr_catf(s, "|i=%lld", obs_property_list_item_int(p, i));
				else if (fmt == OBS_COMBO_FORMAT_FLOAT)
					dump_f64(s, "f", obs_property_list_item_float(p, i));
				else if (fmt == OBS_COMBO_FORMAT_BOOL)
					dstr_catf(s, "|b=%d", obs_property_list_item_bool(p, i));
				else
					dump_str(s, "s", obs_property_list_item_string(p, i));
			}
			break;
		}
		case OBS_PROPERTY_BUTTON:
			dstr_catf(s, "|%d", (int)obs_property_button_type(p));
			dump_str(s, "url", obs_property_button_url(p));
			break;
		case OBS_PROPERTY_EDITABLE_LIST:
			dstr_catf(s, "|%d", (int)obs_property_editable_list_type(p));
			dump_str(s, "f", obs_property_editable_list_filter(p));
			dump_str(s, "dp", obs_property_editable_list_default_path(p));
			break;
		case OBS_PROPERTY_FRAME_RATE:
			for (size_t i = 0; i < obs_property_frame_rate_options_count(p); i++) {
				dump_str(s, "on", obs_property_frame_rate_option_name(p, i));
				dump_str(s, "od", obs_property_frame_rate_option_description(p, i));
			}
			for (size_t i = 0; i < obs_property_frame_rate_fps_ranges_count(p); i++) {
				struct media_frames_per_second a = obs_property_frame_rate_fps_range_min(p, i);
				struct media_frames_per_second b = obs_property_frame_rate_fps_range_max(p, i);
				dstr_catf(s, "|r=%u/%u-%u/%u", a.numerator, a.denominator, b.numerator, b.denominator);
			}
			break;
		case OBS_PROPERTY_GROUP:
			dstr_catf(s, "|%d", (int)obs_property_group_type(p));
			break;
		default:
			break;
		}
		dstr_cat(s, "\n");
		if (t == OBS_PROPERTY_GROUP)
			dump_props(s, obs_property_group_content(p), depth + 1);

		obs_property_next(&p);
	}
}

/* Vidage canonique d'un arbre de propriétés (comparé au même vidage fait
 * en Rust par les tests de parité). L'appelant libère avec bfree. */
char *bench_c_props_dump(obs_properties_t *props)
{
	struct dstr s = {0};
	dstr_copy(&s, "");
	dump_props(&s, props, 0);
	return s.array;
}

static struct dstr modified_log;

static bool log_modified(obs_properties_t *props, obs_property_t *p, obs_data_t *settings)
{
	(void)props;
	(void)settings;
	dstr_catf(&modified_log, "%s,", obs_property_name(p));
	return true;
}

void bench_c_props_log_modified(obs_property_t *p)
{
	obs_property_set_modified_callback(p, log_modified);
}

/* Applique les réglages et renvoie l'ordre des rappels (à libérer avec bfree). */
char *bench_c_props_apply_log(obs_properties_t *props)
{
	char *out;
	dstr_copy(&modified_log, "");
	obs_properties_apply_settings(props, NULL);
	out = modified_log.array;
	dstr_init(&modified_log);
	return out;
}

/* Utilisée uniquement par os_generate_formatted_filename (platform.c), hors
 * du périmètre mesuré : il n'y a pas de pipeline vidéo dans le banc d'essai. */
struct obs_video_info;
bool obs_get_video_info(struct obs_video_info *ovi)
{
	(void)ovi;
	return false;
}
