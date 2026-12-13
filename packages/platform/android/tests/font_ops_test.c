// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Desktop check for host/font_ops.h:
//   cc -I../host font_ops_test.c -lm && ./a.out [font.ttf]
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "font_ops.h"

#define W 96
#define H 48
static uint32_t px[W * H];
static MoraCanvas canvas = {px, W, W, H};
static MoraClipStack clips;

static unsigned char *read_file(const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    unsigned char *buf = malloc((size_t)n);
    if (buf && fread(buf, 1, (size_t)n, f) != (size_t)n) { free(buf); buf = NULL; }
    fclose(f);
    return buf;
}

static void clear(void) {
    for (int i = 0; i < W * H; i++) px[i] = 0xFF000000u;
    mora_clip_reset(&clips, &canvas);
}

static int lit(int x0, int y0, int x1, int y1) {
    int n = 0;
    for (int y = y0; y < y1; y++)
        for (int x = x0; x < x1; x++)
            if (px[y * W + x] != 0xFF000000u) n++;
    return n;
}

int main(int argc, char **argv) {
    const char *paths[] = {argc > 1 ? argv[1] : "", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                           "/usr/share/fonts/TTF/DejaVuSans.ttf", "/system/fonts/Roboto-Regular.ttf"};
    unsigned char *data = NULL;
    for (size_t i = 0; i < sizeof paths / sizeof *paths && !data; i++) data = read_file(paths[i]);
    if (!data) { printf("SKIP: no TrueType font found\n"); return 0; }
    MoraFont font;
    assert(mora_font_init(&font, data));

    const unsigned char *p = (const unsigned char *)"A\xC3\xA9\xE2\x82\xAC\xFF";
    assert(mora_utf8_next(&p) == 'A');
    assert(mora_utf8_next(&p) == 0xE9);
    assert(mora_utf8_next(&p) == 0x20AC);
    assert(mora_utf8_next(&p) == 0xFFFD && *p == 0);

    assert(mora_font_width(&font, 20, "WW") > mora_font_width(&font, 20, "ii"));
    assert(mora_font_width(&font, 20, "") == 0);
    assert(mora_font_line_height(&font, 20) >= 20);

    clear();
    mora_font_draw(&canvas, mora_clip_top(&clips), &font, 20, 2, 2, "Hello \xC3\xA9", 255, 255, 255, 255);
    assert(lit(0, 0, W, H) > 40);
    assert(lit(0, 30, W, H) == 0);

    clear();
    mora_clip_push(&clips, 0, 0, 8, H);
    mora_font_draw(&canvas, mora_clip_top(&clips), &font, 20, 2, 2, "Hello", 255, 255, 255, 255);
    assert(lit(8, 0, W, H) == 0 && lit(0, 0, 8, H) > 0);

    clear();
    mora_font_draw(&canvas, mora_clip_top(&clips), &font, 20, 2, 2, "Hello", 255, 255, 255, 0);
    assert(lit(0, 0, W, H) == 0);

    clear();
    mora_font_draw(&canvas, mora_clip_top(&clips), &font, 20, -500, -500, "Hello", 255, 255, 255, 255);
    printf("PASS: font_ops\n");
    return 0;
}
