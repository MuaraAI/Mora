// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// PNG/JPEG decoding (vendored stb_image, public domain) and scaled drawing for the
// Android canvas. No Android dependencies, so tests/image_ops_test.c runs on desktop.
#ifndef MORA_IMAGE_OPS_H
#define MORA_IMAGE_OPS_H
#include <stdlib.h>
#include "canvas_ops.h"

#define STBI_ONLY_PNG
#define STBI_ONLY_JPEG
#define STBI_NO_STDIO
#define STBI_MAX_DIMENSIONS MORA_IMAGE_MAX_SIDE
#define STB_IMAGE_IMPLEMENTATION
#include "vendor/stb_image.h"

#define MORA_IMAGE_MAX_PIXELS (32 * 1024 * 1024)

typedef struct {
    uint8_t *rgba; /* straight alpha, owned */
    int64_t width;
    int64_t height;
} MoraImage;

// Returns 1 and fills `out` for a PNG or JPEG; 0 for anything else or an oversized image.
static inline int mora_image_decode(const uint8_t *data, int64_t len, MoraImage *out) {
    int w, h, comp;
    if (data == NULL || len <= 0 || len > INT32_MAX) {
        return 0;
    }
    if (!stbi_info_from_memory(data, (int)len, &w, &h, &comp) || w <= 0 || h <= 0 ||
        (int64_t)w * h > MORA_IMAGE_MAX_PIXELS) {
        return 0;
    }
    uint8_t *px = stbi_load_from_memory(data, (int)len, &w, &h, &comp, 4);
    if (!px) {
        return 0;
    }
    out->rgba = px;
    out->width = w;
    out->height = h;
    return 1;
}

static inline void mora_image_free(MoraImage *img) {
    stbi_image_free(img->rgba);
    img->rgba = NULL;
}

// Draws the image stretched to w x h with nearest-neighbour sampling.
// Downscaling a photo this way is blocky; add filtering when it matters.
static inline int mora_canvas_image_scaled(const MoraCanvas *c, MoraClip clip, int64_t x,
                                           int64_t y, int64_t w, int64_t h,
                                           const MoraImage *img) {
    if (img == NULL || img->rgba == NULL || w <= 0 || h <= 0 || w > MORA_IMAGE_MAX_SIDE ||
        h > MORA_IMAGE_MAX_SIDE) {
        return 0;
    }
    MoraClip v;
    if (!mora_visible(c, clip, x, y, w, h, &v)) {
        return 1;
    }
    for (int64_t py = v.y0; py < v.y1; py++) {
        uint32_t *row = c->pixels + py * c->stride;
        int64_t sy = (py - y) * img->height / h;
        for (int64_t px = v.x0; px < v.x1; px++) {
            const uint8_t *s = img->rgba + (sy * img->width + (px - x) * img->width / w) * 4;
            row[px] = mora_blend_px(row[px], s[0], s[1], s[2], s[3]);
        }
    }
    return 1;
}
#endif
