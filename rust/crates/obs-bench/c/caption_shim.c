/* Banc de parité des sous-titres : libcaption telle qu'OBS l'appelle
 * (add_caption, obs_output_output_caption_text2). */
#include <caption/caption.h>
#include <caption/mpeg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

uint16_t _eia608_from_utf8(const utf8_char_t *s);

uint16_t cap_c_from_utf8(const char *s)
{
	return _eia608_from_utf8(s);
}

/* Le texte est recopié dans un tampon de zéros, comme le champ text[] de
 * caption_text (bzalloc). */
size_t cap_c_sei(const char *text, size_t len, uint8_t *out, size_t cap)
{
	char *buf = calloc(1, len + 64);
	memcpy(buf, text, len);
	caption_frame_t cf;
	sei_t sei;
	caption_frame_init(&cf);
	caption_frame_from_text(&cf, buf);
	sei_init(&sei, 0.0);
	sei_from_caption_frame(&sei, &cf);
	size_t need = sei_render_size(&sei) * 2 + 16;
	uint8_t *data = malloc(need);
	size_t n = sei_render(&sei, data);
	if (n <= cap)
		memcpy(out, data, n);
	free(data);
	sei_free(&sei);
	free(buf);
	return n;
}

/* Texte d'une ligne de l'écran. */
size_t cap_c_row(const char *text, size_t len, int row, char *out)
{
	char *buf = calloc(1, len + 64);
	memcpy(buf, text, len);
	caption_frame_t cf;
	caption_frame_init(&cf);
	caption_frame_from_text(&cf, buf);
	size_t n = 0;
	for (int c = 0; c < SCREEN_COLS; c++) {
		const utf8_char_t *ch = caption_frame_read_char(&cf, row, c, NULL, NULL);
		size_t l = strlen(ch);
		memcpy(out + n, ch, l);
		n += l;
	}
	free(buf);
	return n;
}

/* obs_output_output_caption_text2 : snprintf(text, CAPTION_LINE_BYTES + 1). */
size_t cap_c_truncate(const char *text, char *out)
{
	char line[4 * 32 + 1];
	snprintf(line, sizeof(line), "%.*s", (int)strlen(text), text);
	size_t n = strlen(line);
	memcpy(out, line, n);
	return n;
}
