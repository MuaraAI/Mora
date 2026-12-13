// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// TrueType text for the Android canvas, on top of the vendored stb_truetype
// (public domain). No Android dependencies, so tests/font_ops_test.c runs on desktop.
#ifndef MORA_FONT_OPS_H
#define MORA_FONT_OPS_H
#include <stdlib.h>
#include "canvas_ops.h"

#define STB_TRUETYPE_IMPLEMENTATION
#include "vendor/stb_truetype.h"

typedef struct {
    stbtt_fontinfo info;
    unsigned char *data; /* owned */
} MoraFont;

// Takes ownership of `data` on success. Returns 0 if the bytes are not a TrueType font.
static inline int mora_font_init(MoraFont *f, unsigned char *data) {
    if (!stbtt_InitFont(&f->info, data, stbtt_GetFontOffsetForIndex(data, 0))) {
        return 0;
    }
    f->data = data;
    return 1;
}

// Next code point from UTF-8; invalid bytes decode as U+FFFD and consume one byte.
static inline int32_t mora_utf8_next(const unsigned char **p) {
    const unsigned char *s = *p;
    int32_t cp = 0xFFFD;
    int n = 1;
    if (s[0] < 0x80) {
        cp = s[0];
    } else if ((s[0] & 0xE0) == 0xC0 && (s[1] & 0xC0) == 0x80) {
        cp = ((s[0] & 0x1F) << 6) | (s[1] & 0x3F);
        n = 2;
        if (cp < 0x80) { cp = 0xFFFD; }
    } else if ((s[0] & 0xF0) == 0xE0 && (s[1] & 0xC0) == 0x80 && (s[2] & 0xC0) == 0x80) {
        cp = ((s[0] & 0x0F) << 12) | ((s[1] & 0x3F) << 6) | (s[2] & 0x3F);
        n = 3;
        if (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF)) { cp = 0xFFFD; }
    } else if ((s[0] & 0xF8) == 0xF0 && (s[1] & 0xC0) == 0x80 && (s[2] & 0xC0) == 0x80 &&
               (s[3] & 0xC0) == 0x80) {
        cp = ((s[0] & 0x07) << 18) | ((s[1] & 0x3F) << 12) | ((s[2] & 0x3F) << 6) | (s[3] & 0x3F);
        n = 4;
        if (cp < 0x10000 || cp > 0x10FFFF) { cp = 0xFFFD; }
    }
    *p = s + n;
    return cp;
}

// Line height in pixels for a font drawn at `px` pixels tall.
static inline int64_t mora_font_line_height(const MoraFont *f, int64_t px) {
    int asc, desc, gap;
    stbtt_GetFontVMetrics(&f->info, &asc, &desc, &gap);
    float scale = stbtt_ScaleForPixelHeight(&f->info, (float)px);
    return (int64_t)ceilf((float)(asc - desc + gap) * scale);
}

static inline int64_t mora_font_width(const MoraFont *f, int64_t px, const char *text) {
    float scale = stbtt_ScaleForPixelHeight(&f->info, (float)px);
    float x = 0;
    const unsigned char *p = (const unsigned char *)text;
    while (*p) {
        int32_t cp = mora_utf8_next(&p);
        int adv, lsb;
        stbtt_GetCodepointHMetrics(&f->info, cp, &adv, &lsb);
        x += (float)adv * scale;
        if (*p) {
            int32_t next_cp = 0;
            const unsigned char *q = p;
            next_cp = mora_utf8_next(&q);
            x += (float)stbtt_GetCodepointKernAdvance(&f->info, cp, next_cp) * scale;
        }
    }
    return (int64_t)ceilf(x);
}

// Draws `text` with its line box starting at (x, y). Glyph coverage scales `a`.
// Rasterizes each glyph per call; add an atlas only if profiling says so.
static inline void mora_font_draw(const MoraCanvas *c, MoraClip clip, const MoraFont *f,
                                  int64_t px, int64_t x, int64_t y, const char *text,
                                  int r, int g, int b, int a) {
    float scale = stbtt_ScaleForPixelHeight(&f->info, (float)px);
    int asc, desc, gap;
    stbtt_GetFontVMetrics(&f->info, &asc, &desc, &gap);
    int64_t baseline = y + (int64_t)lroundf((float)asc * scale);
    float pen = (float)x;
    const unsigned char *p = (const unsigned char *)text;
    while (*p) {
        int32_t cp = mora_utf8_next(&p);
        int adv, lsb, w, h, xo, yo;
        stbtt_GetCodepointHMetrics(&f->info, cp, &adv, &lsb);
        unsigned char *bmp = stbtt_GetCodepointBitmap(&f->info, scale, scale, cp, &w, &h, &xo, &yo);
        if (bmp) {
            for (int row = 0; row < h; row++) {
                int64_t py = baseline + yo + row;
                if (py < clip.y0 || py >= clip.y1) { continue; }
                for (int col = 0; col < w; col++) {
                    int64_t pxx = (int64_t)lroundf(pen) + xo + col;
                    if (pxx < clip.x0 || pxx >= clip.x1) { continue; }
                    int cov = bmp[row * w + col];
                    if (cov == 0) { continue; }
                    uint32_t *dst = &c->pixels[py * c->stride + pxx];
                    *dst = mora_blend_px(*dst, r, g, b, cov * a / 255);
                }
            }
            stbtt_FreeBitmap(bmp, NULL);
        }
        pen += (float)adv * scale;
        if (*p) {
            const unsigned char *q = p;
            pen += (float)stbtt_GetCodepointKernAdvance(&f->info, cp, mora_utf8_next(&q)) * scale;
        }
    }
}

#endif
