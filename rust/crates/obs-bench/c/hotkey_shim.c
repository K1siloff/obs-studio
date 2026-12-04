/* Banc d'essai des raccourcis : inclut libobs/obs-hotkey.c tel quel (pour
 * atteindre query_hotkeys, statique) avec un `obs` réduit aux raccourcis,
 * et trace les rappels et les signaux pour les comparer au moteur Rust. */

#include "obs-internal.h"

struct obs_core *obs = NULL;

#include "obs-hotkey.c"

/* ------------------------------------------------------------ bouchons */

static bool key_state[OBS_KEY_LAST_VALUE];

bool obs_hotkeys_platform_is_pressed(obs_hotkeys_platform_t *context, obs_key_t key)
{
	UNUSED_PARAMETER(context);
	return (size_t)key < OBS_KEY_LAST_VALUE && key_state[key];
}

obs_weak_source_t *obs_source_get_weak_source(obs_source_t *source)
{
	UNUSED_PARAMETER(source);
	return NULL;
}
void obs_weak_source_release(obs_weak_source_t *weak)
{
	UNUSED_PARAMETER(weak);
}
obs_weak_encoder_t *obs_encoder_get_weak_encoder(obs_encoder_t *encoder)
{
	UNUSED_PARAMETER(encoder);
	return NULL;
}
void obs_weak_encoder_release(obs_weak_encoder_t *weak)
{
	UNUSED_PARAMETER(weak);
}
obs_weak_output_t *obs_output_get_weak_output(obs_output_t *output)
{
	UNUSED_PARAMETER(output);
	return NULL;
}
void obs_weak_output_release(obs_weak_output_t *weak)
{
	UNUSED_PARAMETER(weak);
}
obs_weak_service_t *obs_service_get_weak_service(obs_service_t *service)
{
	UNUSED_PARAMETER(service);
	return NULL;
}
void obs_weak_service_release(obs_weak_service_t *weak)
{
	UNUSED_PARAMETER(weak);
}
profiler_name_store_t *obs_get_profiler_name_store(void)
{
	return NULL;
}
const char *profile_store_name(profiler_name_store_t *store, const char *format, ...)
{
	UNUSED_PARAMETER(store);
	return format;
}
void profile_register_root(const char *name, uint64_t expected_time_between_calls)
{
	UNUSED_PARAMETER(name);
	UNUSED_PARAMETER(expected_time_between_calls);
}
void profile_start(const char *name)
{
	UNUSED_PARAMETER(name);
}
void profile_end(const char *name)
{
	UNUSED_PARAMETER(name);
}
void profile_reenable_thread(void) {}

/* ------------------------------------------------------------ trace */

static struct dstr trace = {0};
static unsigned pair_counter = 0;
static bool tracing = true;

void hk_c_tracing(bool on)
{
	tracing = on;
}

static void trace_func(void *data, obs_hotkey_id id, obs_hotkey_t *hotkey, bool pressed)
{
	UNUSED_PARAMETER(data);
	UNUSED_PARAMETER(hotkey);
	dstr_catf(&trace, "call %zu %d\n", id, (int)pressed);
}

static bool trace_pair(void *data, obs_hotkey_pair_id id, obs_hotkey_t *hotkey, bool pressed)
{
	UNUSED_PARAMETER(hotkey);
	bool ret = (pair_counter++ % 3) != 0;
	dstr_catf(&trace, "pair %zu %d %d %d\n", id, (int)(intptr_t)data, (int)pressed, (int)ret);
	return ret;
}

static void trace_router(void *data, obs_hotkey_id id, bool pressed)
{
	UNUSED_PARAMETER(data);
	dstr_catf(&trace, "route %zu %d\n", id, (int)pressed);
}

static void trace_signal(void *data, calldata_t *cd)
{
	obs_hotkey_t *key = calldata_ptr(cd, "key");
	if (!tracing)
		return;
	dstr_catf(&trace, "sig %s %zu %s\n", (const char *)data, obs_hotkey_get_id(key), obs_hotkey_get_name(key));
}

static const char *hotkey_signals[] = {
	"void hotkey_layout_change()",
	"void hotkey_register(ptr hotkey)",
	"void hotkey_unregister(ptr hotkey)",
	"void hotkey_bindings_changed(ptr hotkey)",
	NULL,
};

static pthread_once_t once_init = PTHREAD_ONCE_INIT;

void hk_c_init(void)
{
	obs = bzalloc(sizeof(struct obs_core));
	struct obs_core_hotkeys *h = &obs->hotkeys;
	pthread_mutex_init_recursive(&h->mutex);
	h->name_map_init_token = once_init;
	h->strict_modifiers = true;
	h->signals = signal_handler_create();
	signal_handler_add_array(h->signals, hotkey_signals);
	signal_handler_connect(h->signals, "hotkey_register", trace_signal, "hotkey_register");
	signal_handler_connect(h->signals, "hotkey_unregister", trace_signal, "hotkey_unregister");
	signal_handler_connect(h->signals, "hotkey_bindings_changed", trace_signal, "hotkey_bindings_changed");
	memset(key_state, 0, sizeof(key_state));
	pair_counter = 0;
	tracing = true;
	dstr_free(&trace);
}

