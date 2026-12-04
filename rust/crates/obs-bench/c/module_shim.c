/* Banc d'essai des modules : inclut libobs/obs-module.c tel quel pour
 * atteindre find_modules_in_path (statique). `obs` vient du shim des
 * raccourcis ; les fonctions de libobs sans rapport sont des bouchons. */

#include "obs-internal.h"
#include "obs-core-modules.h"

#include "obs-module.c"

/* ------------------------------------------------------------ bouchons */

struct obs_source_info *get_source_info2(const char *unversioned_id, uint32_t ver)
{
	UNUSED_PARAMETER(unversioned_id);
	UNUSED_PARAMETER(ver);
	return NULL;
}
const struct obs_output_info *find_output(const char *id)
{
	UNUSED_PARAMETER(id);
	return NULL;
}
struct obs_encoder_info *find_encoder(const char *id)
{
	UNUSED_PARAMETER(id);
	return NULL;
}
const struct obs_service_info *find_service(const char *id)
{
	UNUSED_PARAMETER(id);
	return NULL;
}
bool obs_in_core_module_list(const char *name)
{
	UNUSED_PARAMETER(name);
	return false;
}
void load_core_modules(obs_find_module_callback2_t callback, void *data)
{
	UNUSED_PARAMETER(callback);
	UNUSED_PARAMETER(data);
}
void reset_win32_symbol_paths(void) {}
const char *get_module_extension(void)
{
	return ".dll";
}

/* ------------------------------------------------------------ découverte */

static void found_cb(void *param, const struct obs_module_info2 *info)
{
	struct dstr *out = param;
	dstr_catf(out, "%s|%s|%s|%d\n", info->name, info->bin_path ? info->bin_path : "(null)",
		  info->data_path ? info->data_path : "(null)", (int)info->type);
}

char *mod_c_find(const char *bin, const char *data, int type)
{
	struct obs_module_path omp = {.bin = (char *)bin, .data = (char *)data, .type = type};
	struct dstr out = {0};
	dstr_copy(&out, "ok\n");
	find_modules_in_path(&omp, found_cb, &out);
	return out.array;
}

char *mod_c_data_dir(const char *name, const char *data)
{
	return make_data_directory(name, data);
}

/* ------------------------------------------------------------ traductions */

struct text_item_view {
	char *lookup, *value;
	UT_hash_handle hh;
};
struct text_lookup_view {
	struct text_item_view *items;
};

/* "longueur:clé longueur:valeur\n" pour chaque entrée, ou NULL. */
char *tl_c_dump(const char *path)
{
	lookup_t *lookup = text_lookup_create(path);
	if (!lookup)
		return NULL;
	struct dstr out = {0};
	dstr_copy(&out, "ok\n");
	struct text_lookup_view *view = (struct text_lookup_view *)lookup;
	struct text_item_view *item, *tmp;
	HASH_ITER (hh, view->items, item, tmp) {
		dstr_catf(&out, "%zu:%s %zu:%s\n", strlen(item->lookup), item->lookup, strlen(item->value),
			  item->value);
	}
	text_lookup_destroy(lookup);
	return out.array;
}

/* ------------------------------------------------------------ bancs d'essai */

static void count_cb(void *param, const struct obs_module_info2 *info)
{
	UNUSED_PARAMETER(info);
	(*(size_t *)param)++;
}

size_t mod_c_count(const char *bin, const char *data, int type)
{
	struct obs_module_path omp = {.bin = (char *)bin, .data = (char *)data, .type = type};
	size_t n = 0;
	find_modules_in_path(&omp, count_cb, &n);
	return n;
}

/* text_lookup_create puis text_lookup_destroy : 1 si le fichier est lu. */
int tl_c_load(const char *path)
{
	lookup_t *lookup = text_lookup_create(path);
	if (!lookup)
		return 0;
	text_lookup_destroy(lookup);
	return 1;
}
