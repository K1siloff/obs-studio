/* jansson_config.h — équivalent de la configuration CMake d'obs-deps
 * (jansson 2.14.1, commit 96d160df), écrit à la main pour le banc d'essai. */
#ifndef JANSSON_CONFIG_H
#define JANSSON_CONFIG_H

#ifndef JANSSON_USING_CMAKE
#define JANSSON_USING_CMAKE
#endif

#define JSON_INTEGER_IS_LONG_LONG 1
#define HAVE_STDINT_H 1
#include <stdint.h>

#ifdef __cplusplus
#define JSON_INLINE inline
#elif defined(_MSC_VER)
#define JSON_INLINE __inline
#else
#define JSON_INLINE inline
#endif

#define json_int_t long long
#ifdef _MSC_VER
#define json_strtoint _strtoi64
#define JSON_INTEGER_FORMAT "I64d"
#define JSON_HAVE_ATOMIC_BUILTINS 0
#define JSON_HAVE_SYNC_BUILTINS 0
#else
#define json_strtoint strtoll
#define JSON_INTEGER_FORMAT "lld"
#define JSON_HAVE_ATOMIC_BUILTINS 1
#define JSON_HAVE_SYNC_BUILTINS 1
#endif

#define JSON_PARSER_MAX_DEPTH 2048

#endif
