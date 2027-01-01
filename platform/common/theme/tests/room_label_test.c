#include "../room_label.h"

#include <assert.h>

static int advance(const uint32_t *chars, int len, int size, void *ctx) {
    assert(chars == ctx);
    return len * size;
}

static int hinted_advance(const uint32_t *chars, int len, int size, void *ctx) {
    return advance(chars, len, (size + 65535) & ~65535, ctx);
}

int main(void) {
    const char *catalog = "a\tPrimary\nab\tSecond\n";
    assert(!room_is_non_primary("", "ab"));
    assert(!room_is_non_primary(catalog, ""));
    assert(!room_is_non_primary(catalog, "\r\n"));
    assert(!room_is_non_primary("a\tOnly", "a"));
    assert(!room_is_non_primary(catalog, "a"));
    assert(room_is_non_primary(catalog, "ab"));
    assert(room_is_non_primary(catalog, "ab\r\n"));
    assert(!room_is_non_primary(catalog, "abc"));
    assert(!room_is_non_primary("ab\tPrimary\nb\tSecond", "a"));
    assert(!room_is_non_primary("\ninvalid\r\n\tNo ID\na\t\nab\tOnly", "ab"));
    assert(room_is_non_primary("\r\na\tPrimary\ninvalid\nb\t\n\nab\tSecond", "ab"));
    assert(!room_is_non_primary("a\tFirst\nab\tSecond\na\tDuplicate", "a"));

    char label[65];
    const char *rows = "ab\tWrong\na\tLiving 22.9/22.8\nb\tMaster";
    assert(room_label_lookup_catalog(rows, "a\n", label, sizeof label) && !strcmp(label, "Living 22.9/22.8"));
    assert(room_label_lookup_catalog(rows, "b", label, sizeof label) && !strcmp(label, "Master"));
    assert(!room_label_lookup_catalog(rows, "c", label, sizeof label) && !*label);
    assert(!room_label_lookup_catalog("", "a", label, sizeof label));
    assert(!room_label_lookup_catalog(rows, "", label, sizeof label));
    assert(!room_label_lookup_catalog("a\t\n", "a", label, sizeof label));
    char full[68] = "a\t";
    memset(full + 2, 'x', 64);
    full[66] = '\n';
    assert(room_label_lookup_catalog(full, "a", label, sizeof label) && strlen(label) == 64);
    assert(!room_label_lookup_catalog(full, "a", label, 64));

    uint32_t chars[ROOM_LABEL_MAX_CHARS];
    assert(room_label_decode(" \tLiving 2 \t\r\n", chars, 32) == 8);
    assert(chars[0] == 'L' && chars[1] == 'I' && chars[5] == 'G' && chars[6] == ' ' && chars[7] == '2');
    assert(room_label_decode("a\001\177\xc2\x80z", chars, 32) == 2 && chars[0] == 'A' && chars[1] == 'Z');
    assert(room_label_decode("é방🌡", chars, 32) == 3);
    assert(chars[0] == 0xe9 && chars[1] == 0xbc29 && chars[2] == 0x1f321);
    assert(room_label_decode("\x80\xc0\xaf\xe0\x80\xaf\xf0\x80\x80\xaf\xed\xa0\x80\xf4\x90\x80\x80x\xe2\x82",
                             chars, 32) == 1 && chars[0] == 'X');
    assert(room_label_decode("", chars, 32) == 0 && room_label_decode(" \t\r\n", chars, 32) == 0);
    assert(room_label_decode("abc", chars, 0) == 0);
    assert(room_label_decode(full + 2, chars, ROOM_LABEL_MAX_CHARS) == 32 && chars[31] == 'X');

    assert(room_label_scale_fade(0.70f) == 0 && room_label_scale_fade(0.95f) == 1);
    assert(room_label_scale_fade(0.825f) == 0.5f);
    assert(room_label_color(0, 1, 1) == 0xffb4b4b4u);
    assert(room_label_color(0x00ffffff, 1, 1) == 0);
    assert(room_label_color(0x80402010, 2, 1) == 0x80402010);
    assert(room_label_color(0x80402010, 0.5f, 0.825f) == 0x20402010);
    assert(room_label_color(0, -1, 1) == 0 && room_label_color(0, 1, 0.6f) == 0);

    int size, minimum, y, width, measured;
    const int px = 65536;
    room_label_metrics(320, 1, &size, &minimum, &y, &width);
    assert(size == 16 * px && minimum == 28 * px / 3 && y == 75);
    assert(width >= 520 * px / 3 && width <= 520 * px / 3 + 1);
    room_label_metrics(480, 0.875f, &size, &minimum, &y, &width);
    assert(size == 21 * px && y == 98);
    room_label_metrics(480, 1, &size, &minimum, &y, &width);
    assert(size == 24 * px && minimum == 14 * px && y == 112 && width == 260 * px);
    assert(room_label_fit_size(size, minimum, width, width) == size);
    assert(room_label_fit_size(size, minimum, 312 * px, width) == 20 * px);
    assert(room_label_fit_size(size, minimum, 32 * size, width) == minimum);
    int len = room_label_fit_length(chars, 32, minimum, width, advance, chars, &measured);
    assert(len == 18 && measured == 252 * px && measured <= width && measured + minimum > width);
    assert(room_label_fit_length(chars, 8, size, width, advance, chars, &measured) == 8 && measured == 8 * size);
    len = room_label_fit(chars, 8, &size, minimum, width, advance, chars, &measured);
    assert(len == 8 && size == 24 * px && measured == 8 * size);

    int first = room_label_fit_size(size, minimum, hinted_advance(chars, 14, size, chars), width);
    assert(first > minimum && hinted_advance(chars, 14, first, chars) > width);
    len = room_label_fit(chars, 14, &size, minimum, width, hinted_advance, chars, &measured);
    assert(len == 14 && size < first && size > minimum && measured <= width);

    size = 24 * px;
    len = room_label_fit(chars, 32, &size, minimum, width, advance, chars, &measured);
    assert(size == minimum && len == 18 && measured == 252 * px && measured <= width);
    assert(room_label_center_x(101 * px) == -50 && room_label_center_x(101 * px + px / 2) == -51);
    return 0;
}
