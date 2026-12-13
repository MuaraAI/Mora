// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Pixel operations for the Android canvas. No Android dependencies, so the
// desktop test in tests/canvas_ops_test.c can run them. Pixels are RGBA_8888
// words laid out as 0xAABBGGRR; the destination stays opaque.
#ifndef MORA_CANVAS_OPS_H
#define MORA_CANVAS_OPS_H
#include <math.h>
#include <stddef.h>
#include <stdint.h>

#define MORA_CLIP_DEPTH 8
#define MORA_IMAGE_MAX_SIDE 16384

typedef struct {
    uint32_t *pixels;
    int64_t stride; /* in pixels */
    int64_t width;
    int64_t height;
} MoraCanvas;

typedef struct {
    int64_t x0, y0, x1, y1;
} MoraClip;

typedef struct {
    MoraClip rects[MORA_CLIP_DEPTH];
    int depth;
} MoraClipStack;

static inline int64_t mora_min(int64_t a, int64_t b) { return a < b ? a : b; }
static inline int64_t mora_max(int64_t a, int64_t b) { return a > b ? a : b; }
static inline int mora_clamp255(int64_t v) { return (int)(v < 0 ? 0 : (v > 255 ? 255 : v)); }

static inline void mora_clip_reset(MoraClipStack *s, const MoraCanvas *c) {
    s->rects[0] = (MoraClip){0, 0, c->width, c->height};
    s->depth = 1;
}

static inline MoraClip mora_clip_top(const MoraClipStack *s) { return s->rects[s->depth - 1]; }

/* Intersects with the current clip. Returns 0 when the stack is full. */
static inline int mora_clip_push(MoraClipStack *s, int64_t x, int64_t y, int64_t w, int64_t h) {
    if (s->depth >= MORA_CLIP_DEPTH) {
        return 0;
    }
    MoraClip top = mora_clip_top(s);
    MoraClip next = {mora_max(x, top.x0), mora_max(y, top.y0),
                     mora_min(w > 0 ? x + w : x, top.x1), mora_min(h > 0 ? y + h : y, top.y1)};
    if (next.x1 < next.x0) next.x1 = next.x0;
    if (next.y1 < next.y0) next.y1 = next.y0;
    s->rects[s->depth++] = next;
    return 1;
}

/* The base clip (the whole canvas) cannot be popped. */
static inline int mora_clip_pop(MoraClipStack *s) {
    if (s->depth <= 1) {
        return 0;
    }
    s->depth--;
    return 1;
}

static inline uint32_t mora_blend_px(uint32_t dst, int r, int g, int b, int a) {
    if (a <= 0) {
        return dst;
    }
    if (a >= 255) {
        return 0xFF000000u | ((uint32_t)b << 16) | ((uint32_t)g << 8) | (uint32_t)r;
    }
    int dr = (int)(dst & 255u), dg = (int)((dst >> 8) & 255u), db = (int)((dst >> 16) & 255u);
    dr = (r * a + dr * (255 - a) + 127) / 255;
    dg = (g * a + dg * (255 - a) + 127) / 255;
    db = (b * a + db * (255 - a) + 127) / 255;
    return 0xFF000000u | ((uint32_t)db << 16) | ((uint32_t)dg << 8) | (uint32_t)dr;
}

static inline int mora_visible(const MoraCanvas *c, MoraClip clip, int64_t x, int64_t y, int64_t w,
                               int64_t h, MoraClip *out) {
    if (w <= 0 || h <= 0) {
        return 0;
    }
    out->x0 = mora_max(mora_max(x, clip.x0), 0);
    out->y0 = mora_max(mora_max(y, clip.y0), 0);
    out->x1 = mora_min(mora_min(x + w, clip.x1), c->width);
    out->y1 = mora_min(mora_min(y + h, clip.y1), c->height);
    return out->x0 < out->x1 && out->y0 < out->y1;
}

static inline void mora_canvas_fill(const MoraCanvas *c, MoraClip clip, int64_t x, int64_t y,
                                    int64_t w, int64_t h, int64_t r, int64_t g, int64_t b,
                                    int64_t a) {
    MoraClip v;
    if (!mora_visible(c, clip, x, y, w, h, &v)) {
        return;
    }
    int ri = mora_clamp255(r), gi = mora_clamp255(g), bi = mora_clamp255(b), ai = mora_clamp255(a);
    for (int64_t py = v.y0; py < v.y1; py++) {
        uint32_t *row = c->pixels + py * c->stride;
        for (int64_t px = v.x0; px < v.x1; px++) {
            row[px] = mora_blend_px(row[px], ri, gi, bi, ai);
        }
    }
}

/* Rounded rectangle with a one-pixel anti-aliased edge. The radius is capped at half the shorter side. */
static inline void mora_canvas_round(const MoraCanvas *c, MoraClip clip, int64_t x, int64_t y,
                                     int64_t w, int64_t h, int64_t radius, int64_t r, int64_t g,
                                     int64_t b, int64_t a) {
    MoraClip v;
    if (!mora_visible(c, clip, x, y, w, h, &v)) {
        return;
    }
    if (radius < 0) radius = 0;
    if (radius * 2 > mora_min(w, h)) radius = mora_min(w, h) / 2;
    int ri = mora_clamp255(r), gi = mora_clamp255(g), bi = mora_clamp255(b), ai = mora_clamp255(a);
    float half_w = (float)w / 2.0f, half_h = (float)h / 2.0f;
    float cx = (float)x + half_w, cy = (float)y + half_h;
    float inner_x = half_w - (float)radius, inner_y = half_h - (float)radius;
    for (int64_t py = v.y0; py < v.y1; py++) {
        uint32_t *row = c->pixels + py * c->stride;
        float dy = fabsf((float)py + 0.5f - cy) - inner_y;
        if (dy < 0.0f) dy = 0.0f;
        for (int64_t px = v.x0; px < v.x1; px++) {
            float dx = fabsf((float)px + 0.5f - cx) - inner_x;
            if (dx < 0.0f) dx = 0.0f;
            float coverage = 1.0f;
            if (dx > 0.0f || dy > 0.0f) {
                coverage = 0.5f - (sqrtf(dx * dx + dy * dy) - (float)radius);
                if (coverage <= 0.0f) continue;
                if (coverage > 1.0f) coverage = 1.0f;
            }
            row[px] = mora_blend_px(row[px], ri, gi, bi, (int)((float)ai * coverage + 0.5f));
        }
    }
}

/* Straight-alpha RGBA bytes, w*h*4 long. Returns 0 (and draws nothing) when the buffer is too short. */
static inline int mora_canvas_image(const MoraCanvas *c, MoraClip clip, int64_t x, int64_t y,
                                    int64_t w, int64_t h, const uint8_t *rgba, int64_t len) {
    if (rgba == NULL || w <= 0 || h <= 0 || w > MORA_IMAGE_MAX_SIDE || h > MORA_IMAGE_MAX_SIDE ||
        len < w * h * 4) {
        return 0;
    }
    MoraClip v;
    if (!mora_visible(c, clip, x, y, w, h, &v)) {
        return 1;
    }
    for (int64_t py = v.y0; py < v.y1; py++) {
        uint32_t *row = c->pixels + py * c->stride;
        const uint8_t *src = rgba + ((py - y) * w + (v.x0 - x)) * 4;
        for (int64_t px = v.x0; px < v.x1; px++, src += 4) {
            row[px] = mora_blend_px(row[px], src[0], src[1], src[2], src[3]);
        }
    }
    return 1;
}
#endif
