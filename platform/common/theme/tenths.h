/* The dial in tenths of a degree Celsius. nlclient keeps the setpoint far
 * finer than it shows: turning the ring clicks as it passes from one half
 * degree to the next, and the big figures are the whole degrees with a small
 * "5" beside them on a half. While stock_temperature_rounding is off both go
 * by tenths instead, the small figure any digit.
 *
 * Three places in nlclient's code change, as unfr0zen-core's nlclient::tenths
 * finds them: the ring's test of the two setpoints calls moved() (CLICK), the
 * function splitting a temperature into the figures shown jumps to split()
 * (SPLIT), and the figure drawn is the split's part (FIGURE).
 *
 * The weather Farsight shows has its temperature now in tenths likewise, by
 * three places more. The function writing a temperature as text takes the
 * digit after its decimal mark from the split (TEXT); the weather's call of it
 * asks for one, and says it is the weather's (WEATHER); and fitted() shrinks
 * the longer text to stay on the round screen (FIT). The forecast's
 * temperatures stay whole. */
#include <stdint.h>

/* nlclient's words at each place, checked before any is changed. */
static const uint32_t stock_click[] = {0xe2873901, 0xe2857901, 0xe0277003, 0xe3c77c7f,
                                       0xe3c770ff, 0xe2577000, 0x13a07001};
static const uint32_t stock_split[] = {0xe92d4070, 0xe3500000, 0xe59d6010, 0xe1a05003, 0xe3a03000,
                                       0xe1a00001, 0xe1a04002, 0xe5863000, 0x1a00000d, 0xe1a00081};
static const uint32_t stock_figure[] = {0xe3a03035, 0xe1a00004, 0xe1cd33b4};
static const uint32_t stock_text[] = {0xe3a02000, 0xe28d200c, 0xeb08bd64}; /* its call of the split */
static const uint32_t stock_digit[] = {0xe3530000, 0x13a01035, 0x03a01030};
static const uint32_t stock_weather[] = {0xe3a03004, 0xe1a01000, 0xe58d3000, 0xe1a00009, 0xe59620c0};
static const uint32_t stock_fit[] = {0xe1a00007, 0xe30c1ccc, 0xebfcd143, 0xe1a07000, 0xe30c1ccc};
/* The digit's words, past the split's call. */
#define TEXT_DIGIT  0xe8
#define CLICK_WORDS (sizeof(stock_click) / sizeof(uint32_t))
#define SPLIT_WORDS 4

/* The setpoint before the turn is in r7, after it in r5; the answer goes in
 * r7. nlclient calls a method next, so the call may take the other registers. */
static inline void click_words(uint32_t *words, uint32_t moved) {
    words[0] = 0xe1a00007; /* mov r0, r7 */
    words[1] = 0xe1a01005; /* mov r1, r5 */
    words[2] = 0xe59fc008; /* ldr ip, [pc, #8] */
    words[3] = 0xe12fff3c; /* blx ip */
    words[4] = 0xe1a07000; /* mov r7, r0 */
    words[5] = 0xea000000; /* b past the address */
    words[6] = moved;
}
/* What is left of the split's own code is never run: fitted()'s jump, which a
 * bl reaches, is there. */
static inline void split_words(uint32_t *words, uint32_t split, uint32_t fitted) {
    words[0] = 0xe51ff004; /* ldr pc, [pc, #-4] */
    words[1] = split;
    words[2] = 0xe51ff004;
    words[3] = fitted;
}
/* In place of picking "5" or "0": the part's digit. */
static const uint32_t digit_words[] = {0xe2831030 /* add r1, r3, #0x30 */, 0xe1a00000, 0xe1a00000 /* nop */};
/* The text's options: the degree sign (4), a decimal unless it is 0 (1), and
 * one nlclient has no use for, by which split() knows the weather. */
#define TEXT_WEATHER 0x10
#define WEATHER_WORD (0xe3a03000 | TEXT_WEATHER | 4 | 1) /* mov r3, # */
/* The text's length is in r0 and its scale in r7, which takes the result. */
static inline void fit_words(uint32_t *words, uint32_t at, uint32_t jump) {
    words[0] = 0xe1a01000;                                          /* mov r1, r0 */
    words[1] = 0xe1a00007;                                          /* mov r0, r7 */
    words[2] = 0xeb000000 | (((jump - (at + 16)) >> 2) & 0xffffff); /* bl jump */
}
#define FIGURE_WORD 0xe2893030 /* add r3, sb, #0x30: the part's digit, sb the part */

/* A 16.16 temperature in steps of 1/`parts` degree, to the nearest. */
static inline int in_steps(int t, int parts) {
    return (t * parts + 0x8000) >> 16;
}
/* Whether a turn from `before` to `after` clicks. */
static inline int step_moved(int before, int after, int tenths) {
    int parts = tenths ? 10 : 2;
    return in_steps(before, parts) != in_steps(after, parts);
}
/* nlclient's split of a Celsius 16.16 temperature: the whole degrees, the
 * part beside them and whether it is below 0. `figures` for the dial's
 * figures, whose part is the digit drawn; others take 1 for a half. */
static inline void split_degrees(int fahrenheit, int t, int *whole, int *part, int *below, int figures, int tenths) {
    int size = t < 0 ? -t : t;
    if (fahrenheit) {
        int scaled = (size * 9 + 2) / 5;
        *whole = ((t < 0 ? -scaled : scaled) + 0x208000) >> 16;
        *part = 0;
        *below = *whole < 0;
        return;
    }
    int parts = figures && tenths ? 10 : 2, steps = in_steps(size, parts);
    *below = t < 0 && steps;
    *whole = *below ? -(steps / parts) : steps / parts;
    *part = steps % parts;
    if (figures && parts == 2)
        *part *= 5;
}
/* The scale of a weather temperature of four characters or more: nlclient's
 * 0.8, less for the lengths a tenth makes. */
static inline int fit_scale(int scale, int length, int tenths) {
    int by = !tenths || length <= 4 ? 0xcccc : length == 5 ? 0xb333 : 0x9999;
    return (int)(((long long)scale * by + 0x8000) >> 16);
}
