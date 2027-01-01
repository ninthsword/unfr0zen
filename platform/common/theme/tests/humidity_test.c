/* A remote's Humidity screen: 30 to 70 % by the device step, and off. */
#include "../humidity.h"

#include <assert.h>
#include <stdio.h>

static int screen[5], step;
static void turn(int up, int target, int row, int moved) {
    assert(humidity_step(screen, up, step) == moved);
    assert(screen[HUMIDITY_TARGET] == (target < 0 ? HUMIDITY_OFF : target * 0x10000) && screen[HUMIDITY_ROW] == row);
}

/* OnShow chooses the first row whose label covers the target. */
static int expected_row(int humidifier, int percent) {
    int row = humidifier ? 1 : 0;
    int last = humidifier ? 11 : 10;
    for (int label = humidifier ? 10 : 30; label < percent && row < last; label += 5)
        row++;
    return row;
}

static void sweep(int stride) {
    screen[HUMIDITY_IS_HUMIDIFIER] = 1;
    screen[HUMIDITY_TARGET] = HUMIDITY_OFF;
    turn(-1, -1, 0, 0);
    for (int percent = 30; percent <= 70; percent += stride)
        turn(1, percent, expected_row(1, percent), 1);
    turn(1, 70, 11, 0);
    for (int percent = 70 - stride; percent >= 30; percent -= stride)
        turn(-1, percent, expected_row(1, percent), 1);
    turn(-1, -1, 0, 1);

    screen[HUMIDITY_IS_HUMIDIFIER] = 0;
    turn(1, -1, 11, 0);
    for (int percent = 70; percent >= 30; percent -= stride)
        turn(-1, percent, expected_row(0, percent), 1);
    turn(-1, 30, 0, 0);
    for (int percent = 30 + stride; percent <= 70; percent += stride)
        turn(1, percent, expected_row(0, percent), 1);
    turn(1, -1, 11, 1);
}

int main(void) {
    const int steps[] = {1, 2, 5, 10, 0, -1, 3, 25};
    for (unsigned i = 0; i < sizeof steps / sizeof steps[0]; i++) {
        step = steps[i];
        int stride = i < 4 ? step : 5;
        assert(humidity_normalize_step(step) == stride);
        sweep(stride);
        assert(humidity_snap_value(HUMIDITY_OFF, step) == 0);
        assert(humidity_snap_value(-9 * 0x10000 - 1, step) == -10 * 0x10000);
        assert(humidity_snap_value(53 << 16, step) == (53 / stride * stride) << 16);
    }

    step = 5;
    screen[HUMIDITY_TARGET] = 53 << 16;
    turn(1, 55, 5, 1);
    screen[HUMIDITY_TARGET] = 53 << 16;
    turn(-1, 50, 4, 1);

    /* One set before, outside the range: back into it. */
    screen[HUMIDITY_IS_HUMIDIFIER] = 1;
    screen[HUMIDITY_TARGET] = 10 * 0x10000;
    turn(1, 30, 5, 1);
    screen[HUMIDITY_IS_HUMIDIFIER] = 0;
    screen[HUMIDITY_TARGET] = 80 * 0x10000;
    turn(-1, 70, 8, 1);

    uint32_t words[STEP_WORDS];
    step_words(words, 0x14fc5c, 0x12345678, 0x14fca4);
    assert(words[5] == 0xea00000b && words[6] == 0x12345678);
    step_words(words, 0x14fd20, 0, 0x14fca4);
    assert(words[5] == 0xeaffffda);
    snap_words(words, 0x12345678);
    assert(words[0] == 0xe59fc004 && words[1] == 0xe12fff3c && words[2] == 0xea000004 && words[3] == 0x12345678);
    puts("remote humidity: ok");
    return 0;
}
