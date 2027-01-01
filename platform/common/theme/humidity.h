/* A remote thermostat's humidity (crates/nestlocal/src/thermostat/remote.rs).
 *
 * The room's: nlclient reads it in one place, its globals' method, whose code
 * jumps to room_humidity() (ROOM), which gives what Home Assistant sent, and
 * the base's own sensor while it sends none.
 *
 * The target's: the Humidity screen steps by 5 % a click, 10 to 60 % for a
 * humidifier and 30 to 80 % for a dehumidifier. On a remote it steps through
 * 30 to 70 % for both by 1, 2, 5 (default) or 10 %. Loading the target
 * rounds down to that step (SNAP). Down and up call humidity_step()
 * (STEP_DOWN, STEP_UP), and the most a humidifier's target may be as the
 * screen opens goes up with it (MOST).
 *
 * The places are those of the one build whose words these are. ROOM is by its
 * distance from the bound current_humidity, another method beside it, which
 * only the sensors' list reads; the others by theirs from ROOM. */
#include <stdint.h>

static const uint32_t stock_room[] = {0xe59000d0, 0xe5903000, 0xe593304c, 0xe12fff13};
static const uint32_t stock_step_down[] = {0xe5945010, 0xe5943008, 0xe3550000, 0x12452001,
                                           0x01a02005, 0x13a05001, 0xe3530000};
static const uint32_t stock_step_up[] = {0xe5943010, 0xe5942008, 0xe353000b, 0x12833001,
                                         0x13a05001, 0x03a05000, 0xe3520000};
static const uint32_t stock_snap[] = {0xe1a03840, 0xe3062667, 0xe3462666, 0xe1a00fc0,
                                      0xe0c32392, 0xe06000c3, 0xe0800100, 0xe1a00800};
static const uint32_t stock_most[] = {0xe353070f /* cmp r3, #60 % */, 0xda00000a};
#define MOST_WORD 0xe3530846 /* cmp r3, #70 % */
#define ROOM      0x28
#define STEP_DOWN 0xa239c
#define STEP_UP   0xa2460
#define STEP_DONE 0xa23e4 /* where both go on: the ring's count cleared, a click for 1 in r5 */
#define SNAP      0xa2a68
#define MOST      0xa2ab4
#define STEP_WORDS 7
#define SNAP_WORDS 4

/* The Humidity screen's fields: whether it is a humidifier's, its target in
 * 16.16 % or HUMIDITY_OFF, and the row of its drawing, of 12: a humidifier's
 * are off and 10 to 60, a dehumidifier's 30 to 80 and off. */
enum { HUMIDITY_IS_HUMIDIFIER = 2, HUMIDITY_TARGET = 3, HUMIDITY_ROW = 4 };
#define HUMIDITY_OFF          (-0x10000)
#define HUMIDITY_LEAST        30
#define HUMIDITY_GREATEST     70
#define HUMIDITY_STEP_DEFAULT 5

static inline int humidity_normalize_step(int step) {
    return step == 1 || step == 2 || step == 5 || step == 10 ? step : HUMIDITY_STEP_DEFAULT;
}

static inline int humidity_snap_value(int raw, int step) {
    step = humidity_normalize_step(step);
    int percent = raw >> 16;
    if (raw < 0)
        return (percent / 5) * 5 * 0x10000;
    return (percent / step) * step * 0x10000;
}

/* Call with the target in r0, then skip the rest of the stock rounding. */
static inline void snap_words(uint32_t *words, uint32_t snap_fn) {
    words[0] = 0xe59fc004; /* ldr ip, [pc, #4] */
    words[1] = 0xe12fff3c; /* blx ip */
    words[2] = 0xea000004; /* b SNAP + 32 */
    words[3] = snap_fn;
}

/* The row nlclient draws a target by. */
static inline int humidity_row(int humidifier, int percent) {
    if (percent < 0)
        return humidifier ? 0 : 11;
    int bucket = (percent + 4u) / 5;
    if (humidifier) {
        int row = bucket - 1;
        return row < 1 ? 1 : row > 11 ? 11 : row;
    }
    int row = bucket - 6;
    return row < 0 ? 0 : row > 10 ? 10 : row;
}
/* Turns the target one step up (1) or down (-1); whether it moved. Off is
 * below a humidifier's least and above a dehumidifier's greatest. */
static inline int humidity_step(int *screen, int up, int step) {
    step = humidity_normalize_step(step);
    int humidifier = screen[HUMIDITY_IS_HUMIDIFIER] != 0, was = screen[HUMIDITY_TARGET];
    int percent = was < 0 ? -1 : was >> 16;
    if (percent < 0)
        percent = humidifier ? (up > 0 ? HUMIDITY_LEAST : -1) : (up < 0 ? HUMIDITY_GREATEST : -1);
    else if (percent < HUMIDITY_LEAST)
        percent = up > 0 ? HUMIDITY_LEAST : (humidifier ? -1 : HUMIDITY_LEAST);
    else if (percent > HUMIDITY_GREATEST)
        percent = up < 0 ? HUMIDITY_GREATEST : (!humidifier ? -1 : HUMIDITY_GREATEST);
    else if (up > 0) {
        percent = (percent / step + 1) * step;
        if (percent > HUMIDITY_GREATEST)
            percent = !humidifier ? -1 : HUMIDITY_GREATEST;
    } else {
        percent = ((percent - 1) / step) * step;
        if (percent < HUMIDITY_LEAST)
            percent = humidifier ? -1 : HUMIDITY_LEAST;
    }
    screen[HUMIDITY_TARGET] = percent < 0 ? HUMIDITY_OFF : percent * 0x10000;
    screen[HUMIDITY_ROW] = humidity_row(humidifier, percent);
    return screen[HUMIDITY_TARGET] != was;
}

/* The screen is in r4; its method table goes back in r1. */
static inline void step_words(uint32_t *words, uint32_t at, uint32_t step, uint32_t done) {
    words[0] = 0xe1a00004;                                                       /* mov r0, r4 */
    words[1] = 0xe59fc00c;                                                       /* ldr ip, [pc, #12] */
    words[2] = 0xe12fff3c;                                                       /* blx ip */
    words[3] = 0xe1a05000;                                                       /* mov r5, r0 */
    words[4] = 0xe5941000;                                                       /* ldr r1, [r4] */
    words[5] = 0xea000000 | (((done - (at + 5 * 4 + 8)) >> 2) & 0xffffff);       /* b done */
    words[6] = step;
}
