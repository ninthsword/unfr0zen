/* The stock dial's active room. Sizes and advances are 16.16 pixels. */
#include <stdint.h>
#include <string.h>

enum {
    ROOM_LABEL_MAX_CHARS = 32,
    ROOM_LABEL_BASE_DISPLAY = 480,
    ROOM_LABEL_BASE_SIZE = 24,
    ROOM_LABEL_MIN_SIZE = 14,
    ROOM_LABEL_BASE_Y = 112,
    ROOM_LABEL_MAX_WIDTH = 260,
};

static int room_label_lookup_catalog(const char *catalog, const char *active_id, char *out, size_t out_size) {
    if (!out_size)
        return 0;
    out[0] = 0;
    size_t id = strcspn(active_id, "\r\n");
    while (id && *catalog) {
        size_t line = strcspn(catalog, "\r\n");
        if (line > id + 1 && catalog[id] == '\t' && !memcmp(catalog, active_id, id)) {
            size_t length = line - id - 1;
            if (length >= out_size)
                return 0;
            memcpy(out, catalog + id + 1, length);
            out[length] = 0;
            return 1;
        }
        catalog += line;
        catalog += strspn(catalog, "\r\n");
    }
    return 0;
}

static int room_is_non_primary(const char *catalog, const char *active_id) {
    size_t id = strlen(active_id);
    while (id && (active_id[id - 1] == '\r' || active_id[id - 1] == '\n'))
        id--;
    if (!id)
        return 0;
    int count = 0, matched = 0, is_primary = 0;
    while (*catalog) {
        size_t line = strcspn(catalog, "\r\n");
        size_t tab = strcspn(catalog, "\t\r\n");
        if (tab && tab + 1 < line) {
            int same = tab == id && !memcmp(catalog, active_id, id);
            if (!count)
                is_primary = same;
            matched |= same;
            count++;
        }
        catalog += line;
        catalog += strspn(catalog, "\r\n");
    }
    return count >= 2 && matched && !is_primary;
}

static int room_label_decode(const char *utf8, uint32_t *out, int max_chars) {
    const unsigned char *p = (const unsigned char *)utf8;
    int n = 0;
    while (*p && n < max_chars) {
        uint32_t c = *p++;
        if (c >= 0x80) {
            if (c < 0xc2 || c > 0xf4)
                continue;
            int extra = c < 0xe0 ? 1 : c < 0xf0 ? 2 : 3;
            c &= 0x7f >> (extra + 1);
            int i = 0;
            while (i < extra && (*p & 0xc0) == 0x80) {
                c = (c << 6) | (*p++ & 0x3f);
                i++;
            }
            if (i != extra || (extra == 2 && c < 0x800) || (extra == 3 && c < 0x10000) ||
                (c >= 0xd800 && c <= 0xdfff) || c > 0x10ffff)
                continue;
        }
        if (c < 0x20 || (c >= 0x7f && c <= 0x9f) || (!n && c == ' '))
            continue;
        out[n++] = c >= 'a' && c <= 'z' ? c - 'a' + 'A' : c;
    }
    while (n && out[n - 1] == ' ')
        n--;
    return n;
}

static float room_label_scale_fade(float scale) {
    return scale <= 0.70f ? 0.0f : scale >= 0.95f ? 1.0f : (scale - 0.70f) * 4.0f;
}

static uint32_t room_label_color(uint32_t caption, float opacity, float scale) {
    if (!caption)
        caption = 0xffb4b4b4u;
    if (opacity <= 0)
        return 0;
    if (opacity > 1)
        opacity = 1;
    uint32_t alpha = (uint32_t)((caption >> 24) * opacity * room_label_scale_fade(scale) + 0.5f);
    return alpha ? (alpha << 24) | (caption & 0xffffffu) : 0;
}

static void room_label_metrics(int display_px, float scale, int *size, int *minimum, int *y, int *width) {
    float factor = (float)display_px / ROOM_LABEL_BASE_DISPLAY * scale;
    *size = (int)(ROOM_LABEL_BASE_SIZE * factor * 65536);
    *minimum = (int)(ROOM_LABEL_MIN_SIZE * factor * 65536);
    *y = (int)(ROOM_LABEL_BASE_Y * factor + 0.5f);
    *width = (int)(ROOM_LABEL_MAX_WIDTH * factor * 65536);
}

static int room_label_fit_size(int size, int minimum, int advance, int width) {
    if (advance <= width || advance <= 0)
        return size;
    int fit = (int)((int64_t)size * width / advance);
    return fit < minimum ? minimum : fit;
}

static int room_label_fit_length(const uint32_t *chars, int len, int size, int width,
                                 int (*measure)(const uint32_t *, int, int, void *), void *ctx, int *advance) {
    *advance = measure(chars, len, size, ctx);
    while (len > 1 && *advance > width)
        *advance = measure(chars, --len, size, ctx);
    return len;
}

static int room_label_fit(const uint32_t *chars, int len, int *size, int minimum, int width,
                          int (*measure)(const uint32_t *, int, int, void *), void *ctx, int *advance) {
    *advance = measure(chars, len, *size, ctx);
    while (*advance > width && *size > minimum) {
        int next = room_label_fit_size(*size, minimum, *advance, width);
        if (next >= *size)
            next = *size - 65536 < minimum ? minimum : *size - 65536;
        *size = next;
        *advance = measure(chars, len, *size, ctx);
    }
    if (*advance > width)
        len = room_label_fit_length(chars, len, *size, width, measure, ctx, advance);
    return len;
}

static int room_label_center_x(int advance) {
    int width_px = (advance + 0x8000) >> 16;
    return -width_px / 2;
}
