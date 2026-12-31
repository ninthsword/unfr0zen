/* A remote's Humidity screen: 30 to 70 % by fives, and off. */
#include "../humidity.h"

#include <assert.h>
#include <stdio.h>

static int screen[5];
static void turn(int up, int target, int row, int moved) {
    assert(humidity_step(screen, up) == moved);
    assert(screen[HUMIDITY_TARGET] == (target < 0 ? HUMIDITY_OFF : target * 0x10000) && screen[HUMIDITY_ROW] == row);
}

int main(void) {
    screen[HUMIDITY_IS_HUMIDIFIER] = 1;
    screen[HUMIDITY_TARGET] = HUMIDITY_OFF;
    turn(-1, -1, 0, 0);
    for (int percent = 30; percent <= 70; percent += 5)
        turn(1, percent, percent < 60 ? percent / 5 - 1 : 11, 1);
    turn(1, 70, 11, 0);
    for (int percent = 65; percent >= 30; percent -= 5)
        turn(-1, percent, percent < 60 ? percent / 5 - 1 : 11, 1);
    turn(-1, -1, 0, 1);

    screen[HUMIDITY_IS_HUMIDIFIER] = 0;
    turn(1, -1, 11, 0);
    for (int percent = 70; percent >= 30; percent -= 5)
        turn(-1, percent, percent / 5 - 6, 1);
    turn(-1, 30, 0, 0);
    for (int percent = 35; percent <= 70; percent += 5)
        turn(1, percent, percent / 5 - 6, 1);
    turn(1, -1, 11, 1);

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
    puts("remote humidity: ok");
    return 0;
}