void hk_c_free(void)
{
	obs_hotkeys_free();
	obs_hotkey_name_map_free();
	signal_handler_destroy(obs->hotkeys.signals);
	pthread_mutex_destroy(&obs->hotkeys.mutex);
	bfree(obs);
	obs = NULL;
	dstr_free(&trace);
}

void hk_c_free_str(char *s)
{
	bfree(s);
}

char *hk_c_take_trace(void)
{
	char *s = bstrdup(trace.array ? trace.array : "");
	dstr_free(&trace);
	return s;
}

uint32_t hk_c_key_count(void)
{
	return OBS_KEY_LAST_VALUE;
}

const char *hk_c_key_name(uint32_t key)
{
	return obs_key_to_name((obs_key_t)key);
}

uint32_t hk_c_key_from_name(const char *name)
{
	return (uint32_t)obs_key_from_name(name);
}

/* ------------------------------------------------------------ enregistrement */

size_t hk_c_register(const char *name, const char *desc)
{
	return obs_hotkey_register_frontend(name, desc, trace_func, NULL);
}

size_t hk_c_register_pair(const char *n0, const char *d0, const char *n1, const char *d1)
{
	return obs_hotkey_pair_register_frontend(n0, d0, n1, d1, trace_pair, trace_pair, (void *)(intptr_t)0,
						 (void *)(intptr_t)1);
}

void hk_c_unregister(size_t id)
{
	obs_hotkey_unregister(id);
}

void hk_c_pair_unregister(size_t id)
{
	obs_hotkey_pair_unregister(id);
}

void hk_c_set_name(size_t id, const char *name)
{
	obs_hotkey_set_name(id, name);
}

void hk_c_set_description(size_t id, const char *desc)
{
	obs_hotkey_set_description(id, desc);
}

void hk_c_pair_set_names(size_t id, const char *n0, const char *n1)
{
	obs_hotkey_pair_set_names(id, n0, n1);
}

/* ------------------------------------------------------------ JSON */

static obs_data_array_t *array_from_json(const char *json)
{
	if (!json)
		return NULL;
	obs_data_t *d = obs_data_create_from_json(json);
	obs_data_array_t *a = obs_data_get_array(d, "a");
	obs_data_release(d);
	return a;
}

static char *array_to_json(obs_data_array_t *a)
{
	if (!a)
		return NULL;
	obs_data_t *d = obs_data_create();
	obs_data_set_array(d, "a", a);
	char *s = bstrdup(obs_data_get_json(d));
	obs_data_release(d);
	return s;
}

void hk_c_load(size_t id, const char *json)
{
	obs_data_array_t *a = array_from_json(json);
	obs_hotkey_load(id, a);
	obs_data_array_release(a);
}

void hk_c_pair_load(size_t id, const char *json0, const char *json1)
{
	obs_data_array_t *a = array_from_json(json0);
	obs_data_array_t *b = array_from_json(json1);
	obs_hotkey_pair_load(id, a, b);
	obs_data_array_release(a);
	obs_data_array_release(b);
}

char *hk_c_save(size_t id)
{
	obs_data_array_t *a = obs_hotkey_save(id);
	char *s = array_to_json(a);
	obs_data_array_release(a);
	return s;
}

/* "json0\njson1" ; une ligne vide pour NULL */
char *hk_c_pair_save(size_t id)
{
	obs_data_array_t *a = NULL, *b = NULL;
	obs_hotkey_pair_save(id, &a, &b);
	char *sa = array_to_json(a), *sb = array_to_json(b);
	struct dstr out = {0};
	dstr_printf(&out, "%s\n%s", sa ? sa : "", sb ? sb : "");
	bfree(sa);
	bfree(sb);
	obs_data_array_release(a);
	obs_data_array_release(b);
	return out.array;
}

void hk_c_load_bindings(size_t id, const uint32_t *mods, const uint32_t *keys, size_t num)
{
	obs_key_combination_t *c = bzalloc(sizeof(obs_key_combination_t) * (num ? num : 1));
	for (size_t i = 0; i < num; i++) {
		c[i].modifiers = mods[i];
		c[i].key = (obs_key_t)keys[i];
	}
	obs_hotkey_load_bindings(id, c, num);
	bfree(c);
}

/* ------------------------------------------------------------ contextes */

void *hk_c_ctx_create(const char *json)
{
	struct obs_source *s = bzalloc(sizeof(struct obs_source));
	s->context.hotkey_data = obs_data_create_from_json(json);
	return s;
}

