// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Desktop check for host/image_ops.h: cc -I../host image_ops_test.c -lm && ./a.out
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "image_ops.h"

/* A 2x2 PNG (red, green / blue, transparent white) and a solid red 16x16 JPEG. */
static const uint8_t png2x2[] = {137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 20, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31, 4, 89, 24, 193, 52, 3, 35, 0, 63, 0, 6, 1, 140, 211, 117, 152, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130};
static const uint8_t jpg16[] = {255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 255, 219, 0, 67, 0, 2, 1, 1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 4, 3, 2, 2, 2, 2, 5, 4, 4, 3, 4, 6, 5, 6, 6, 6, 5, 6, 6, 6, 7, 9, 8, 6, 7, 9, 7, 6, 6, 8, 11, 8, 9, 10, 10, 10, 10, 10, 6, 8, 11, 12, 11, 10, 12, 9, 10, 10, 10, 255, 219, 0, 67, 1, 2, 2, 2, 2, 2, 2, 5, 3, 3, 5, 10, 7, 6, 7, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 255, 192, 0, 17, 8, 0, 16, 0, 16, 3, 1, 34, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 31, 0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 16, 0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0, 4, 17, 5, 18, 33, 49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177, 193, 21, 82, 209, 240, 36, 51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42, 52, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 196, 0, 31, 1, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 17, 0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119, 0, 1, 2, 3, 17, 4, 5, 33, 49, 6, 18, 65, 81, 7, 97, 113, 19, 34, 50, 129, 8, 20, 66, 145, 161, 177, 193, 9, 35, 51, 82, 240, 21, 98, 114, 209, 10, 22, 36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40, 41, 42, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228, 229, 230, 231, 232, 233, 234, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 248, 190, 138, 40, 175, 229, 51, 253, 252, 63, 255, 217};
#define W 8
#define H 8
static uint32_t px[W * H];
static MoraCanvas canvas = {px, W, W, H};
static MoraClipStack clips;

static void clear(void) {
    for (int i = 0; i < W * H; i++) px[i] = 0xFF000000u;
    mora_clip_reset(&clips, &canvas);
}

int main(void) {
    MoraImage img;
    assert(mora_image_decode(png2x2, sizeof png2x2, &img));
    assert(img.width == 2 && img.height == 2);
    assert(img.rgba[0] == 255 && img.rgba[1] == 0 && img.rgba[4 + 1] == 255 && img.rgba[12 + 3] == 0);

    /* 4x scale: each source pixel becomes a 4x4 block; the transparent one leaves the background */
    clear();
    assert(mora_canvas_image_scaled(&canvas, mora_clip_top(&clips), 0, 0, 8, 8, &img));
    assert(px[0] == 0xFF0000FFu && px[7] == 0xFF00FF00u);
    assert(px[7 * W] == 0xFFFF0000u && px[7 * W + 7] == 0xFF000000u);

    /* clipped and offscreen draws stay in bounds */
    clear();
    mora_clip_push(&clips, 0, 0, 4, 4);
    assert(mora_canvas_image_scaled(&canvas, mora_clip_top(&clips), 0, 0, 8, 8, &img));
    assert(px[7] == 0xFF000000u && px[0] == 0xFF0000FFu);
    assert(mora_canvas_image_scaled(&canvas, mora_clip_top(&clips), -100, -100, 8, 8, &img));
    mora_image_free(&img);

    MoraImage jpg;
    assert(mora_image_decode(jpg16, sizeof jpg16, &jpg));
    assert(jpg.width == 16 && jpg.height == 16 && jpg.rgba[0] > 240 && jpg.rgba[1] < 16 && jpg.rgba[3] == 255);
    mora_image_free(&jpg);

    /* garbage, truncated PNG, and empty input are rejected */
    uint8_t junk[16] = {1, 2, 3};
    assert(!mora_image_decode(junk, sizeof junk, &img));
    assert(!mora_image_decode(png2x2, 20, &img));
    assert(!mora_image_decode(png2x2, 0, &img));
    assert(!mora_image_decode(NULL, 10, &img));
    printf("PASS: image_ops\n");
    return 0;
}
