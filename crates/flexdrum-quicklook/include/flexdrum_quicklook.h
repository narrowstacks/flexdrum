#ifndef FLEXDRUM_QUICKLOOK_H
#define FLEXDRUM_QUICKLOOK_H

#include <stddef.h>
#include <stdint.h>

/* Renders the 3F file at `path` (UTF-8) to an opaque RGBA8 image.
 *
 * `max_side` is the longest side the caller wants, in pixels. Small requests are served from the
 * embedded 300 px thumbnail, larger ones from the embedded corrected preview. The image is not
 * upscaled: it can be smaller than `max_side`.
 *
 * Returns 0 on success and fills `*out` (free with fdql_free), `*width` and `*height`; non-zero
 * means the file is not a readable 3F (nothing is allocated). */
int32_t fdql_render(const char *path, uint32_t max_side, uint8_t **out, uint32_t *width,
                    uint32_t *height);

/* Frees a buffer returned by fdql_render; `len` is width * height * 4. */
void fdql_free(uint8_t *ptr, size_t len);

#endif
