/* The dial's clicks and figures in half degrees and in tenths. */
#include "../tenths.h"

#include <assert.h>
#include <stdio.h>

#define C(degrees) ((int)((degrees) * 65536 + 0.5))

static void shows(double degrees, int tenths, int whole, int part) {
    int w, p, below;
    split_degrees(0, C(degrees), &w, &p, &below, 1, tenths);
    assert(w == whole && p == part && !below);
}

int main(void) {
    assert(step_moved(C(22.84), C(22.86), 1) && step_moved(C(22.86), C(22.84), 1));
    assert(!step_moved(C(22.76), C(22.84), 1) && !step_moved(C(22.84), C(22.86), 0));
    assert(step_moved(C(22.74), C(22.76), 0));
    int clicks[2] = {0, 0};
    for (int t = C(15); t < C(25); t += 256)
        for (int tenths = 0; tenths < 2; tenths++)
            clicks[tenths] += step_moved(t, t + 256, tenths);
    assert(clicks[0] == 20 && clicks[1] == 100);

    shows(22.0, 1, 22, 0);
    shows(22.1, 1, 22, 1);
    shows(22.6, 1, 22, 6);
    shows(22.89453, 1, 22, 9);
    shows(22.96, 1, 23, 0);
    shows(22.1, 0, 22, 0);
    shows(22.6, 0, 22, 5);
    shows(22.89453, 0, 23, 0);

    int whole, part, below;
    /* Others keep the half flag, tenths or not. */
    split_degrees(0, C(22.6), &whole, &part, &below, 0, 1);
    assert(whole == 22 && part == 1 && !below);
    split_degrees(0, -C(3.5), &whole, &part, &below, 0, 1);
    assert(whole == -3 && part == 1 && below);
    split_degrees(1, C(22.5), &whole, &part, &below, 1, 1);
    assert(whole == 73 && part == 0 && !below);

    assert(fit_scale(0x10000, 4, 1) == 0xcccc && fit_scale(0x10000, 6, 0) == 0xcccc);
    assert(fit_scale(0x10000, 5, 1) == 0xb333 && fit_scale(0x10000, 6, 1) == 0x9999);

    uint32_t words[CLICK_WORDS];
    click_words(words, 0x12345678);
    assert(CLICK_WORDS == 7 && words[2] == 0xe59fc008 && words[5] == 0xea000000);
    /* The load reads the address: its own place, 8 on for pc, and #8. */
    assert(words[2 + 2 + 2] == 0x12345678);
    split_words(words, 0x12345678, 0x9abcdef0);
    assert(words[0] == 0xe51ff004 && words[1] == 0x12345678 && words[2] == 0xe51ff004 && words[3] == 0x9abcdef0);
    fit_words(words, 0x13df04, 0x2ec51c);
    assert(words[2] == 0xeb06b982); /* bl 0x2ec51c, at 0x13df0c */
    assert(FIGURE_WORD == 0xe2893000 + '0');
    puts("tenths: ok");
    return 0;
}