size_t hk_c_ctx_register(void *ctx, const char *name, const char *desc)
{
	return obs_hotkey_register_source(ctx, name, desc, trace_func, NULL);
}

size_t hk_c_ctx_register_pair(void *ctx, const char *n0, const char *d0, const char *n1, const char *d1)
{
	return obs_hotkey_pair_register_source(ctx, n0, d0, n1, d1, trace_pair, trace_pair, (void *)(intptr_t)0,
					       (void *)(intptr_t)1);
}

/* Comme obs_save_source : les raccourcis enregistrés remplacent les données. */
char *hk_c_ctx_save(void *ctx)
{
	struct obs_source *s = ctx;
	obs_data_t *h = obs_hotkeys_save_source(s);
	if (h) {
		obs_data_release(s->context.hotkey_data);
		s->context.hotkey_data = h;
	}
	return bstrdup(obs_data_get_json(s->context.hotkey_data));
}

void hk_c_ctx_load(void *ctx, const char *json)
{
	obs_data_t *d = obs_data_create_from_json(json);
	obs_hotkeys_load_source(ctx, d);
	obs_data_release(d);
}

void hk_c_ctx_release(void *ctx)
{
	struct obs_source *s = ctx;
	obs_hotkeys_context_release(&s->context);
	bfree(s);
}

/* ------------------------------------------------------------ événements */

void hk_c_inject(uint32_t mods, uint32_t key, bool pressed)
{
	obs_key_combination_t c = {mods, (obs_key_t)key};
	obs_hotkey_inject_event(c, pressed);
}

void hk_c_set_key(uint32_t key, bool down)
{
	if (key < OBS_KEY_LAST_VALUE)
		key_state[key] = down;
}

void hk_c_query(void)
{
	lock();
	query_hotkeys();
	unlock();
}

void hk_c_background_press(bool enable)
{
	obs_hotkey_enable_background_press(enable);
}

void hk_c_strict(bool strict)
{
	obs->hotkeys.strict_modifiers = strict;
}

void hk_c_reroute(bool enable)
{
	obs_hotkey_enable_callback_rerouting(enable);
}

void hk_c_router(bool set)
{
	obs_hotkey_set_callback_routing_func(set ? trace_router : NULL, NULL);
}

void hk_c_trigger_routed(size_t id, bool pressed)
{
	obs_hotkey_trigger_routed_callback(id, pressed);
}

/* ------------------------------------------------------------ état */

char *hk_c_dump(void)
{
	struct dstr out = {0};
	dstr_copy(&out, "");
	obs_hotkey_t *hk, *tmp;
	HASH_ITER (hh, obs->hotkeys.hotkeys, hk, tmp) {
		dstr_catf(&out, "hk %zu %s|%s %d %zu %d\n", hk->id, hk->name, hk->description ? hk->description : "",
			  (int)hk->registerer_type, hk->pair_partner_id, hk->pressed);
	}
	for (size_t i = 0; i < obs->hotkeys.bindings.num; i++) {
		obs_hotkey_binding_t *b = &obs->hotkeys.bindings.array[i];
		dstr_catf(&out, "b %zu %u %u %d %d\n", b->hotkey_id, b->key.modifiers, (unsigned)b->key.key,
			  (int)b->pressed, (int)b->modifiers_match);
	}
	obs_hotkey_pair_t *p, *tmp2;
	HASH_ITER (hh, obs->hotkeys.hotkey_pairs, p, tmp2) {
		dstr_catf(&out, "p %zu %zu %zu %d %d\n", p->pair_id, p->id[0], p->id[1], (int)p->pressed0,
			  (int)p->pressed1);
	}
	return out.array;
}

/* ------------------------------------------------------------ bancs */

static void bench_func(void *data, obs_hotkey_id id, obs_hotkey_t *hotkey, bool pressed)
{
	UNUSED_PARAMETER(data);
	UNUSED_PARAMETER(id);
	UNUSED_PARAMETER(hotkey);
	UNUSED_PARAMETER(pressed);
}

/* Enregistre n raccourcis avec une combinaison chacun, sans trace. */
void hk_c_bench_populate(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		obs_hotkey_id id = obs_hotkey_register_frontend("bench", "bench", bench_func, NULL);
		obs_key_combination_t c = {(uint32_t)((i % 4) << 1), (obs_key_t)(OBS_KEY_A + (i % 26))};
		obs_hotkey_load_bindings(id, &c, 1);
	}
}

size_t hk_c_bench_register_unregister(size_t n)
{
	size_t first = obs->hotkeys.next_id;
	for (size_t i = 0; i < n; i++)
		obs_hotkey_register_frontend("tmp", "tmp", bench_func, NULL);
	for (size_t i = 0; i < n; i++)
		obs_hotkey_unregister(first + i);
	return first;
}
