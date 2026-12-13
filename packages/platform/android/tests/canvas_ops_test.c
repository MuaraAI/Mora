// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Desktop check for host/canvas_ops.h: cc -I../host canvas_ops_test.c -lm && ./a.out
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "canvas_ops.h"

#define W 16
#define H 16
static uint32_t px[W * H];
static MoraCanvas canvas = {px, W, W, H};
static MoraClipStack clips;

static void clear(void) {
    for (int i = 0; i < W * H; i++) px[i] = 0xFF000000u;
    mora_clip_reset(&clips, &canvas);
}
static uint32_t at(int x, int y) { return px[y * W + x]; }

int main(void) {
    /* opaque fill: R in the low byte */
    clear();
    mora_canvas_fill(&canvas, mora_clip_top(&clips), 2, 2, 4, 4, 255, 0, 0, 255);
    assert(at(2, 2) == 0xFF0000FFu && at(5, 5) == 0xFF0000FFu && at(6, 6) == 0xFF000000u);

    /* 50% white over black is mid grey; alpha 0 changes nothing */
    clear();
    mora_canvas_fill(&canvas, mora_clip_top(&clips), 0, 0, 2, 2, 255, 255, 255, 128);
    assert((at(0, 0) & 255u) == 128u);
    mora_canvas_fill(&canvas, mora_clip_top(&clips), 4, 4, 2, 2, 255, 255, 255, 0);
    assert(at(4, 4) == 0xFF000000u);

    /* out-of-range values clamp, off-canvas rects are safe */
    clear();
    mora_canvas_fill(&canvas, mora_clip_top(&clips), -5, -5, 100, 100, 300, -4, 0, 999);
    assert(at(0, 0) == 0xFF0000FFu && at(15, 15) == 0xFF0000FFu);
    mora_canvas_fill(&canvas, mora_clip_top(&clips), 100, 100, 5, 5, 1, 1, 1, 255);

    /* clip limits fills, nests by intersection, and pop restores it */
    clear();
    assert(mora_clip_push(&clips, 4, 4, 8, 8));
    mora_canvas_fill(&canvas, mora_clip_top(&clips), 0, 0, W, H, 0, 255, 0, 255);
    assert(at(3, 3) == 0xFF000000u && at(4, 4) == 0xFF00FF00u && at(12, 12) == 0xFF000000u);
    assert(mora_clip_push(&clips, 8, 8, 100, 100));
    mora_canvas_fill(&canvas, mora_clip_top(&clips), 0, 0, W, H, 0, 0, 255, 255);
    assert(at(7, 7) == 0xFF00FF00u && at(8, 8) == 0xFFFF0000u && at(12, 12) == 0xFF000000u);
    assert(mora_clip_pop(&clips) && mora_clip_pop(&clips));
    assert(!mora_clip_pop(&clips)); /* base clip stays */
    for (int i = 1; i < MORA_CLIP_DEPTH; i++) assert(mora_clip_push(&clips, 0, 0, W, H));
    assert(!mora_clip_push(&clips, 0, 0, W, H)); /* full stack is refused */

    /* rounded rect: corner pixel stays empty, centre is solid, edge is partial */
    clear();
    mora_canvas_round(&canvas, mora_clip_top(&clips), 0, 0, 16, 16, 6, 255, 255, 255, 255);
    assert(at(0, 0) == 0xFF000000u);
    assert(at(8, 8) == 0xFFFFFFFFu && at(8, 0) == 0xFFFFFFFFu);
    uint32_t edge = at(1, 1) & 255u;
    assert(edge > 0u && edge < 255u);
    clear(); /* radius larger than half the side is capped, not undefined */
    mora_canvas_round(&canvas, mora_clip_top(&clips), 0, 0, 16, 16, 1000, 255, 255, 255, 255);
    assert(at(8, 8) == 0xFFFFFFFFu && at(0, 0) == 0xFF000000u);

    /* image: blits, alpha blends, and a short buffer is rejected without drawing */
    clear();
    uint8_t img[2 * 2 * 4] = {255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 0};
    assert(mora_canvas_image(&canvas, mora_clip_top(&clips), 3, 3, 2, 2, img, sizeof img));
    assert(at(3, 3) == 0xFF0000FFu && at(4, 3) == 0xFF00FF00u && at(3, 4) == 0xFFFF0000u);
    assert(at(4, 4) == 0xFF000000u); /* alpha 0 pixel */
    clear();
    assert(!mora_canvas_image(&canvas, mora_clip_top(&clips), 0, 0, 2, 2, img, 15));
    assert(at(0, 0) == 0xFF000000u);
    assert(!mora_canvas_image(&canvas, mora_clip_top(&clips), 0, 0, 20000, 2, img, 1 << 30));
    assert(!mora_canvas_image(&canvas, mora_clip_top(&clips), 0, 0, 2, 2, NULL, 16));

    puts("PASS: canvas_ops");
    return 0;
}
