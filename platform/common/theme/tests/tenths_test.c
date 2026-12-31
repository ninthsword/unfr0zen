/* The dial's clicks and figures in whole and half degrees and in tenths. */
#include "../tenths.h"

#include <assert.h>
#include <stdio.h>

#define C(degrees) ((int)((degrees) * 65536 + 0.5))

static void shows(double degrees, int parts, int whole, int part) {
    int w, p, below;
    split_degrees(0, C(degrees), &w, &p, &below, 1, parts);
    assert(w == whole && p == part && !below);
}

int main(void) {
    assert(step_moved(C(22.84), C(22.86), 10) && step_moved(C(22.86), C(22.84), 10));
    assert(!step_moved(C(22.76), C(22.84), 10) && !step_moved(C(22.84), C(22.86), 2));
    assert(step_moved(C(22.74), C(22.76), 2));
    const int parts[] = {1, 2, 10};
    int clicks[3] = {0, 0, 0};
    for (int t = C(15); t < C(25); t += 256)
        for (int i = 0; i < 3; i++)
            clicks[i] += step_moved(t, t + 256, parts[i]);
    assert(clicks[0] == 10 && clicks[1] == 20 && clicks[2] == 100);

    shows(22.0, 10, 22, 0);
    shows(22.1, 10, 22, 1);
    shows(22.6, 10, 22, 6);
    shows(22.89453, 10, 22, 9);
    shows(22.96, 10, 23, 0);
    shows(22.1, 2, 22, 0);
    shows(22.6, 2, 22, 5);
    shows(22.89453, 2, 23, 0);
    shows(22.4, 1, 22, 0);
    shows(22.6, 1, 23, 0);

    int whole, part, below;
    /* Others keep the half flag, tenths or not. */
    split_degrees(0, C(22.6), &whole, &part, &below, 0, 10);
    assert(whole == 22 && part == 1 && !below);
    split_degrees(0, -C(3.5), &whole, &part, &below, 0, 10);
    assert(whole == -3 && part == 1 && below);
    split_degrees(1, C(22.5), &whole, &part, &below, 1, 10);
    assert(whole == 73 && part == 0 && !below);

    assert(fit_scale(0x10000, 0, 0) == 0xcccc && fit_scale(0x10000, 1, 1) == 0xcccc);
    assert(fit_scale(0x10000, 1, 0) == 0x10000);

    assert(whole_length((const uint32_t[]){'2', '3', '.', '4', 0xb0}, 5) == 2);
    assert(whole_length((const uint32_t[]){'-', '5', ',', '4', 0xb0}, 5) == 2);
    assert(whole_length((const uint32_t[]){'-', '1', '2', 0xb0}, 4) == 3);

    uint32_t words[SPLIT_WORDS];
    click_words(words, 0x12345678);
    assert(CLICK_WORDS == 7 && words[2] == 0xe59fc008 && words[5] == 0xea000000);
    /* The load reads the address: its own place, 8 on for pc, and #8. */
    assert(words[2 + 2 + 2] == 0x12345678);
    split_words(words, (const uint32_t[]){1, 2, 3, 4, 5});
    for (unsigned i = 0; i < SPLIT_WORDS; i += 2)
        assert(words[i] == 0xe51ff004 && words[i + 1] == i / 2 + 1);
    assert(sizeof stock_split >= SPLIT_WORDS * 4);
    assert(called(0x13dd30, stock_measure[MEASURE_CALL]) == 0x3d8bdc && called(0x13de90, stock_draw[0]) == 0x3d2d18);
    assert(called(0x13c3c8, stock_forecast[FORECAST_CALL]) == 0xbcf34);
    assert(call_word(0x13dd30, 0x3d8bdc) == stock_measure[MEASURE_CALL]);
    fit_words(words, 0x13df04, 0x2ec51c);
    assert(words[2] == 0xeb06b982); /* bl 0x2ec51c, at 0x13df0c */
    assert(FIGURE_WORD == 0xe2893000 + '0');
    puts("tenths: ok");
    return 0;
}
