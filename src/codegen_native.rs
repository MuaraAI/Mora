// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::arena_planner::plan_arenas;
use crate::ast::{BinaryOp, UnaryOp};
use crate::bundler::BuildError;
use crate::diagnostic::{codes, Diagnostic, Severity};
use crate::gpu::{
    emit_c99_vulkan_runtime, emit_cuda_gpu_runtime, emit_gpu_kernels, emit_metal_gpu_runtime,
    plan_gpu_offload, GpuTarget,
};
use crate::ir::{
    lower_program, ArenaRegion, FsOpKind, IrFn, IrInstr, IrLValueStep, IrProgram, IrSchema,
    IrType, StrOpKind,
};
#[cfg(test)]
use crate::span::SourceFile;

static TMP_C_COUNTER: AtomicUsize = AtomicUsize::new(0);

const C99_RUNTIME_PREAMBLE: &str = r#"#if !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif
#if !defined(_DEFAULT_SOURCE)
#define _DEFAULT_SOURCE
#endif
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <math.h>
#include <time.h>
#include <pthread.h>
#include <unistd.h>

#if defined(__AVX2__)
#include <immintrin.h>
#elif defined(__ARM_NEON)
#include <arm_neon.h>
#endif

#if defined(__GNUC__) || defined(__clang__)
#define MORA_RESTRICT __restrict__
#define MORA_EXPORT __attribute__((visibility("default")))
#else
#define MORA_RESTRICT
#define MORA_EXPORT
#endif

typedef struct {
    uint8_t *buf;
    size_t cap;
    size_t used;
} MoraSlab;

typedef struct {
    MoraSlab *slabs;
    size_t num_slabs;
    size_t cap_slabs;
    size_t cur_slab;
} MoraArena;

typedef struct {
    size_t slab_idx;
    size_t used;
} MoraMark;

typedef struct {
    MoraArena *arenas;
    size_t cap;
} MoraArenaPool;

static uint64_t g_mora_rng_seq = 1;

static size_t mora_align32(size_t n) {
    return (n + 31u) & ~(size_t)31u;
}

static void mora_arena_add_slab(MoraArena *a, size_t min_cap) {
    size_t cap = 4u * 1024u * 1024u;
    if (min_cap > cap) cap = mora_align32(min_cap);
    if (a->num_slabs == a->cap_slabs) {
        size_t new_cap = a->cap_slabs == 0 ? 4 : a->cap_slabs * 2;
        MoraSlab *ns = (MoraSlab *)realloc(a->slabs, new_cap * sizeof(MoraSlab));
        if (!ns) { fprintf(stderr, "mora native OOM (arena slabs)\n"); exit(1); }
        a->slabs = ns;
        a->cap_slabs = new_cap;
    }
    uint8_t *buf = (uint8_t *)malloc(cap + 31u);
    if (!buf) { fprintf(stderr, "mora native OOM (%zu bytes)\n", cap); exit(1); }
    a->slabs[a->num_slabs].buf = buf;
    a->slabs[a->num_slabs].cap = cap + 31u;
    a->slabs[a->num_slabs].used = 0;
    a->num_slabs++;
}

static void *mora_arena_alloc(MoraArena *a, size_t bytes) {
    size_t size = bytes == 0 ? 32 : mora_align32(bytes);
    if (a->num_slabs == 0) {
        mora_arena_add_slab(a, size);
        a->cur_slab = 0;
    }
    for (;;) {
        MoraSlab *s = &a->slabs[a->cur_slab];
        uintptr_t base_addr = (uintptr_t)(s->buf + s->used);
        size_t pad = (32u - (size_t)(base_addr & 31u)) & 31u;
        if (s->used + pad + size <= s->cap) {
            void *ptr = s->buf + s->used + pad;
            s->used += pad + size;
            return ptr;
        }
        if (a->cur_slab + 1 < a->num_slabs) {
            a->cur_slab++;
            a->slabs[a->cur_slab].used = 0;
        } else {
            mora_arena_add_slab(a, size + 32u);
            a->cur_slab = a->num_slabs - 1;
        }
    }
}

static MoraMark mora_arena_mark(MoraArena *a) {
    MoraMark m;
    if (a->num_slabs == 0) {
        m.slab_idx = 0;
        m.used = 0;
    } else {
        m.slab_idx = a->cur_slab;
        m.used = a->slabs[a->cur_slab].used;
    }
    return m;
}

static void mora_arena_reset(MoraArena *a, MoraMark m) {
    if (a->num_slabs == 0) return;
    if (m.slab_idx >= a->num_slabs) return;
    for (size_t i = m.slab_idx + 1; i < a->num_slabs; i++) {
        a->slabs[i].used = 0;
    }
    a->cur_slab = m.slab_idx;
    a->slabs[m.slab_idx].used = m.used;
}

static MoraArena *mora_pool_get(MoraArenaPool *p, size_t depth) {
    if (depth >= p->cap) {
        size_t new_cap = p->cap == 0 ? 16 : p->cap * 2;
        while (new_cap <= depth) new_cap *= 2;
        MoraArena *na = (MoraArena *)realloc(p->arenas, new_cap * sizeof(MoraArena));
        if (!na) { fprintf(stderr, "mora native OOM (arena pool)\n"); exit(1); }
        for (size_t i = p->cap; i < new_cap; i++) {
            na[i].slabs = NULL;
            na[i].num_slabs = 0;
            na[i].cap_slabs = 0;
            na[i].cur_slab = 0;
        }
        p->arenas = na;
        p->cap = new_cap;
    }
    return &p->arenas[depth];
}

static void mora_pool_free(MoraArenaPool *p) {
    for (size_t i = 0; i < p->cap; i++) {
        for (size_t j = 0; j < p->arenas[i].num_slabs; j++) {
            free(p->arenas[i].slabs[j].buf);
        }
        free(p->arenas[i].slabs);
    }
    free(p->arenas);
    p->arenas = NULL;
    p->cap = 0;
}

#ifndef MORA_TENSOR_DEFINED
#define MORA_TENSOR_DEFINED
typedef struct {
    int64_t dims[8];
    size_t rank;
    size_t len;
    float *data;
} MoraTensor;
#endif

typedef struct {
    int64_t dims[8];
    size_t len;
} MoraShape;

static uint64_t mora_splitmix64(uint64_t *state) {
    *state += 0x9E3779B97F4A7C15ULL;
    uint64_t z = *state;
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ULL;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBULL;
    return z ^ (z >> 31);
}

static MoraTensor mora_tensor_alloc(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t;
    t.rank = rank;
    size_t total = 1;
    for (size_t i = 0; i < rank; i++) {
        if (dims[i] < 0) {
            fprintf(stderr, "error[E0402]: dimensi tensor negatif: %lld\n", (long long)dims[i]);
            exit(1);
        }
        t.dims[i] = dims[i];
        total *= (size_t)dims[i];
    }
    for (size_t i = rank; i < 8; i++) t.dims[i] = 0;
    t.len = total;
    t.data = (float *)mora_arena_alloc(a, total * sizeof(float));
    return t;
}

static MoraTensor mora_zeros(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    if (t.len > 0) memset(t.data, 0, t.len * sizeof(float));
    return t;
}

static MoraTensor mora_ones(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    float * MORA_RESTRICT po = t.data;
    for (size_t i = 0; i < t.len; i++) po[i] = 1.0f;
    return t;
}

static MoraTensor mora_rand(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    uint64_t seed = ((uint64_t)time(NULL)) ^ (g_mora_rng_seq++ * 0x9E3779B97F4A7C15ULL);
    for (size_t i = 0; i < t.len; i++) {
        uint64_t bits = mora_splitmix64(&seed) >> 40;
        t.data[i] = (float)bits / (float)(1U << 24);
    }
    return t;
}

static MoraTensor mora_tensor_from_const(MoraArena *a, size_t rank, const int64_t *dims, size_t len, const float *src_data) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    if (len > 0 && src_data) memcpy(t.data, src_data, len * sizeof(float));
    return t;
}

static MoraTensor mora_tensor_promote(MoraArena *caller, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(caller, src.rank, src.dims);
    if (src.len > 0) memcpy(out.data, src.data, src.len * sizeof(float));
    return out;
}

static const char *mora_str_promote(MoraArena *caller, const char *src) {
    if (!src) return "";
    size_t n = strlen(src) + 1;
    char *dst = (char *)mora_arena_alloc(caller, n);
    memcpy(dst, src, n);
    return dst;
}

static void mora_vec_fma_scalar(float * MORA_RESTRICT dst, const float * MORA_RESTRICT src, float alpha, size_t n) {
    size_t j = 0;
#if defined(__AVX2__)
    __m256 va = _mm256_set1_ps(alpha);
    for (; j + 8 <= n; j += 8) {
        __m256 vc = _mm256_loadu_ps(dst + j);
        __m256 vb = _mm256_loadu_ps(src + j);
#ifdef __FMA__
        vc = _mm256_fmadd_ps(va, vb, vc);
#else
        vc = _mm256_add_ps(vc, _mm256_mul_ps(va, vb));
#endif
        _mm256_storeu_ps(dst + j, vc);
    }
#elif defined(__ARM_NEON)
    float32x4_t va = vdupq_n_f32(alpha);
    for (; j + 4 <= n; j += 4) {
        float32x4_t vc = vld1q_f32(dst + j);
        float32x4_t vb = vld1q_f32(src + j);
        vc = vmlaq_f32(vc, va, vb);
        vst1q_f32(dst + j, vc);
    }
#endif
    for (; j < n; j++) dst[j] += alpha * src[j];
}

static float mora_vec_dot(const float * MORA_RESTRICT a, const float * MORA_RESTRICT b, size_t n) {
    float acc = 0.0f;
    size_t i = 0;
#if defined(__AVX2__)
    __m256 vsum = _mm256_setzero_ps();
    for (; i + 8 <= n; i += 8) {
        __m256 va = _mm256_loadu_ps(a + i);
        __m256 vb = _mm256_loadu_ps(b + i);
#ifdef __FMA__
        vsum = _mm256_fmadd_ps(va, vb, vsum);
#else
        vsum = _mm256_add_ps(vsum, _mm256_mul_ps(va, vb));
#endif
    }
    __m128 low = _mm256_castps256_ps128(vsum);
    __m128 high = _mm256_extractf128_ps(vsum, 1);
    __m128 sum4 = _mm_add_ps(low, high);
    __m128 shuf = _mm_movehdup_ps(sum4);
    __m128 sums = _mm_add_ps(sum4, shuf);
    shuf = _mm_movehl_ps(shuf, sums);
    sums = _mm_add_ss(sums, shuf);
    acc = _mm_cvtss_f32(sums);
#elif defined(__ARM_NEON)
    float32x4_t vsum = vdupq_n_f32(0.0f);
    for (; i + 4 <= n; i += 4) {
        float32x4_t va = vld1q_f32(a + i);
        float32x4_t vb = vld1q_f32(b + i);
        vsum = vmlaq_f32(vsum, va, vb);
    }
    acc = vgetq_lane_f32(vsum, 0) + vgetq_lane_f32(vsum, 1) +
          vgetq_lane_f32(vsum, 2) + vgetq_lane_f32(vsum, 3);
#endif
    for (; i < n; i++) acc += a[i] * b[i];
    return acc;
}

static MoraTensor mora_tensor_neg(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    size_t i = 0;
#if defined(__AVX2__)
    __m256 z = _mm256_setzero_ps();
    for (; i + 8 <= src.len; i += 8) {
        _mm256_storeu_ps(po + i, _mm256_sub_ps(z, _mm256_loadu_ps(ps + i)));
    }
#endif
    for (; i < src.len; i++) po[i] = -ps[i];
    return out;
}

static MoraTensor mora_tensor_relu(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    size_t i = 0;
#if defined(__AVX2__)
    __m256 z = _mm256_setzero_ps();
    for (; i + 8 <= src.len; i += 8) {
        _mm256_storeu_ps(po + i, _mm256_max_ps(_mm256_loadu_ps(ps + i), z));
    }
#elif defined(__ARM_NEON)
    float32x4_t z = vdupq_n_f32(0.0f);
    for (; i + 4 <= src.len; i += 4) {
        vst1q_f32(po + i, vmaxq_f32(vld1q_f32(ps + i), z));
    }
#endif
    for (; i < src.len; i++) {
        float v = ps[i];
        po[i] = v > 0.0f ? v : 0.0f;
    }
    return out;
}

static MoraTensor mora_tensor_transpose(MoraArena *a, MoraTensor src) {
    if (src.rank != 2) {
        fprintf(stderr, "error[E0402]: transpose hanya mendukung tensor 2D (rank %zu)\n", src.rank);
        exit(1);
    }
    size_t m = (size_t)src.dims[0];
    size_t n = (size_t)src.dims[1];
    int64_t dims[2] = { src.dims[1], src.dims[0] };
    MoraTensor out = mora_tensor_alloc(a, 2, dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t r = 0; r < m; r++) {
        for (size_t c = 0; c < n; c++) {
            po[c * m + r] = ps[r * n + c];
        }
    }
    return out;
}

static MoraTensor mora_tensor_exp(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) po[i] = expf(ps[i]);
    return out;
}

static MoraTensor mora_tensor_log(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) po[i] = logf(ps[i]);
    return out;
}

static MoraTensor mora_tensor_sigmoid(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) {
        float x = ps[i];
        if (x >= 0.0f) {
            po[i] = 1.0f / (1.0f + expf(-x));
        } else {
            float e = expf(x);
            po[i] = e / (1.0f + e);
        }
    }
    return out;
}

static MoraTensor mora_tensor_tanh(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) po[i] = tanhf(ps[i]);
    return out;
}

static MoraTensor mora_tensor_softmax(MoraArena *a, MoraTensor src) {
    if (src.rank != 1 && src.rank != 2) {
        fprintf(stderr, "error[E0402]: softmax hanya mendukung tensor 1D atau 2D\n");
        exit(1);
    }
    size_t rows = src.rank == 1 ? 1 : (size_t)src.dims[0];
    size_t cols = src.rank == 1 ? (size_t)src.dims[0] : (size_t)src.dims[1];
    if (rows == 0 || cols == 0) {
        fprintf(stderr, "error[E0401]: softmax dipanggil pada tensor kosong\n");
        exit(1);
    }
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t r = 0; r < rows; r++) {
        size_t off = r * cols;
        float max_v = ps[off];
        for (size_t c = 1; c < cols; c++) {
            if (ps[off + c] > max_v) max_v = ps[off + c];
        }
        float sum_e = 0.0f;
        for (size_t c = 0; c < cols; c++) {
            float e = expf(ps[off + c] - max_v);
            po[off + c] = e;
            sum_e += e;
        }
        float inv = 1.0f / sum_e;
        for (size_t c = 0; c < cols; c++) po[off + c] *= inv;
    }
    return out;
}

static MoraTensor mora_tensor_silu(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) {
        float x = ps[i];
        float s = x >= 0.0f ? (1.0f / (1.0f + expf(-x))) : (expf(x) / (1.0f + expf(x)));
        po[i] = x * s;
    }
    return out;
}

static MoraTensor mora_tensor_rmsnorm(MoraArena *a, MoraTensor x, MoraTensor weight, float eps) {
    if (x.rank != 1 && x.rank != 2) {
        fprintf(stderr, "error[E0402]: rmsnorm hanya mendukung tensor 1D atau 2D\n");
        exit(1);
    }
    size_t rows = x.rank == 1 ? 1 : (size_t)x.dims[0];
    size_t cols = x.rank == 1 ? (size_t)x.dims[0] : (size_t)x.dims[1];
    if (weight.rank != 1 || (size_t)weight.dims[0] != cols) {
        fprintf(stderr, "error[E0402]: rmsnorm shape weight tidak cocok\n");
        exit(1);
    }
    if (rows == 0 || cols == 0 || !isfinite(eps) || eps < 0.0f) {
        fprintf(stderr, "error[E0401]: rmsnorm input tidak valid\n");
        exit(1);
    }
    MoraTensor out = mora_tensor_alloc(a, x.rank, x.dims);
    const float * MORA_RESTRICT pw = weight.data;
    for (size_t r = 0; r < rows; r++) {
        const float * MORA_RESTRICT px = x.data + r * cols;
        float * MORA_RESTRICT po = out.data + r * cols;
        float sq = mora_vec_dot(px, px, cols);
        float denom = sq / (float)cols + eps;
        if (denom <= 0.0f || !isfinite(denom)) {
            fprintf(stderr, "error[E0401]: rmsnorm varians tidak valid\n");
            exit(1);
        }
        float inv_rms = 1.0f / sqrtf(denom);
        for (size_t c = 0; c < cols; c++) po[c] = px[c] * inv_rms * pw[c];
    }
    return out;
}

static MoraTensor mora_tensor_embed(MoraArena *a, MoraTensor table, int64_t id) {
    if (table.rank != 2) {
        fprintf(stderr, "error[E0402]: embed mengharapkan tabel 2D\n");
        exit(1);
    }
    if (id < 0 || id >= table.dims[0]) {
        fprintf(stderr, "error[E0401]: indeks token embed %lld di luar batas\n", (long long)id);
        exit(1);
    }
    int64_t dims[1] = { table.dims[1] };
    MoraTensor out = mora_tensor_alloc(a, 1, dims);
    size_t d = (size_t)table.dims[1];
    if (d > 0) memcpy(out.data, table.data + (size_t)id * d, d * sizeof(float));
    return out;
}

static MoraTensor mora_tensor_rope(MoraArena *a, MoraTensor x, int64_t pos, float theta_base) {
    if (x.rank != 1 && x.rank != 2) {
        fprintf(stderr, "error[E0402]: rope hanya mendukung tensor 1D atau 2D\n");
        exit(1);
    }
    size_t rows = x.rank == 1 ? 1 : (size_t)x.dims[0];
    size_t cols = x.rank == 1 ? (size_t)x.dims[0] : (size_t)x.dims[1];
    if (cols == 0 || (cols % 2u) != 0u || !isfinite(theta_base) || theta_base <= 0.0f) {
        fprintf(stderr, "error[E0402]: rope membutuhkan D genap > 0 dan theta_base > 0\n");
        exit(1);
    }
    size_t half = cols / 2u;
    float stk_cos[128], stk_sin[128];
    float *cos_tbl = half <= 128u ? stk_cos : (float *)malloc(half * sizeof(float));
    float *sin_tbl = half <= 128u ? stk_sin : (float *)malloc(half * sizeof(float));
    if (!cos_tbl || !sin_tbl) { fprintf(stderr, "mora native OOM (rope)\n"); exit(1); }
    float pos_f = (float)pos;
    for (size_t i = 0; i < half; i++) {
        float exp_val = (float)(2u * i) / (float)cols;
        float angle = pos_f / powf(theta_base, exp_val);
        cos_tbl[i] = cosf(angle);
        sin_tbl[i] = sinf(angle);
    }
    MoraTensor out = mora_tensor_alloc(a, x.rank, x.dims);
    for (size_t r = 0; r < rows; r++) {
        const float *px = x.data + r * cols;
        float *po = out.data + r * cols;
        for (size_t i = 0; i < half; i++) {
            float x0 = px[i];
            float x1 = px[i + half];
            float c = cos_tbl[i];
            float s = sin_tbl[i];
            po[i] = x0 * c - x1 * s;
            po[i + half] = x0 * s + x1 * c;
        }
    }
    if (half > 128u) { free(cos_tbl); free(sin_tbl); }
    return out;
}

static MoraTensor mora_tensor_cache_write(MoraArena *a, MoraTensor cache, int64_t pos, MoraTensor row) {
    if (cache.rank != 2 || row.rank != 1 || cache.dims[1] != row.dims[0]) {
        fprintf(stderr, "error[E0402]: shape cache_write tidak cocok\n");
        exit(1);
    }
    if (pos < 0 || pos >= cache.dims[0]) {
        fprintf(stderr, "error[E0401]: posisi cache_write %lld di luar batas\n", (long long)pos);
        exit(1);
    }
    MoraTensor out = mora_tensor_alloc(a, 2, cache.dims);
    if (cache.len > 0) memcpy(out.data, cache.data, cache.len * sizeof(float));
    size_t d = (size_t)cache.dims[1];
    if (d > 0) memcpy(out.data + (size_t)pos * d, row.data, d * sizeof(float));
    return out;
}

static MoraTensor mora_tensor_kv_attention(MoraArena *a, MoraTensor q, MoraTensor k_cache, MoraTensor v_cache, int64_t kv_len) {
    if ((q.rank != 1 && q.rank != 2) || k_cache.rank != 2 || v_cache.rank != 2) {
        fprintf(stderr, "error[E0402]: rank argumen kv_attention tidak valid\n");
        exit(1);
    }
    size_t rows_q = q.rank == 1 ? 1 : (size_t)q.dims[0];
    size_t d = q.rank == 1 ? (size_t)q.dims[0] : (size_t)q.dims[1];
    if (k_cache.dims[0] != v_cache.dims[0] || k_cache.dims[1] != v_cache.dims[1] ||
        (size_t)k_cache.dims[1] != d || d == 0 || rows_q == 0) {
        fprintf(stderr, "error[E0402]: shape kv_attention tidak cocok\n");
        exit(1);
    }
    if (kv_len <= 0 || kv_len > k_cache.dims[0]) {
        fprintf(stderr, "error[E0401]: kv_len %lld di luar batas [1..%lld]\n",
                (long long)kv_len, (long long)k_cache.dims[0]);
        exit(1);
    }
    size_t klen = (size_t)kv_len;
    float scale = 1.0f / sqrtf((float)d);
    float stk_scores[256];
    float *scores = klen <= 256u ? stk_scores : (float *)malloc(klen * sizeof(float));
    if (!scores) { fprintf(stderr, "mora native OOM (kv_attention)\n"); exit(1); }
    MoraTensor out = mora_zeros(a, q.rank, q.dims);
    for (size_t r = 0; r < rows_q; r++) {
        const float *q_row = q.data + r * d;
        float max_s = -INFINITY;
        for (size_t t = 0; t < klen; t++) {
            float sc = mora_vec_dot(q_row, k_cache.data + t * d, d) * scale;
            scores[t] = sc;
            if (sc > max_s) max_s = sc;
        }
        float sum_e = 0.0f;
        for (size_t t = 0; t < klen; t++) {
            float e = expf(scores[t] - max_s);
            scores[t] = e;
            sum_e += e;
        }
        float inv = 1.0f / sum_e;
        float *o_row = out.data + r * d;
        for (size_t t = 0; t < klen; t++) {
            mora_vec_fma_scalar(o_row, v_cache.data + t * d, scores[t] * inv, d);
        }
    }
    if (klen > 256u) free(scores);
    return out;
}

static MoraTensor mora_tensor_causal_attention(MoraArena *a, MoraTensor q, MoraTensor k, MoraTensor v) {
    if (q.rank != 2 || k.rank != 2 || v.rank != 2 ||
        q.dims[0] != k.dims[0] || q.dims[1] != k.dims[1] ||
        q.dims[0] != v.dims[0] || q.dims[1] != v.dims[1]) {
        fprintf(stderr, "error[E0402]: causal_attention membutuhkan q, k, v 2D identik\n");
        exit(1);
    }
    size_t seq = (size_t)q.dims[0];
    size_t dim = (size_t)q.dims[1];
    if (seq == 0 || dim == 0) {
        fprintf(stderr, "error[E0401]: causal_attention dipanggil pada tensor kosong\n");
        exit(1);
    }
    float scale = 1.0f / sqrtf((float)dim);
    float stk_scores[256];
    float *scores = seq <= 256u ? stk_scores : (float *)malloc(seq * sizeof(float));
    if (!scores) { fprintf(stderr, "mora native OOM (causal_attention)\n"); exit(1); }
    MoraTensor out = mora_zeros(a, 2, q.dims);
    for (size_t i = 0; i < seq; i++) {
        const float *q_row = q.data + i * dim;
        float max_s = -INFINITY;
        for (size_t j = 0; j <= i; j++) {
            float sc = mora_vec_dot(q_row, k.data + j * dim, dim) * scale;
            scores[j] = sc;
            if (sc > max_s) max_s = sc;
        }
        float sum_e = 0.0f;
        for (size_t j = 0; j <= i; j++) {
            float e = expf(scores[j] - max_s);
            scores[j] = e;
            sum_e += e;
        }
        float inv = 1.0f / sum_e;
        float *o_row = out.data + i * dim;
        for (size_t j = 0; j <= i; j++) {
            mora_vec_fma_scalar(o_row, v.data + j * dim, scores[j] * inv, dim);
        }
    }
    if (seq > 256u) free(scores);
    return out;
}

static float mora_tensor_sum(MoraTensor src) {
    float acc = 0.0f;
    const float * MORA_RESTRICT ps = src.data;
    size_t i = 0;
#if defined(__AVX2__)
    __m256 vsum = _mm256_setzero_ps();
    for (; i + 8 <= src.len; i += 8) {
        vsum = _mm256_add_ps(vsum, _mm256_loadu_ps(ps + i));
    }
    __m128 low = _mm256_castps256_ps128(vsum);
    __m128 high = _mm256_extractf128_ps(vsum, 1);
    __m128 sum4 = _mm_add_ps(low, high);
    __m128 shuf = _mm_movehdup_ps(sum4);
    __m128 sums = _mm_add_ps(sum4, shuf);
    shuf = _mm_movehl_ps(shuf, sums);
    sums = _mm_add_ss(sums, shuf);
    acc = _mm_cvtss_f32(sums);
#endif
    for (; i < src.len; i++) acc += ps[i];
    return acc;
}

static float mora_tensor_mean(MoraTensor src) {
    if (src.len == 0) {
        fprintf(stderr, "error[E0401]: mean dipanggil pada tensor kosong (panjang 0)\n");
        exit(1);
    }
    return mora_tensor_sum(src) / (float)src.len;
}

static float mora_tensor_mse_loss(MoraTensor pred, MoraTensor target) {
    if (pred.rank != target.rank || pred.len != target.len) {
        fprintf(stderr, "error[E0402]: mse_loss mengharapkan shape yang persis sama\n");
        exit(1);
    }
    for (size_t i = 0; i < pred.rank; i++) {
        if (pred.dims[i] != target.dims[i]) {
            fprintf(stderr, "error[E0402]: mse_loss mengharapkan shape yang persis sama\n");
            exit(1);
        }
    }
    if (pred.len == 0) {
        fprintf(stderr, "error[E0401]: mse_loss dipanggil pada tensor kosong\n");
        exit(1);
    }
    double sq_sum = 0.0;
    const float * MORA_RESTRICT pp = pred.data;
    const float * MORA_RESTRICT pt = target.data;
    for (size_t i = 0; i < pred.len; i++) {
        float d = pp[i] - pt[i];
        sq_sum += (double)(d * d);
    }
    return (float)(sq_sum / (double)pred.len);
}

static float mora_tensor_cross_entropy(MoraTensor logits, MoraTensor targets) {
    if (logits.rank != 2 || targets.rank != 2 || logits.dims[0] != targets.dims[0] || logits.dims[1] != targets.dims[1]) {
        fprintf(stderr, "error[E0402]: cross_entropy mengharapkan shape logits dan targets 2D yang sama\n");
        exit(1);
    }
    size_t rows = (size_t)logits.dims[0];
    size_t cols = (size_t)logits.dims[1];
    if (rows == 0 || cols == 0) {
        fprintf(stderr, "error[E0401]: cross_entropy dipanggil pada tensor kosong\n");
        exit(1);
    }
    float total_loss = 0.0f;
    for (size_t r = 0; r < rows; r++) {
        size_t off = r * cols;
        float max_v = logits.data[off];
        for (size_t c = 1; c < cols; c++) {
            if (logits.data[off + c] > max_v) max_v = logits.data[off + c];
        }
        float sum_e = 0.0f;
        for (size_t c = 0; c < cols; c++) sum_e += expf(logits.data[off + c] - max_v);
        float log_z = max_v + logf(sum_e);
        for (size_t c = 0; c < cols; c++) {
            float lp = logits.data[off + c] - log_z;
            total_loss -= targets.data[off + c] * lp;
        }
    }
    return total_loss / (float)rows;
}

static int64_t mora_tensor_argmax(MoraTensor src) {
    if (src.len == 0) {
        fprintf(stderr, "error[E0401]: argmax dipanggil pada tensor kosong (panjang 0)\n");
        exit(1);
    }
    size_t best_idx = 0;
    float best_val = src.data[0];
    for (size_t i = 1; i < src.len; i++) {
        float v = src.data[i];
        if (v > best_val || (isnan(best_val) && !isnan(v))) {
            best_val = v;
            best_idx = i;
        }
    }
    return (int64_t)best_idx;
}

static MoraShape mora_tensor_shape(MoraTensor src) {
    MoraShape s;
    s.len = src.rank;
    for (size_t i = 0; i < src.rank; i++) s.dims[i] = src.dims[i];
    for (size_t i = src.rank; i < 8; i++) s.dims[i] = 0;
    return s;
}

static int64_t mora_shape_index(MoraShape s, int64_t idx) {
    if (idx < 0 || (size_t)idx >= s.len) {
        fprintf(stderr, "error[E0401]: indeks list %lld di luar batas untuk panjang %zu\n",
                (long long)idx, s.len);
        exit(1);
    }
    return s.dims[idx];
}

static void mora_elem_flat(float * MORA_RESTRICT po, const float * MORA_RESTRICT px, const float * MORA_RESTRICT py, size_t len, int op) {
    size_t i = 0;
#if defined(__AVX2__)
    if (op == 0) {
        for (; i + 8 <= len; i += 8) _mm256_storeu_ps(po + i, _mm256_add_ps(_mm256_loadu_ps(px + i), _mm256_loadu_ps(py + i)));
    } else if (op == 1) {
        for (; i + 8 <= len; i += 8) _mm256_storeu_ps(po + i, _mm256_sub_ps(_mm256_loadu_ps(px + i), _mm256_loadu_ps(py + i)));
    } else if (op == 2) {
        for (; i + 8 <= len; i += 8) _mm256_storeu_ps(po + i, _mm256_mul_ps(_mm256_loadu_ps(px + i), _mm256_loadu_ps(py + i)));
    } else {
        for (; i + 8 <= len; i += 8) _mm256_storeu_ps(po + i, _mm256_div_ps(_mm256_loadu_ps(px + i), _mm256_loadu_ps(py + i)));
    }
#elif defined(__ARM_NEON)
    if (op == 0) {
        for (; i + 4 <= len; i += 4) vst1q_f32(po + i, vaddq_f32(vld1q_f32(px + i), vld1q_f32(py + i)));
    } else if (op == 1) {
        for (; i + 4 <= len; i += 4) vst1q_f32(po + i, vsubq_f32(vld1q_f32(px + i), vld1q_f32(py + i)));
    } else if (op == 2) {
        for (; i + 4 <= len; i += 4) vst1q_f32(po + i, vmulq_f32(vld1q_f32(px + i), vld1q_f32(py + i)));
    }
#endif
    for (; i < len; i++) {
        float x = px[i], y = py[i];
        if (op == 0) po[i] = x + y;
        else if (op == 1) po[i] = x - y;
        else if (op == 2) po[i] = x * y;
        else po[i] = x / y;
    }
}

static MoraTensor mora_scalar_op(MoraArena *a, MoraTensor t, float s, bool scalar_left, int op) {
    MoraTensor out = mora_tensor_alloc(a, t.rank, t.dims);
    const float * MORA_RESTRICT pt = t.data;
    float * MORA_RESTRICT po = out.data;
    size_t i = 0;
#if defined(__AVX2__)
    __m256 vs = _mm256_set1_ps(s);
    if (!scalar_left) {
        if (op == 0) {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_add_ps(_mm256_loadu_ps(pt + i), vs));
        } else if (op == 1) {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_sub_ps(_mm256_loadu_ps(pt + i), vs));
        } else if (op == 2) {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_mul_ps(_mm256_loadu_ps(pt + i), vs));
        } else {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_div_ps(_mm256_loadu_ps(pt + i), vs));
        }
    } else {
        if (op == 0) {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_add_ps(vs, _mm256_loadu_ps(pt + i)));
        } else if (op == 1) {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_sub_ps(vs, _mm256_loadu_ps(pt + i)));
        } else if (op == 2) {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_mul_ps(vs, _mm256_loadu_ps(pt + i)));
        } else {
            for (; i + 8 <= t.len; i += 8) _mm256_storeu_ps(po + i, _mm256_div_ps(vs, _mm256_loadu_ps(pt + i)));
        }
    }
#endif
    for (; i < t.len; i++) {
        float x = scalar_left ? s : pt[i];
        float y = scalar_left ? pt[i] : s;
        if (op == 0) po[i] = x + y;
        else if (op == 1) po[i] = x - y;
        else if (op == 2) po[i] = x * y;
        else po[i] = x / y;
    }
    return out;
}

static void mora_compute_bcast_strides(const int64_t *dims, size_t rank, size_t max_rank, size_t *out_strides) {
    size_t raw[8];
    size_t stride = 1;
    for (size_t k = rank; k > 0; k--) {
        size_t i = k - 1;
        raw[i] = (dims[i] == 1) ? 0 : stride;
        stride *= (size_t)dims[i];
    }
    size_t off = max_rank - rank;
    for (size_t i = 0; i < max_rank; i++) {
        out_strides[i] = (i < off) ? 0 : raw[i - off];
    }
}

static MoraTensor mora_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op) {
    if (lhs.rank == rhs.rank) {
        bool exact = true;
        for (size_t i = 0; i < lhs.rank; i++) {
            if (lhs.dims[i] != rhs.dims[i]) { exact = false; break; }
        }
        if (exact) {
            MoraTensor out = mora_tensor_alloc(a, lhs.rank, lhs.dims);
            mora_elem_flat(out.data, lhs.data, rhs.data, out.len, op);
            return out;
        }
    }
    if (rhs.rank == 1 && lhs.rank >= 1 && rhs.dims[0] > 0 && rhs.dims[0] == lhs.dims[lhs.rank - 1]) {
        MoraTensor out = mora_tensor_alloc(a, lhs.rank, lhs.dims);
        size_t cols = (size_t)rhs.dims[0];
        size_t rows = out.len / cols;
        for (size_t r = 0; r < rows; r++) {
            mora_elem_flat(out.data + r * cols, lhs.data + r * cols, rhs.data, cols, op);
        }
        return out;
    }
    size_t max_rank = lhs.rank > rhs.rank ? lhs.rank : rhs.rank;
    int64_t out_dims[8];
    for (size_t i = 0; i < max_rank; i++) {
        int64_t da = (i >= max_rank - lhs.rank) ? lhs.dims[i - (max_rank - lhs.rank)] : 1;
        int64_t db = (i >= max_rank - rhs.rank) ? rhs.dims[i - (max_rank - rhs.rank)] : 1;
        if (da == db || da == 1 || db == 1) {
            out_dims[i] = (da == 1) ? db : da;
        } else {
            fprintf(stderr, "error[E0402]: broadcasting runtime gagal pada axis %zu (%lld vs %lld)\n",
                    i, (long long)da, (long long)db);
            exit(1);
        }
    }
    MoraTensor out = mora_tensor_alloc(a, max_rank, out_dims);
    if (out.len == 0) return out;
    size_t ls[8], rs[8], coords[8];
    mora_compute_bcast_strides(lhs.dims, lhs.rank, max_rank, ls);
    mora_compute_bcast_strides(rhs.dims, rhs.rank, max_rank, rs);
    memset(coords, 0, sizeof(coords));
    for (size_t idx = 0; idx < out.len; idx++) {
        size_t lo = 0, ro = 0;
        for (size_t axis = 0; axis < max_rank; axis++) {
            lo += coords[axis] * ls[axis];
            ro += coords[axis] * rs[axis];
        }
        float x = lhs.data[lo];
        float y = rhs.data[ro];
        if (op == 0) out.data[idx] = x + y;
        else if (op == 1) out.data[idx] = x - y;
        else if (op == 2) out.data[idx] = x * y;
        else out.data[idx] = x / y;
        for (size_t k = max_rank; k > 0; k--) {
            size_t axis = k - 1;
            coords[axis]++;
            if (coords[axis] < (size_t)out_dims[axis]) break;
            coords[axis] = 0;
        }
    }
    return out;
}

typedef struct {
    const float *pa;
    const float *pb;
    float *pc;
    size_t m;
    size_t k;
    size_t n;
    size_t row_start;
    size_t row_end;
} MoraMatmulTask;

static pthread_once_t g_mora_cpus_once = PTHREAD_ONCE_INIT;
static long g_mora_online_cpus = 1;

static void mora_init_online_cpus(void) {
#ifdef _SC_NPROCESSORS_ONLN
    long cpus = sysconf(_SC_NPROCESSORS_ONLN);
    if (cpus >= 1) g_mora_online_cpus = cpus;
#endif
}

static size_t mora_num_threads(void) {
    const char *env = getenv("MORA_NUM_THREADS");
    if (env && env[0] != '\0') {
        char *end = NULL;
        long v = strtol(env, &end, 10);
        if (end != env && v >= 1) {
            return v > 32 ? 32u : (size_t)v;
        }
    }
    pthread_once(&g_mora_cpus_once, mora_init_online_cpus);
    if (g_mora_online_cpus >= 1) {
        return g_mora_online_cpus > 32 ? 32u : (size_t)g_mora_online_cpus;
    }
    return 1u;
}

static void mora_matmul_2d_stripe(const MoraMatmulTask *task) {
    const float * MORA_RESTRICT pa = task->pa;
    const float * MORA_RESTRICT pb = task->pb;
    float * MORA_RESTRICT pc = task->pc;
    size_t k = task->k, n = task->n;
    const size_t BM = 32, BK = 64, BN = 64;
    for (size_t ii = task->row_start; ii < task->row_end; ii += BM) {
        size_t i_end = ii + BM < task->row_end ? ii + BM : task->row_end;
        for (size_t pp = 0; pp < k; pp += BK) {
            size_t p_end = pp + BK < k ? pp + BK : k;
            for (size_t jj = 0; jj < n; jj += BN) {
                size_t j_end = jj + BN < n ? jj + BN : n;
                size_t nj = j_end - jj;
                for (size_t i = ii; i < i_end; i++) {
                    float * MORA_RESTRICT row_c = pc + i * n + jj;
                    for (size_t p = pp; p < p_end; p++) {
                        mora_vec_fma_scalar(row_c, pb + p * n + jj, pa[i * k + p], nj);
                    }
                }
            }
        }
    }
}

static void *mora_matmul_worker(void *arg) {
    mora_matmul_2d_stripe((const MoraMatmulTask *)arg);
    return NULL;
}

static MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs) {
    if (lhs.rank == 2 && rhs.rank == 2) {
        if (lhs.dims[1] != rhs.dims[0]) {
            fprintf(stderr, "error[E0402]: matmul mismatch\n"); exit(1);
        }
        int64_t dims[2] = { lhs.dims[0], rhs.dims[1] };
        MoraTensor out = mora_zeros(a, 2, dims);
        size_t m = (size_t)lhs.dims[0], k = (size_t)lhs.dims[1], n = (size_t)rhs.dims[1];
        uint64_t work = (uint64_t)m * (uint64_t)k * (uint64_t)n;
        size_t threads = 1u;
        if (m >= 16u && work >= 262144ULL) {
            threads = mora_num_threads();
            size_t max_t = m / 8u;
            if (max_t < 1u) max_t = 1u;
            if (threads > max_t) threads = max_t;
            if (threads > 32u) threads = 32u;
        }
        if (threads <= 1u) {
            MoraMatmulTask task;
            task.pa = lhs.data; task.pb = rhs.data; task.pc = out.data;
            task.m = m; task.k = k; task.n = n;
            task.row_start = 0; task.row_end = m;
            mora_matmul_2d_stripe(&task);
            return out;
        }
        pthread_t tids[32];
        bool spawned[32];
        MoraMatmulTask tasks[32];
        size_t base = m / threads;
        size_t rem = m % threads;
        size_t cursor = 0;
        for (size_t t = 0; t < threads; t++) {
            size_t rows = base + (t < rem ? 1u : 0u);
            tasks[t].pa = lhs.data;
            tasks[t].pb = rhs.data;
            tasks[t].pc = out.data;
            tasks[t].m = m;
            tasks[t].k = k;
            tasks[t].n = n;
            tasks[t].row_start = cursor;
            tasks[t].row_end = cursor + rows;
            spawned[t] = false;
            cursor += rows;
        }
        for (size_t t = 0; t + 1u < threads; t++) {
            if (pthread_create(&tids[t], NULL, mora_matmul_worker, &tasks[t]) == 0) {
                spawned[t] = true;
            } else {
                mora_matmul_2d_stripe(&tasks[t]);
            }
        }
        mora_matmul_2d_stripe(&tasks[threads - 1u]);
        for (size_t t = 0; t + 1u < threads; t++) {
            if (spawned[t]) pthread_join(tids[t], NULL);
        }
        return out;
    }
    if (lhs.rank == 2 && rhs.rank == 1) {
        if (lhs.dims[1] != rhs.dims[0]) {
            fprintf(stderr, "error[E0402]: matmul mismatch\n"); exit(1);
        }
        int64_t dims[1] = { lhs.dims[0] };
        MoraTensor out = mora_tensor_alloc(a, 1, dims);
        size_t m = (size_t)lhs.dims[0], k = (size_t)lhs.dims[1];
        const float * MORA_RESTRICT pa = lhs.data;
        const float * MORA_RESTRICT pb = rhs.data;
        float * MORA_RESTRICT pc = out.data;
        for (size_t i = 0; i < m; i++) {
            pc[i] = mora_vec_dot(pa + i * k, pb, k);
        }
        return out;
    }
    if (lhs.rank == 1 && rhs.rank == 2) {
        if (lhs.dims[0] != rhs.dims[0]) {
            fprintf(stderr, "error[E0402]: matmul mismatch\n"); exit(1);
        }
        int64_t dims[1] = { rhs.dims[1] };
        MoraTensor out = mora_zeros(a, 1, dims);
        size_t k = (size_t)lhs.dims[0], n = (size_t)rhs.dims[1];
        const float * MORA_RESTRICT pa = lhs.data;
        const float * MORA_RESTRICT pb = rhs.data;
        float * MORA_RESTRICT pc = out.data;
        for (size_t p = 0; p < k; p++) {
            mora_vec_fma_scalar(pc, pb + p * n, pa[p], n);
        }
        return out;
    }
    fprintf(stderr, "error[E0402]: rank matmul tidak didukung (%zu @ %zu)\n", lhs.rank, rhs.rank);
    exit(1);
}

static float mora_matmul_scalar(MoraTensor lhs, MoraTensor rhs) {
    if (lhs.rank != 1 || rhs.rank != 1 || lhs.dims[0] != rhs.dims[0]) {
        fprintf(stderr, "error[E0402]: dot product mismatch\n"); exit(1);
    }
    return mora_vec_dot(lhs.data, rhs.data, lhs.len);
}

static const char *mora_str_concat(MoraArena *a, const char *x, const char *y) {
    size_t lx = strlen(x), ly = strlen(y);
    char *buf = (char *)mora_arena_alloc(a, lx + ly + 1);
    memcpy(buf, x, lx);
    memcpy(buf + lx, y, ly);
    buf[lx + ly] = '\0';
    return buf;
}

static const char *mora_i64_to_str(MoraArena *a, int64_t v) {
    char *buf = (char *)mora_arena_alloc(a, 32);
    snprintf(buf, 32, "%lld", (long long)v);
    return buf;
}

static const char *mora_f32_to_str(MoraArena *a, float v) {
    char *buf = (char *)mora_arena_alloc(a, 32);
    snprintf(buf, 32, "%.7g", (double)v);
    return buf;
}

static const char *mora_shape_to_str(MoraArena *a, MoraShape s) {
    size_t cap = 64 + s.len * 24;
    char *buf = (char *)mora_arena_alloc(a, cap);
    size_t pos = 0;
    buf[pos++] = '[';
    for (size_t i = 0; i < s.len; i++) {
        if (i > 0) { buf[pos++] = ','; buf[pos++] = ' '; }
        pos += (size_t)snprintf(buf + pos, cap - pos, "%lld", (long long)s.dims[i]);
    }
    buf[pos++] = ']';
    buf[pos] = '\0';
    return buf;
}

static void mora_print_shape(MoraShape s) {
    putchar('[');
    for (size_t i = 0; i < s.len; i++) {
        if (i > 0) printf(", ");
        printf("%lld", (long long)s.dims[i]);
    }
    puts("]");
}

static void mora_print_tensor(MoraTensor t) {
    printf("f32[");
    for (size_t i = 0; i < t.rank; i++) {
        if (i > 0) printf(", ");
        printf("%lld", (long long)t.dims[i]);
    }
    printf("]([");
    size_t prev = t.len < 6 ? t.len : 6;
    for (size_t i = 0; i < prev; i++) {
        if (i > 0) printf(", ");
        printf("%.4f", (double)t.data[i]);
    }
    if (t.len > prev) printf(", ...");
    puts("])");
}

static const char *mora_env_get(MoraArena *a, const char *key) {
    const char *val = getenv(key);
    if (!val) {
        fprintf(stderr, "error[E0401]: environment variable '%s' tidak ditemukan\n", key);
        exit(1);
    }
    size_t n = strlen(val);
    char *buf = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(buf, val, n + 1u);
    return buf;
}

static const char *mora_env_get_or(MoraArena *a, const char *key, const char *def) {
    const char *val = getenv(key);
    const char *src = val ? val : def;
    size_t n = strlen(src);
    char *buf = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(buf, src, n + 1u);
    return buf;
}

static void mora_assert_tensor_shape(MoraTensor t, size_t expected_rank, const int64_t *expected_dims) {
    if (t.rank != expected_rank) {
        fprintf(stderr, "error[E0402]: rank tensor GGUF/runtime tidak cocok dengan anotasi (diharapkan %zu, ditemukan %zu)\n",
                expected_rank, t.rank);
        exit(1);
    }
    for (size_t i = 0; i < expected_rank; i++) {
        if (expected_dims[i] >= 0 && t.dims[i] != expected_dims[i]) {
            fprintf(stderr, "error[E0402]: dimensi axis ke-%zu tidak cocok (diharapkan %lld, ditemukan %lld)\n",
                    i, (long long)expected_dims[i], (long long)t.dims[i]);
            exit(1);
        }
    }
}
"#;

const C99_GGUF_RUNTIME: &str = r#"
typedef struct {
    const uint8_t *buf;
    size_t len;
    size_t pos;
} MoraGgufCur;

typedef struct {
    char *data;
    size_t len;
    size_t cap;
} MoraGgufStrBuf;

static uint8_t *mora_gguf_read_file(const char *path, size_t *out_len) {
    FILE *f = fopen(path, "rb");
    if (!f) {
        fprintf(stderr, "error[E0401]: gagal membuka file GGUF '%s'\n", path);
        exit(1);
    }
    if (fseek(f, 0, SEEK_END) != 0) { fclose(f); exit(1); }
    long sz = ftell(f);
    if (sz < 0) { fclose(f); exit(1); }
    rewind(f);
    size_t n = (size_t)sz;
    uint8_t *buf = (uint8_t *)malloc(n > 0 ? n : 1u);
    if (!buf) { fclose(f); fprintf(stderr, "mora native OOM (gguf)\n"); exit(1); }
    if (n > 0 && fread(buf, 1u, n, f) != n) {
        free(buf);
        fclose(f);
        fprintf(stderr, "error[E0401]: gagal membaca file GGUF '%s'\n", path);
        exit(1);
    }
    fclose(f);
    *out_len = n;
    return buf;
}

static const uint8_t *mora_gguf_take(MoraGgufCur *c, size_t n) {
    if (n > c->len - c->pos) {
        fprintf(stderr, "error[E0401]: file GGUF terpotong pada offset %zu\n", c->pos);
        exit(1);
    }
    const uint8_t *p = c->buf + c->pos;
    c->pos += n;
    return p;
}

static uint8_t mora_gguf_u8(MoraGgufCur *c) { return mora_gguf_take(c, 1u)[0]; }

static uint16_t mora_gguf_u16_le(const uint8_t *p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint32_t mora_gguf_u32_le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static uint64_t mora_gguf_u64_le(const uint8_t *p) {
    return (uint64_t)p[0] | ((uint64_t)p[1] << 8) | ((uint64_t)p[2] << 16) | ((uint64_t)p[3] << 24)
        | ((uint64_t)p[4] << 32) | ((uint64_t)p[5] << 40) | ((uint64_t)p[6] << 48) | ((uint64_t)p[7] << 56);
}

static uint16_t mora_gguf_u16(MoraGgufCur *c) { return mora_gguf_u16_le(mora_gguf_take(c, 2u)); }
static uint32_t mora_gguf_u32(MoraGgufCur *c) { return mora_gguf_u32_le(mora_gguf_take(c, 4u)); }
static uint64_t mora_gguf_u64(MoraGgufCur *c) { return mora_gguf_u64_le(mora_gguf_take(c, 8u)); }

static float mora_gguf_f32_le(const uint8_t *p) {
    uint32_t b = mora_gguf_u32_le(p);
    float v;
    memcpy(&v, &b, sizeof(v));
    return v;
}

static double mora_gguf_f64_le(const uint8_t *p) {
    uint64_t b = mora_gguf_u64_le(p);
    double v;
    memcpy(&v, &b, sizeof(v));
    return v;
}

static const char *mora_gguf_str(MoraGgufCur *c, size_t *out_len) {
    uint64_t n = mora_gguf_u64(c);
    if (n > 64ULL * 1024ULL * 1024ULL) {
        fprintf(stderr, "error[E0401]: string GGUF terlalu panjang\n");
        exit(1);
    }
    *out_len = (size_t)n;
    return (const char *)mora_gguf_take(c, (size_t)n);
}

static void mora_gguf_sb_append(MoraGgufStrBuf *sb, const char *s, size_t n) {
    if (sb->len + n + 1u > sb->cap) {
        size_t ncap = sb->cap == 0 ? 128u : sb->cap * 2u;
        while (ncap < sb->len + n + 1u) ncap *= 2u;
        char *p = (char *)realloc(sb->data, ncap);
        if (!p) { fprintf(stderr, "mora native OOM (gguf meta)\n"); exit(1); }
        sb->data = p;
        sb->cap = ncap;
    }
    if (n > 0) memcpy(sb->data + sb->len, s, n);
    sb->len += n;
    sb->data[sb->len] = '\0';
}

static void mora_gguf_read_meta_val(
    MoraGgufCur *c,
    uint32_t vtype,
    MoraGgufStrBuf *sb,
    uint64_t *align_out,
    int depth
) {
    if (depth > 8) { fprintf(stderr, "error[E0401]: array metadata GGUF terlalu dalam\n"); exit(1); }
    char tmp[64];
    switch (vtype) {
        case 0: {
            uint8_t v = mora_gguf_u8(c);
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%u", (unsigned)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 1: {
            int8_t v = (int8_t)mora_gguf_u8(c);
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%d", (int)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 2: {
            uint16_t v = mora_gguf_u16(c);
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%u", (unsigned)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 3: {
            int16_t v = (int16_t)mora_gguf_u16(c);
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%d", (int)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 4: {
            uint32_t v = mora_gguf_u32(c);
            if (align_out && v > 0) *align_out = (uint64_t)v;
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%u", v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 5: {
            int32_t v = (int32_t)mora_gguf_u32(c);
            if (align_out && v > 0) *align_out = (uint64_t)v;
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%d", v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 6: {
            float v = mora_gguf_f32_le(mora_gguf_take(c, 4u));
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%g", (double)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 7: {
            uint8_t v = mora_gguf_u8(c);
            if (sb) mora_gguf_sb_append(sb, v ? "true" : "false", v ? 4u : 5u);
            break;
        }
        case 8: {
            size_t slen = 0;
            const char *s = mora_gguf_str(c, &slen);
            if (sb) mora_gguf_sb_append(sb, s, slen);
            break;
        }
        case 9: {
            uint32_t elem_t = mora_gguf_u32(c);
            uint64_t cnt = mora_gguf_u64(c);
            if (cnt > 1000000ULL) { fprintf(stderr, "error[E0401]: array metadata GGUF terlalu besar\n"); exit(1); }
            if (sb) mora_gguf_sb_append(sb, "[", 1u);
            for (uint64_t i = 0; i < cnt; i++) {
                if (sb && i > 0) mora_gguf_sb_append(sb, ", ", 2u);
                mora_gguf_read_meta_val(c, elem_t, sb, NULL, depth + 1);
            }
            if (sb) mora_gguf_sb_append(sb, "]", 1u);
            break;
        }
        case 10: {
            uint64_t v = mora_gguf_u64(c);
            if (align_out && v > 0) *align_out = v;
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%llu", (unsigned long long)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 11: {
            int64_t v = (int64_t)mora_gguf_u64(c);
            if (align_out && v > 0) *align_out = (uint64_t)v;
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%lld", (long long)v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        case 12: {
            double v = mora_gguf_f64_le(mora_gguf_take(c, 8u));
            if (sb) { int n = snprintf(tmp, sizeof(tmp), "%g", v); mora_gguf_sb_append(sb, tmp, (size_t)n); }
            break;
        }
        default:
            fprintf(stderr, "error[E0401]: tipe metadata GGUF tidak dikenal: %u\n", vtype);
            exit(1);
    }
}

static void mora_gguf_parse_header(MoraGgufCur *c, uint64_t *tensor_count, uint64_t *kv_count) {
    const uint8_t *magic = mora_gguf_take(c, 4u);
    if (memcmp(magic, "GGUF", 4u) != 0) {
        fprintf(stderr, "error[E0401]: file bukan GGUF valid\n");
        exit(1);
    }
    uint32_t ver = mora_gguf_u32(c);
    if (ver != 2u && ver != 3u) {
        fprintf(stderr, "error[E0401]: versi GGUF %u tidak didukung\n", ver);
        exit(1);
    }
    *tensor_count = mora_gguf_u64(c);
    *kv_count = mora_gguf_u64(c);
    if (*tensor_count > 1000000ULL || *kv_count > 1000000ULL) {
        fprintf(stderr, "error[E0401]: header GGUF melebihi batas\n");
        exit(1);
    }
}

static const char *mora_gguf_meta(MoraArena *a, const char *path, const char *target_key) {
    size_t flen = 0;
    uint8_t *fbuf = mora_gguf_read_file(path, &flen);
    MoraGgufCur c = { fbuf, flen, 0u };
    uint64_t tensor_count = 0, kv_count = 0;
    mora_gguf_parse_header(&c, &tensor_count, &kv_count);
    size_t tlen = strlen(target_key);
    for (uint64_t i = 0; i < kv_count; i++) {
        size_t klen = 0;
        const char *k = mora_gguf_str(&c, &klen);
        uint32_t vtype = mora_gguf_u32(&c);
        if (klen == tlen && memcmp(k, target_key, tlen) == 0) {
            MoraGgufStrBuf sb = { NULL, 0u, 0u };
            mora_gguf_read_meta_val(&c, vtype, &sb, NULL, 0);
            size_t slen = sb.len;
            char *res = (char *)mora_arena_alloc(a, slen + 1u);
            if (slen > 0 && sb.data) memcpy(res, sb.data, slen);
            res[slen] = '\0';
            free(sb.data);
            free(fbuf);
            return res;
        }
        mora_gguf_read_meta_val(&c, vtype, NULL, NULL, 0);
    }
    free(fbuf);
    fprintf(stderr, "error[E0401]: metadata GGUF '%s' tidak ditemukan\n", target_key);
    exit(1);
}

static float mora_gguf_f16_to_f32(uint16_t bits) {
    uint32_t sign = ((uint32_t)(bits & 0x8000u)) << 16;
    uint32_t exp = (uint32_t)((bits >> 10) & 0x1Fu);
    uint32_t frac = (uint32_t)(bits & 0x03FFu);
    uint32_t out_bits;
    if (exp == 0u) {
        if (frac == 0u) {
            out_bits = sign;
        } else {
            uint32_t f = frac;
            int32_t e = -14;
            while ((f & 0x0400u) == 0u) { f <<= 1; e -= 1; }
            f &= 0x03FFu;
            out_bits = sign | (((uint32_t)(e + 127)) << 23) | (f << 13);
        }
    } else if (exp == 31u) {
        uint32_t nan_bits = frac == 0u ? 0u : ((frac << 13) | 0x00400000u);
        out_bits = sign | 0x7F800000u | nan_bits;
    } else {
        out_bits = sign | (((uint32_t)((int32_t)exp - 15 + 127)) << 23) | (frac << 13);
    }
    float res;
    memcpy(&res, &out_bits, sizeof(res));
    return res;
}

static void mora_gguf_get_scale_min_k4(int j, const uint8_t *q, uint8_t *d, uint8_t *m) {
    if (j < 4) {
        *d = q[j] & 63u;
        *m = q[j + 4] & 63u;
    } else {
        *d = (uint8_t)((q[j + 4] & 0x0Fu) | ((q[j - 4] >> 6) << 4));
        *m = (uint8_t)((q[j + 4] >> 4) | ((q[j] >> 6) << 4));
    }
}

static MoraTensor mora_gguf_load(MoraArena *a, const char *path, const char *target_name) {
    size_t flen = 0;
    uint8_t *fbuf = mora_gguf_read_file(path, &flen);
    MoraGgufCur c = { fbuf, flen, 0u };
    uint64_t tensor_count = 0, kv_count = 0;
    mora_gguf_parse_header(&c, &tensor_count, &kv_count);
    uint64_t alignment = 32ULL;
    const char *align_key = "general.alignment";
    size_t align_klen = strlen(align_key);
    for (uint64_t i = 0; i < kv_count; i++) {
        size_t klen = 0;
        const char *k = mora_gguf_str(&c, &klen);
        uint32_t vtype = mora_gguf_u32(&c);
        bool is_align = (klen == align_klen && memcmp(k, align_key, align_klen) == 0);
        mora_gguf_read_meta_val(&c, vtype, NULL, is_align ? &alignment : NULL, 0);
    }
    if (alignment == 0ULL || (alignment & (alignment - 1ULL)) != 0ULL) {
        free(fbuf);
        fprintf(stderr, "error[E0401]: alignment GGUF tidak valid\n");
        exit(1);
    }
    size_t tlen = strlen(target_name);
    bool found = false;
    size_t found_rank = 0;
    int64_t found_dims[8] = {0};
    uint32_t found_type = 0;
    uint64_t found_off = 0;
    for (uint64_t i = 0; i < tensor_count; i++) {
        size_t nlen = 0;
        const char *nm = mora_gguf_str(&c, &nlen);
        uint32_t nd = mora_gguf_u32(&c);
        if (nd == 0u || nd > 8u) {
            free(fbuf);
            fprintf(stderr, "error[E0401]: jumlah dimensi tensor GGUF tidak valid: %u\n", nd);
            exit(1);
        }
        uint64_t gg_dims[8];
        for (uint32_t d = 0; d < nd; d++) gg_dims[d] = mora_gguf_u64(&c);
        uint32_t gtype = mora_gguf_u32(&c);
        uint64_t off = mora_gguf_u64(&c);
        if (nlen == tlen && memcmp(nm, target_name, tlen) == 0) {
            found = true;
            found_rank = (size_t)nd;
            for (uint32_t d = 0; d < nd; d++) {
                found_dims[d] = (int64_t)gg_dims[nd - 1u - d];
            }
            found_type = gtype;
            found_off = off;
        }
    }
    if (!found) {
        free(fbuf);
        fprintf(stderr, "error[E0401]: tensor '%s' tidak ditemukan di GGUF '%s'\n", target_name, path);
        exit(1);
    }
    uint64_t mask = alignment - 1ULL;
    uint64_t data_start = ((uint64_t)c.pos + mask) & ~mask;
    if (data_start > flen || found_off > (uint64_t)flen - data_start) {
        free(fbuf);
        fprintf(stderr, "error[E0401]: offset tensor GGUF keluar batas file\n");
        exit(1);
    }
    size_t start = (size_t)(data_start + found_off);
    size_t numel = 1u;
    for (size_t d = 0; d < found_rank; d++) {
        if (found_dims[d] < 0) { free(fbuf); exit(1); }
        numel *= (size_t)found_dims[d];
    }
    size_t raw_bytes = 0;
    if (found_type == 0u) raw_bytes = numel * 4u;
    else if (found_type == 1u || found_type == 30u) raw_bytes = numel * 2u;
    else if (found_type == 8u) {
        if ((numel % 32u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q8_0 butuh kelipatan 32 elemen\n"); exit(1); }
        raw_bytes = (numel / 32u) * 34u;
    } else if (found_type == 2u) {
        if ((numel % 32u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q4_0 butuh kelipatan 32 elemen\n"); exit(1); }
        raw_bytes = (numel / 32u) * 18u;
    } else if (found_type == 12u) {
        if ((numel % 256u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q4_K butuh kelipatan 256 elemen\n"); exit(1); }
        raw_bytes = (numel / 256u) * 144u;
    } else if (found_type == 14u) {
        if ((numel % 256u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q6_K butuh kelipatan 256 elemen\n"); exit(1); }
        raw_bytes = (numel / 256u) * 210u;
    } else {
        free(fbuf);
        fprintf(stderr, "error[E0401]: tipe GGUF %u tidak didukung\n", found_type);
        exit(1);
    }
    if (raw_bytes > flen - start) {
        free(fbuf);
        fprintf(stderr, "error[E0401]: data tensor GGUF '%s' terpotong\n", target_name);
        exit(1);
    }
    const uint8_t *raw = fbuf + start;
    MoraTensor out = mora_tensor_alloc(a, found_rank, found_dims);
    if (found_type == 0u) {
        for (size_t i = 0; i < numel; i++) out.data[i] = mora_gguf_f32_le(raw + i * 4u);
    } else if (found_type == 1u) {
        for (size_t i = 0; i < numel; i++) out.data[i] = mora_gguf_f16_to_f32(mora_gguf_u16_le(raw + i * 2u));
    } else if (found_type == 30u) {
        for (size_t i = 0; i < numel; i++) {
            uint32_t bits = ((uint32_t)mora_gguf_u16_le(raw + i * 2u)) << 16;
            memcpy(&out.data[i], &bits, sizeof(float));
        }
    } else if (found_type == 8u) {
        size_t nb = numel / 32u;
        for (size_t b = 0; b < nb; b++) {
            const uint8_t *blk = raw + b * 34u;
            float sc = mora_gguf_f16_to_f32(mora_gguf_u16_le(blk));
            for (size_t j = 0; j < 32u; j++) {
                out.data[b * 32u + j] = (float)(int8_t)blk[2u + j] * sc;
            }
        }
    } else if (found_type == 12u) {
        size_t nb = numel / 256u;
        for (size_t b = 0; b < nb; b++) {
            const uint8_t *blk = raw + b * 144u;
            float d = mora_gguf_f16_to_f32(mora_gguf_u16_le(blk));
            float dmin = mora_gguf_f16_to_f32(mora_gguf_u16_le(blk + 2u));
            const uint8_t *scales = blk + 4u;
            const uint8_t *qs = blk + 16u;
            size_t base_i = b * 256u;
            for (int c = 0; c < 4; c++) {
                uint8_t sc1 = 0, m1 = 0, sc2 = 0, m2 = 0;
                mora_gguf_get_scale_min_k4(c * 2, scales, &sc1, &m1);
                mora_gguf_get_scale_min_k4(c * 2 + 1, scales, &sc2, &m2);
                float d1 = d * (float)sc1;
                float min1 = dmin * (float)m1;
                float d2 = d * (float)sc2;
                float min2 = dmin * (float)m2;
                const uint8_t *q = qs + (size_t)c * 32u;
                size_t chunk_base = base_i + (size_t)c * 64u;
                for (size_t l = 0; l < 32u; l++) {
                    out.data[chunk_base + l] = d1 * (float)(q[l] & 0x0Fu) - min1;
                    out.data[chunk_base + 32u + l] = d2 * (float)(q[l] >> 4) - min2;
                }
            }
        }
    } else if (found_type == 14u) {
        size_t nb = numel / 256u;
        for (size_t b = 0; b < nb; b++) {
            const uint8_t *blk = raw + b * 210u;
            const uint8_t *ql = blk;
            const uint8_t *qh = blk + 128u;
            const int8_t *sc = (const int8_t *)(blk + 192u);
            float d = mora_gguf_f16_to_f32(mora_gguf_u16_le(blk + 208u));
            size_t base_i = b * 256u;
            for (size_t h = 0; h < 2u; h++) {
                size_t n = h * 128u;
                const uint8_t *ql_h = ql + h * 64u;
                const uint8_t *qh_h = qh + h * 32u;
                const int8_t *sc_h = sc + h * 8u;
                for (size_t l = 0; l < 32u; l++) {
                    size_t is = l / 16u;
                    int q1 = (int)((ql_h[l] & 0x0Fu) | (((qh_h[l] >> 0) & 3u) << 4)) - 32;
                    int q2 = (int)((ql_h[l + 32u] & 0x0Fu) | (((qh_h[l] >> 2) & 3u) << 4)) - 32;
                    int q3 = (int)((ql_h[l] >> 4) | (((qh_h[l] >> 4) & 3u) << 4)) - 32;
                    int q4 = (int)((ql_h[l + 32u] >> 4) | (((qh_h[l] >> 6) & 3u) << 4)) - 32;
                    out.data[base_i + n + l] = d * (float)sc_h[is] * (float)q1;
                    out.data[base_i + n + l + 32u] = d * (float)sc_h[is + 2u] * (float)q2;
                    out.data[base_i + n + l + 64u] = d * (float)sc_h[is + 4u] * (float)q3;
                    out.data[base_i + n + l + 96u] = d * (float)sc_h[is + 6u] * (float)q4;
                }
            }
        }
    } else {
        size_t nb = numel / 32u;
        for (size_t b = 0; b < nb; b++) {
            const uint8_t *blk = raw + b * 18u;
            float sc = mora_gguf_f16_to_f32(mora_gguf_u16_le(blk));
            size_t base_i = b * 32u;
            for (size_t j = 0; j < 16u; j++) {
                uint8_t byte = blk[2u + j];
                int x0 = (int)(byte & 0x0Fu) - 8;
                int x1 = (int)(byte >> 4) - 8;
                out.data[base_i + j] = (float)x0 * sc;
                out.data[base_i + j + 16u] = (float)x1 * sc;
            }
        }
    }
    free(fbuf);
    return out;
}
"#;

const C99_AUTOGRAD_RUNTIME: &str = r#"
typedef struct {
    float val;
    int32_t grad_id;
    uint32_t grad_gen;
} MoraAgFloat;

typedef struct {
    MoraTensor t;
    int32_t grad_id;
    uint32_t grad_gen;
} MoraAgTensor;

enum {
    MORA_AG_LEAF = 0,
    MORA_AG_NEG,
    MORA_AG_SCALAR_NEG,
    MORA_AG_ELEM_BIN,
    MORA_AG_SCALAR_BIN,
    MORA_AG_SCALAR_SCALAR_BIN,
    MORA_AG_MATMUL,
    MORA_AG_RELU,
    MORA_AG_TRANSPOSE,
    MORA_AG_EXP,
    MORA_AG_LOG,
    MORA_AG_SIGMOID,
    MORA_AG_SILU,
    MORA_AG_TANH,
    MORA_AG_SOFTMAX,
    MORA_AG_SUM,
    MORA_AG_MEAN,
    MORA_AG_MSE_LOSS,
    MORA_AG_CROSS_ENTROPY
};

typedef struct {
    int op;
    int sub_op;
    bool is_scalar;
    bool scalar_left;
    bool has_grad_tensor;
    int32_t a;
    int32_t b;
    float grad_scalar;
    float *grad_tensor;
    MoraTensor a_val;
    MoraTensor b_val;
    MoraTensor out_val;
    float a_scalar;
    float b_scalar;
    size_t rank;
    int64_t dims[8];
    size_t len;
} MoraAgNode;

typedef struct {
    uint32_t gen;
    MoraAgNode *nodes;
    size_t len;
    size_t cap;
    MoraArena arena;
    MoraMark start_mark;
    bool initialized;
} MoraAgTape;

static MoraAgTape g_mora_ag = { 1u, NULL, 0u, 0u, {NULL, 0u, 0u, 0u}, {0u, 0u}, false };

static void mora_ag_ensure_init(void) {
    if (!g_mora_ag.initialized) {
        g_mora_ag.gen = 1u;
        g_mora_ag.start_mark = mora_arena_mark(&g_mora_ag.arena);
        g_mora_ag.initialized = true;
    }
}

static void mora_ag_reset(void) {
    mora_ag_ensure_init();
    mora_arena_reset(&g_mora_ag.arena, g_mora_ag.start_mark);
    g_mora_ag.len = 0u;
    g_mora_ag.gen += 1u;
    if (g_mora_ag.gen == 0u) g_mora_ag.gen = 1u;
}

static void mora_ag_free(void) {
    free(g_mora_ag.nodes);
    g_mora_ag.nodes = NULL;
    g_mora_ag.len = 0u;
    g_mora_ag.cap = 0u;
    for (size_t i = 0; i < g_mora_ag.arena.num_slabs; i++) {
        free(g_mora_ag.arena.slabs[i].buf);
    }
    free(g_mora_ag.arena.slabs);
    g_mora_ag.arena.slabs = NULL;
    g_mora_ag.arena.num_slabs = 0u;
    g_mora_ag.arena.cap_slabs = 0u;
    g_mora_ag.arena.cur_slab = 0u;
    g_mora_ag.initialized = false;
}

static MoraAgFloat mora_ag_float(float v) {
    MoraAgFloat r = { v, -1, 0u };
    return r;
}

static MoraAgTensor mora_ag_wrap(MoraTensor t) {
    MoraAgTensor r = { t, -1, 0u };
    return r;
}

static int32_t mora_ag_active_id(int32_t id, uint32_t gen) {
    mora_ag_ensure_init();
    if (id >= 0 && gen == g_mora_ag.gen && (size_t)id < g_mora_ag.len) {
        return id;
    }
    return -1;
}

static int32_t mora_ag_push_node(MoraAgNode n) {
    mora_ag_ensure_init();
    if (g_mora_ag.len == g_mora_ag.cap) {
        size_t ncap = g_mora_ag.cap == 0u ? 64u : g_mora_ag.cap * 2u;
        MoraAgNode *nn = (MoraAgNode *)realloc(g_mora_ag.nodes, ncap * sizeof(MoraAgNode));
        if (!nn) { fprintf(stderr, "mora native OOM (autograd tape)\n"); exit(1); }
        g_mora_ag.nodes = nn;
        g_mora_ag.cap = ncap;
    }
    int32_t id = (int32_t)g_mora_ag.len;
    g_mora_ag.nodes[g_mora_ag.len++] = n;
    return id;
}

static MoraTensor mora_ag_copy_tensor(MoraTensor src) {
    MoraTensor c = mora_tensor_alloc(&g_mora_ag.arena, src.rank, src.dims);
    if (src.len > 0u) memcpy(c.data, src.data, src.len * sizeof(float));
    return c;
}

static MoraAgNode mora_ag_make_node(int op, bool is_scalar, size_t rank, const int64_t *dims, size_t len) {
    MoraAgNode n;
    memset(&n, 0, sizeof(n));
    n.op = op;
    n.is_scalar = is_scalar;
    n.a = -1;
    n.b = -1;
    n.rank = rank;
    n.len = len;
    if (dims) {
        for (size_t i = 0; i < rank && i < 8u; i++) n.dims[i] = dims[i];
    }
    return n;
}

static void mora_ag_accum_scalar(int32_t nid, float g) {
    if (nid < 0 || (size_t)nid >= g_mora_ag.len) return;
    g_mora_ag.nodes[nid].grad_scalar += g;
}

static void mora_ag_accum_tensor(int32_t nid, const float *g, size_t n) {
    if (nid < 0 || (size_t)nid >= g_mora_ag.len) return;
    MoraAgNode *node = &g_mora_ag.nodes[nid];
    if (!node->has_grad_tensor) {
        node->grad_tensor = (float *)mora_arena_alloc(&g_mora_ag.arena, node->len * sizeof(float));
        if (node->len > 0u) memset(node->grad_tensor, 0, node->len * sizeof(float));
        node->has_grad_tensor = true;
    }
    size_t count = n < node->len ? n : node->len;
    for (size_t i = 0; i < count; i++) node->grad_tensor[i] += g[i];
}

static MoraAgTensor mora_ag_track(MoraAgTensor t) {
    mora_ag_ensure_init();
    MoraAgNode n = mora_ag_make_node(MORA_AG_LEAF, false, t.t.rank, t.t.dims, t.t.len);
    int32_t id = mora_ag_push_node(n);
    MoraAgTensor out = t;
    out.grad_id = id;
    out.grad_gen = g_mora_ag.gen;
    return out;
}

static MoraAgTensor mora_ag_detach(MoraAgTensor t) {
    t.grad_id = -1;
    t.grad_gen = 0u;
    return t;
}

static MoraAgTensor mora_ag_tensor_promote(MoraArena *caller, MoraAgTensor src) {
    MoraAgTensor out;
    out.t = mora_tensor_promote(caller, src.t);
    out.grad_id = src.grad_id;
    out.grad_gen = src.grad_gen;
    return out;
}

static MoraAgTensor mora_ag_grad(MoraArena *a, MoraAgTensor src) {
    int32_t nid = mora_ag_active_id(src.grad_id, src.grad_gen);
    if (nid < 0) {
        fprintf(stderr, "error[E0407]: tensor belum ditrack dengan autograd.track(...); tidak memiliki gradien\n");
        exit(1);
    }
    MoraAgNode *node = &g_mora_ag.nodes[nid];
    if (node->is_scalar) {
        fprintf(stderr, "error[E0407]: node autograd bukan tensor\n");
        exit(1);
    }
    MoraTensor out = mora_zeros(a, src.t.rank, src.t.dims);
    if (node->has_grad_tensor && node->grad_tensor && out.len > 0u) {
        size_t n = out.len < node->len ? out.len : node->len;
        memcpy(out.data, node->grad_tensor, n * sizeof(float));
    }
    return mora_ag_wrap(out);
}

static void mora_ag_backward(MoraAgFloat loss) {
    int32_t root = mora_ag_active_id(loss.grad_id, loss.grad_gen);
    if (root < 0 || !g_mora_ag.nodes[root].is_scalar) {
        fprintf(stderr, "error[E0407]: nilai loss tidak terhubung ke graf autograd (gunakan autograd.track pada parameter)\n");
        exit(1);
    }
    g_mora_ag.nodes[root].grad_scalar += 1.0f;

    MoraMark bw_mark = mora_arena_mark(&g_mora_ag.arena);
    for (size_t k = (size_t)root + 1u; k > 0u; k--) {
        size_t idx = k - 1u;
        MoraAgNode node = g_mora_ag.nodes[idx];
        if (node.is_scalar) {
            float g = node.grad_scalar;
            if (g == 0.0f) continue;
            switch (node.op) {
                case MORA_AG_LEAF: break;
                case MORA_AG_SCALAR_NEG:
                    mora_ag_accum_scalar(node.a, -g);
                    break;
                case MORA_AG_SCALAR_SCALAR_BIN:
                    if (node.sub_op == 0) {
                        mora_ag_accum_scalar(node.a, g);
                        mora_ag_accum_scalar(node.b, g);
                    } else if (node.sub_op == 1) {
                        mora_ag_accum_scalar(node.a, g);
                        mora_ag_accum_scalar(node.b, -g);
                    } else if (node.sub_op == 2) {
                        mora_ag_accum_scalar(node.a, g * node.b_scalar);
                        mora_ag_accum_scalar(node.b, g * node.a_scalar);
                    } else {
                        mora_ag_accum_scalar(node.a, g / node.b_scalar);
                        mora_ag_accum_scalar(node.b, -g * node.a_scalar / (node.b_scalar * node.b_scalar));
                    }
                    break;
                case MORA_AG_MATMUL: {
                    size_t n = node.a_val.len;
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = g * node.b_val.data[i];
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    if (node.b >= 0) {
                        float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) gb[i] = g * node.a_val.data[i];
                        mora_ag_accum_tensor(node.b, gb, n);
                    }
                    break;
                }
                case MORA_AG_SUM:
                    if (node.a >= 0) {
                        size_t n = node.len;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = g;
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    break;
                case MORA_AG_MEAN:
                    if (node.a >= 0) {
                        size_t n = node.len;
                        float sc = n > 0u ? g / (float)n : 0.0f;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = sc;
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    break;
                case MORA_AG_MSE_LOSS: {
                    size_t n = node.a_val.len;
                    float sc = n > 0u ? (g * 2.0f / (float)n) : 0.0f;
                    if (node.a >= 0 || node.b >= 0) {
                        float *diff = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) {
                            diff[i] = sc * (node.a_val.data[i] - node.b_val.data[i]);
                        }
                        if (node.a >= 0) mora_ag_accum_tensor(node.a, diff, n);
                        if (node.b >= 0) {
                            for (size_t i = 0; i < n; i++) diff[i] = -diff[i];
                            mora_ag_accum_tensor(node.b, diff, n);
                        }
                    }
                    break;
                }
                case MORA_AG_CROSS_ENTROPY: {
                    size_t rows = (size_t)node.out_val.dims[0];
                    size_t cols = (size_t)node.out_val.dims[1];
                    float inv_b = rows > 0u ? g / (float)rows : 0.0f;
                    if (node.a >= 0) {
                        float *gl = (float *)mora_arena_alloc(&g_mora_ag.arena, rows * cols * sizeof(float));
                        for (size_t r = 0; r < rows; r++) {
                            size_t off = r * cols;
                            float rsum = 0.0f;
                            for (size_t c = 0; c < cols; c++) rsum += node.b_val.data[off + c];
                            for (size_t c = 0; c < cols; c++) {
                                float p = node.out_val.data[off + c];
                                float t = node.b_val.data[off + c];
                                gl[off + c] = inv_b * (rsum * p - t);
                            }
                        }
                        mora_ag_accum_tensor(node.a, gl, rows * cols);
                    }
                    if (node.b >= 0) {
                        float *gt = (float *)mora_arena_alloc(&g_mora_ag.arena, rows * cols * sizeof(float));
                        for (size_t i = 0; i < rows * cols; i++) gt[i] = -inv_b * node.a_val.data[i];
                        mora_ag_accum_tensor(node.b, gt, rows * cols);
                    }
                    break;
                }
                default: break;
            }
        } else {
            if (!node.has_grad_tensor || !node.grad_tensor) continue;
            const float *gout = node.grad_tensor;
            size_t out_len = node.len;
            switch (node.op) {
                case MORA_AG_LEAF: break;
                case MORA_AG_NEG:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = -gout[i];
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_ELEM_BIN: {
                    size_t max_rank = node.rank;
                    size_t ls[8], rs[8], coords[8];
                    mora_compute_bcast_strides(node.a_val.dims, node.a_val.rank, max_rank, ls);
                    mora_compute_bcast_strides(node.b_val.dims, node.b_val.rank, max_rank, rs);
                    memset(coords, 0, sizeof(coords));
                    float *ga = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.a_val.len * sizeof(float)) : NULL;
                    float *gb = node.b >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.b_val.len * sizeof(float)) : NULL;
                    if (ga && node.a_val.len > 0u) memset(ga, 0, node.a_val.len * sizeof(float));
                    if (gb && node.b_val.len > 0u) memset(gb, 0, node.b_val.len * sizeof(float));
                    for (size_t i = 0; i < out_len; i++) {
                        float g = gout[i];
                        size_t lo = 0u, ro = 0u;
                        for (size_t ax = 0; ax < max_rank; ax++) {
                            lo += coords[ax] * ls[ax];
                            ro += coords[ax] * rs[ax];
                        }
                        float av = node.a_val.data[lo];
                        float bv = node.b_val.data[ro];
                        if (node.sub_op == 0) {
                            if (ga) ga[lo] += g;
                            if (gb) gb[ro] += g;
                        } else if (node.sub_op == 1) {
                            if (ga) ga[lo] += g;
                            if (gb) gb[ro] -= g;
                        } else if (node.sub_op == 2) {
                            if (ga) ga[lo] += g * bv;
                            if (gb) gb[ro] += g * av;
                        } else {
                            if (ga) ga[lo] += g / bv;
                            if (gb) gb[ro] -= g * av / (bv * bv);
                        }
                        for (size_t ax = max_rank; ax > 0u; ax--) {
                            size_t a = ax - 1u;
                            coords[a]++;
                            if (coords[a] < (size_t)node.dims[a]) break;
                            coords[a] = 0u;
                        }
                    }
                    if (ga) mora_ag_accum_tensor(node.a, ga, node.a_val.len);
                    if (gb) mora_ag_accum_tensor(node.b, gb, node.b_val.len);
                    break;
                }
                case MORA_AG_SCALAR_BIN: {
                    size_t n = node.a_val.len;
                    float *gt = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float)) : NULL;
                    float gs = 0.0f;
                    float sv = node.a_scalar;
                    for (size_t i = 0; i < n; i++) {
                        float g = gout[i];
                        float tv = node.a_val.data[i];
                        if (node.sub_op == 0) {
                            if (gt) gt[i] = g;
                            gs += g;
                        } else if (node.sub_op == 1) {
                            if (node.scalar_left) {
                                gs += g;
                                if (gt) gt[i] = -g;
                            } else {
                                if (gt) gt[i] = g;
                                gs -= g;
                            }
                        } else if (node.sub_op == 2) {
                            if (gt) gt[i] = g * sv;
                            gs += g * tv;
                        } else {
                            if (node.scalar_left) {
                                gs += g / tv;
                                if (gt) gt[i] = -g * sv / (tv * tv);
                            } else {
                                if (gt) gt[i] = g / sv;
                                gs -= g * tv / (sv * sv);
                            }
                        }
                    }
                    if (gt) mora_ag_accum_tensor(node.a, gt, n);
                    if (node.b >= 0) mora_ag_accum_scalar(node.b, gs);
                    break;
                }
                case MORA_AG_MATMUL: {
                    if (node.a_val.rank == 2u && node.b_val.rank == 2u) {
                        size_t m = (size_t)node.a_val.dims[0], k_d = (size_t)node.a_val.dims[1], n = (size_t)node.b_val.dims[1];
                        if (node.a >= 0) {
                            float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, m * k_d * sizeof(float));
                            memset(ga, 0, m * k_d * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                for (size_t j = 0; j < n; j++) {
                                    float gij = gout[i * n + j];
                                    for (size_t p = 0; p < k_d; p++) {
                                        ga[i * k_d + p] += gij * node.b_val.data[p * n + j];
                                    }
                                }
                            }
                            mora_ag_accum_tensor(node.a, ga, m * k_d);
                        }
                        if (node.b >= 0) {
                            float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * n * sizeof(float));
                            memset(gb, 0, k_d * n * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                for (size_t p = 0; p < k_d; p++) {
                                    float aip = node.a_val.data[i * k_d + p];
                                    for (size_t j = 0; j < n; j++) {
                                        gb[p * n + j] += aip * gout[i * n + j];
                                    }
                                }
                            }
                            mora_ag_accum_tensor(node.b, gb, k_d * n);
                        }
                    } else if (node.a_val.rank == 2u && node.b_val.rank == 1u) {
                        size_t m = (size_t)node.a_val.dims[0], k_d = (size_t)node.a_val.dims[1];
                        if (node.a >= 0) {
                            float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, m * k_d * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                float gi = gout[i];
                                for (size_t p = 0; p < k_d; p++) ga[i * k_d + p] = gi * node.b_val.data[p];
                            }
                            mora_ag_accum_tensor(node.a, ga, m * k_d);
                        }
                        if (node.b >= 0) {
                            float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * sizeof(float));
                            memset(gb, 0, k_d * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                float gi = gout[i];
                                for (size_t p = 0; p < k_d; p++) gb[p] += node.a_val.data[i * k_d + p] * gi;
                            }
                            mora_ag_accum_tensor(node.b, gb, k_d);
                        }
                    } else if (node.a_val.rank == 1u && node.b_val.rank == 2u) {
                        size_t k_d = (size_t)node.a_val.dims[0], n = (size_t)node.b_val.dims[1];
                        if (node.a >= 0) {
                            float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * sizeof(float));
                            for (size_t p = 0; p < k_d; p++) {
                                float acc = 0.0f;
                                for (size_t j = 0; j < n; j++) acc += node.b_val.data[p * n + j] * gout[j];
                                ga[p] = acc;
                            }
                            mora_ag_accum_tensor(node.a, ga, k_d);
                        }
                        if (node.b >= 0) {
                            float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * n * sizeof(float));
                            for (size_t p = 0; p < k_d; p++) {
                                float ap = node.a_val.data[p];
                                for (size_t j = 0; j < n; j++) gb[p * n + j] = ap * gout[j];
                            }
                            mora_ag_accum_tensor(node.b, gb, k_d * n);
                        }
                    }
                    break;
                }
                case MORA_AG_RELU:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = node.a_val.data[i] > 0.0f ? gout[i] : 0.0f;
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_TRANSPOSE:
                    if (node.a >= 0 && node.rank == 2u) {
                        size_t r_o = (size_t)node.dims[0], c_o = (size_t)node.dims[1];
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, r_o * c_o * sizeof(float));
                        for (size_t r = 0; r < r_o; r++) {
                            for (size_t c = 0; c < c_o; c++) ga[c * r_o + r] = gout[r * c_o + c];
                        }
                        mora_ag_accum_tensor(node.a, ga, r_o * c_o);
                    }
                    break;
                case MORA_AG_EXP:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = gout[i] * node.out_val.data[i];
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_LOG:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = gout[i] / node.a_val.data[i];
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_SIGMOID:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) {
                            float y = node.out_val.data[i];
                            ga[i] = gout[i] * y * (1.0f - y);
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_SILU:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) {
                            float x = node.a_val.data[i];
                            float s = x >= 0.0f ? (1.0f / (1.0f + expf(-x))) : (expf(x) / (1.0f + expf(x)));
                            ga[i] = gout[i] * s * (1.0f + x * (1.0f - s));
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_TANH:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) {
                            float y = node.out_val.data[i];
                            ga[i] = gout[i] * (1.0f - y * y);
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_SOFTMAX:
                    if (node.a >= 0) {
                        size_t cols = node.rank > 0u ? (size_t)node.dims[node.rank - 1u] : 0u;
                        size_t rows = cols > 0u ? out_len / cols : 0u;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t r = 0; r < rows; r++) {
                            size_t off = r * cols;
                            float dot = 0.0f;
                            for (size_t c = 0; c < cols; c++) dot += gout[off + c] * node.out_val.data[off + c];
                            for (size_t c = 0; c < cols; c++) ga[off + c] = node.out_val.data[off + c] * (gout[off + c] - dot);
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                default: break;
            }
        }
    }
    (void)bw_mark;
}

static MoraAgFloat mora_ag_scalar_neg(MoraAgFloat x) {
    int32_t na = mora_ag_active_id(x.grad_id, x.grad_gen);
    MoraAgFloat out = mora_ag_float(-x.val);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_NEG, true, 0u, NULL, 0u);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_scalar_scalar_op(MoraAgFloat a, MoraAgFloat b, int op) {
    float v = op == 0 ? (a.val + b.val) : op == 1 ? (a.val - b.val) : op == 2 ? (a.val * b.val) : (a.val / b.val);
    int32_t na = mora_ag_active_id(a.grad_id, a.grad_gen);
    int32_t nb = mora_ag_active_id(b.grad_id, b.grad_gen);
    MoraAgFloat out = mora_ag_float(v);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_SCALAR_BIN, true, 0u, NULL, 0u);
        n.sub_op = op;
        n.a = na;
        n.b = nb;
        n.a_scalar = a.val;
        n.b_scalar = b.val;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_neg(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_neg(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_NEG, false, t.rank, t.dims, t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_broadcast_op(MoraArena *a, MoraAgTensor lhs, MoraAgTensor rhs, int op) {
    MoraTensor t = mora_broadcast_op(a, lhs.t, rhs.t, op);
    int32_t na = mora_ag_active_id(lhs.grad_id, lhs.grad_gen);
    int32_t nb = mora_ag_active_id(rhs.grad_id, rhs.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_ELEM_BIN, false, t.rank, t.dims, t.len);
        n.sub_op = op;
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(lhs.t);
        n.b_val = mora_ag_copy_tensor(rhs.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_scalar_op(MoraArena *a, MoraAgTensor t, MoraAgFloat s, bool scalar_left, int op) {
    MoraTensor res = mora_scalar_op(a, t.t, s.val, scalar_left, op);
    int32_t nt = mora_ag_active_id(t.grad_id, t.grad_gen);
    int32_t ns = mora_ag_active_id(s.grad_id, s.grad_gen);
    MoraAgTensor out = mora_ag_wrap(res);
    if (nt >= 0 || ns >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_BIN, false, res.rank, res.dims, res.len);
        n.sub_op = op;
        n.scalar_left = scalar_left;
        n.a = nt;
        n.b = ns;
        n.a_val = mora_ag_copy_tensor(t.t);
        n.a_scalar = s.val;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_matmul_tensor(MoraArena *a, MoraAgTensor lhs, MoraAgTensor rhs) {
    MoraTensor t = mora_matmul_tensor(a, lhs.t, rhs.t);
    int32_t na = mora_ag_active_id(lhs.grad_id, lhs.grad_gen);
    int32_t nb = mora_ag_active_id(rhs.grad_id, rhs.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MATMUL, false, t.rank, t.dims, t.len);
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(lhs.t);
        n.b_val = mora_ag_copy_tensor(rhs.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_matmul_scalar(MoraAgTensor lhs, MoraAgTensor rhs) {
    float f = mora_matmul_scalar(lhs.t, rhs.t);
    int32_t na = mora_ag_active_id(lhs.grad_id, lhs.grad_gen);
    int32_t nb = mora_ag_active_id(rhs.grad_id, rhs.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MATMUL, true, 0u, NULL, 0u);
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(lhs.t);
        n.b_val = mora_ag_copy_tensor(rhs.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_relu(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_relu(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_RELU, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_transpose(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_transpose(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_TRANSPOSE, false, t.rank, t.dims, t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_exp(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_exp(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_EXP, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_log(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_log(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_LOG, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_sigmoid(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_sigmoid(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SIGMOID, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_tanh(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_tanh(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_TANH, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_softmax(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_softmax(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SOFTMAX, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_silu(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_silu(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SILU, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_sum(MoraAgTensor src) {
    float f = mora_tensor_sum(src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SUM, true, src.t.rank, src.t.dims, src.t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_mean(MoraAgTensor src) {
    float f = mora_tensor_mean(src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MEAN, true, src.t.rank, src.t.dims, src.t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_mse_loss(MoraAgTensor pred, MoraAgTensor target) {
    float f = mora_tensor_mse_loss(pred.t, target.t);
    int32_t np = mora_ag_active_id(pred.grad_id, pred.grad_gen);
    int32_t nt = mora_ag_active_id(target.grad_id, target.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (np >= 0 || nt >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MSE_LOSS, true, 0u, NULL, 0u);
        n.a = np;
        n.b = nt;
        n.a_val = mora_ag_copy_tensor(pred.t);
        n.b_val = mora_ag_copy_tensor(target.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_cross_entropy(MoraAgTensor logits, MoraAgTensor targets) {
    int32_t nl = mora_ag_active_id(logits.grad_id, logits.grad_gen);
    int32_t nt = mora_ag_active_id(targets.grad_id, targets.grad_gen);
    if (nl < 0 && nt < 0) {
        return mora_ag_float(mora_tensor_cross_entropy(logits.t, targets.t));
    }
    if (logits.t.rank != 2u || targets.t.rank != 2u ||
        logits.t.dims[0] != targets.t.dims[0] || logits.t.dims[1] != targets.t.dims[1]) {
        fprintf(stderr, "error[E0402]: cross_entropy mengharapkan shape logits dan targets 2D yang sama\n");
        exit(1);
    }
    size_t rows = (size_t)logits.t.dims[0], cols = (size_t)logits.t.dims[1];
    if (rows == 0u || cols == 0u) {
        fprintf(stderr, "error[E0401]: cross_entropy dipanggil pada tensor kosong\n");
        exit(1);
    }
    MoraTensor probs = mora_tensor_alloc(&g_mora_ag.arena, 2u, logits.t.dims);
    MoraTensor log_probs = mora_tensor_alloc(&g_mora_ag.arena, 2u, logits.t.dims);
    float total_loss = 0.0f;
    for (size_t r = 0; r < rows; r++) {
        size_t off = r * cols;
        float max_v = logits.t.data[off];
        for (size_t c = 1; c < cols; c++) {
            if (logits.t.data[off + c] > max_v) max_v = logits.t.data[off + c];
        }
        float sum_e = 0.0f;
        for (size_t c = 0; c < cols; c++) {
            float e = expf(logits.t.data[off + c] - max_v);
            probs.data[off + c] = e;
            sum_e += e;
        }
        float inv_s = 1.0f / sum_e;
        float log_z = max_v + logf(sum_e);
        for (size_t c = 0; c < cols; c++) {
            probs.data[off + c] *= inv_s;
            float lp = logits.t.data[off + c] - log_z;
            log_probs.data[off + c] = lp;
            total_loss -= targets.t.data[off + c] * lp;
        }
    }
    MoraAgNode n = mora_ag_make_node(MORA_AG_CROSS_ENTROPY, true, 0u, NULL, 0u);
    n.a = nl;
    n.b = nt;
    n.out_val = probs;
    n.a_val = log_probs;
    n.b_val = mora_ag_copy_tensor(targets.t);
    MoraAgFloat out = mora_ag_float(total_loss / (float)rows);
    out.grad_id = mora_ag_push_node(n);
    out.grad_gen = g_mora_ag.gen;
    return out;
}
"#;

const C99_SYS_RUNTIME: &str = r#"
static MoraArena g_mora_sys_arena = {NULL, 0, 0, 0};

typedef struct MoraListBuf {
    size_t len;
    size_t cap;
    size_t elem_size;
    bool shared;
    uint8_t *data;
    struct MoraListBuf *alloc_next;
} MoraListBuf;

typedef struct {
    MoraListBuf *buf;
} MoraList;

typedef enum {
    MORA_KEY_STR = 0,
    MORA_KEY_I64 = 1,
    MORA_KEY_BOOL = 2
} MoraMapKeyKind;

typedef struct MoraMapBuf {
    size_t len;
    size_t cap;
    size_t key_size;
    size_t val_size;
    MoraMapKeyKind key_kind;
    bool shared;
    uint8_t *keys;
    uint8_t *vals;
    struct MoraMapBuf *alloc_next;
} MoraMapBuf;

typedef struct {
    MoraMapBuf *buf;
} MoraMap;

static MoraListBuf *g_mora_all_lists = NULL;
static MoraMapBuf *g_mora_all_maps = NULL;

static void mora_sys_free(void) {
    MoraListBuf *cur = g_mora_all_lists;
    while (cur) {
        MoraListBuf *nxt = cur->alloc_next;
        free(cur->data);
        free(cur);
        cur = nxt;
    }
    g_mora_all_lists = NULL;
    MoraMapBuf *mcur = g_mora_all_maps;
    while (mcur) {
        MoraMapBuf *mnxt = mcur->alloc_next;
        free(mcur->keys);
        free(mcur->vals);
        free(mcur);
        mcur = mnxt;
    }
    g_mora_all_maps = NULL;
    for (size_t j = 0; j < g_mora_sys_arena.num_slabs; j++) {
        free(g_mora_sys_arena.slabs[j].buf);
    }
    free(g_mora_sys_arena.slabs);
    g_mora_sys_arena.slabs = NULL;
    g_mora_sys_arena.num_slabs = 0;
    g_mora_sys_arena.cap_slabs = 0;
    g_mora_sys_arena.cur_slab = 0;
}

static MoraListBuf *mora_list_buf_alloc(size_t elem_size, size_t len, size_t cap) {
    MoraListBuf *b = (MoraListBuf *)malloc(sizeof(MoraListBuf));
    if (!b) { fprintf(stderr, "mora native OOM (list buf)\n"); exit(1); }
    b->len = len;
    b->cap = cap;
    b->elem_size = elem_size == 0 ? 1 : elem_size;
    b->shared = false;
    b->data = cap > 0 ? (uint8_t *)calloc(cap, b->elem_size) : NULL;
    if (cap > 0 && !b->data) { fprintf(stderr, "mora native OOM (list data)\n"); exit(1); }
    b->alloc_next = g_mora_all_lists;
    g_mora_all_lists = b;
    return b;
}

static MoraList mora_list_new(size_t elem_size, size_t len) {
    MoraList l;
    size_t cap = len > 0 ? len : 0;
    l.buf = mora_list_buf_alloc(elem_size, len, cap);
    return l;
}

static void mora_list_ensure_unique(MoraList *l, size_t elem_size, void (*mark_elem)(void *)) {
    size_t es = elem_size == 0 ? 1 : elem_size;
    if (!l->buf) {
        l->buf = mora_list_buf_alloc(es, 0, 8);
        return;
    }
    if (!l->buf->shared) return;
    MoraListBuf *old = l->buf;
    size_t cap = old->len > 0 ? old->len : 8;
    MoraListBuf *nb = mora_list_buf_alloc(es, old->len, cap);
    if (old->len > 0 && old->data) {
        memcpy(nb->data, old->data, old->len * es);
        if (mark_elem) {
            for (size_t i = 0; i < old->len; i++) {
                mark_elem(nb->data + i * es);
            }
        }
    }
    l->buf = nb;
}

static void mora_list_push_raw(MoraList *l, const void *elem, size_t elem_size, void (*mark_elem)(void *)) {
    size_t es = elem_size == 0 ? 1 : elem_size;
    mora_list_ensure_unique(l, es, mark_elem);
    MoraListBuf *b = l->buf;
    if (b->len >= b->cap) {
        size_t new_cap = b->cap == 0 ? 8 : b->cap * 2;
        uint8_t *nd = (uint8_t *)realloc(b->data, new_cap * es);
        if (!nd) { fprintf(stderr, "mora native OOM (list push)\n"); exit(1); }
        b->data = nd;
        b->cap = new_cap;
    }
    memcpy(b->data + b->len * es, elem, es);
    b->len++;
}

static MoraList mora_list_append_raw(MoraList src, const void *elem, size_t elem_size, void (*mark_elem)(void *)) {
    size_t es = elem_size == 0 ? 1 : elem_size;
    size_t n = src.buf ? src.buf->len : 0;
    MoraList out = mora_list_new(es, n + 1);
    if (n > 0 && src.buf && src.buf->data) {
        memcpy(out.buf->data, src.buf->data, n * es);
        if (mark_elem) {
            for (size_t i = 0; i < n; i++) {
                mark_elem(out.buf->data + i * es);
            }
        }
    }
    memcpy(out.buf->data + n * es, elem, es);
    return out;
}

static const void *mora_list_get_ptr(MoraList l, int64_t idx, size_t elem_size) {
    size_t len = l.buf ? l.buf->len : 0;
    if (idx < 0 || (size_t)idx >= len) {
        fprintf(stderr, "error[E0401]: indeks list %lld di luar batas untuk panjang %zu\n", (long long)idx, len);
        exit(1);
    }
    size_t es = elem_size == 0 ? 1 : elem_size;
    return l.buf->data + (size_t)idx * es;
}

static void *mora_list_get_mut_ptr(MoraList *l, int64_t idx, size_t elem_size, void (*mark_elem)(void *)) {
    size_t es = elem_size == 0 ? 1 : elem_size;
    mora_list_ensure_unique(l, es, mark_elem);
    size_t len = l->buf ? l->buf->len : 0;
    if (idx < 0 || (size_t)idx >= len) {
        fprintf(stderr, "error[E0401]: indeks list %lld di luar batas untuk panjang %zu\n", (long long)idx, len);
        exit(1);
    }
    return l->buf->data + (size_t)idx * es;
}

static int64_t mora_list_len(MoraList l) {
    return l.buf ? (int64_t)l.buf->len : 0;
}

static MoraList mora_shape_to_list(MoraShape s) {
    MoraList out = mora_list_new(sizeof(int64_t), s.len);
    if (s.len > 0) {
        memcpy(out.buf->data, s.dims, s.len * sizeof(int64_t));
    }
    return out;
}

static int mora_map_cmp_key(MoraMapKeyKind kind, const void *a, const void *b) {
    if (kind == MORA_KEY_STR) {
        const char *sa = *(const char *const *)a;
        const char *sb = *(const char *const *)b;
        return strcmp(sa ? sa : "", sb ? sb : "");
    }
    if (kind == MORA_KEY_I64) {
        int64_t ia = *(const int64_t *)a;
        int64_t ib = *(const int64_t *)b;
        return (ia > ib) - (ia < ib);
    }
    bool ba = *(const bool *)a;
    bool bb = *(const bool *)b;
    return (int)ba - (int)bb;
}

static void mora_map_fprint_key(FILE *fp, MoraMapKeyKind kind, const void *key) {
    if (kind == MORA_KEY_STR) {
        const char *s = *(const char *const *)key;
        fputs(s ? s : "", fp);
    } else if (kind == MORA_KEY_I64) {
        fprintf(fp, "%lld", (long long)(*(const int64_t *)key));
    } else {
        fputs((*(const bool *)key) ? "true" : "false", fp);
    }
}

static MoraMapBuf *mora_map_buf_alloc(MoraMapKeyKind kind, size_t ks, size_t vs, size_t len, size_t cap) {
    MoraMapBuf *b = (MoraMapBuf *)malloc(sizeof(MoraMapBuf));
    if (!b) { fprintf(stderr, "mora native OOM (map buf)\n"); exit(1); }
    b->len = len;
    b->cap = cap;
    b->key_size = ks == 0 ? 1 : ks;
    b->val_size = vs == 0 ? 1 : vs;
    b->key_kind = kind;
    b->shared = false;
    b->keys = cap > 0 ? (uint8_t *)calloc(cap, b->key_size) : NULL;
    b->vals = cap > 0 ? (uint8_t *)calloc(cap, b->val_size) : NULL;
    if (cap > 0 && (!b->keys || !b->vals)) { fprintf(stderr, "mora native OOM (map data)\n"); exit(1); }
    b->alloc_next = g_mora_all_maps;
    g_mora_all_maps = b;
    return b;
}

static MoraMap mora_map_new(MoraMapKeyKind kind, size_t ks, size_t vs) {
    MoraMap m;
    m.buf = mora_map_buf_alloc(kind, ks, vs, 0, 0);
    return m;
}

static bool mora_map_bsearch(const MoraMapBuf *b, const void *key, size_t *out_pos) {
    if (!b || b->len == 0) {
        *out_pos = 0;
        return false;
    }
    size_t lo = 0, hi = b->len;
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        int c = mora_map_cmp_key(b->key_kind, b->keys + mid * b->key_size, key);
        if (c < 0) lo = mid + 1;
        else hi = mid;
    }
    *out_pos = lo;
    if (lo < b->len && mora_map_cmp_key(b->key_kind, b->keys + lo * b->key_size, key) == 0) {
        return true;
    }
    return false;
}

static void mora_map_ensure_unique(MoraMap *m, MoraMapKeyKind kind, size_t ks, size_t vs, void (*mark_val)(void *)) {
    size_t rks = ks == 0 ? 1 : ks;
    size_t rvs = vs == 0 ? 1 : vs;
    if (!m->buf) {
        m->buf = mora_map_buf_alloc(kind, rks, rvs, 0, 8);
        return;
    }
    if (!m->buf->shared) return;
    MoraMapBuf *old = m->buf;
    size_t cap = old->len > 0 ? old->len : 8;
    MoraMapBuf *nb = mora_map_buf_alloc(old->key_kind, old->key_size, old->val_size, old->len, cap);
    if (old->len > 0) {
        if (old->keys) memcpy(nb->keys, old->keys, old->len * old->key_size);
        if (old->vals) {
            memcpy(nb->vals, old->vals, old->len * old->val_size);
            if (mark_val) {
                for (size_t i = 0; i < old->len; i++) {
                    mark_val(nb->vals + i * old->val_size);
                }
            }
        }
    }
    m->buf = nb;
}

static void mora_map_set_raw(MoraMap *m, MoraMapKeyKind kind, size_t ks, size_t vs, const void *key, const void *val, void (*mark_val)(void *)) {
    mora_map_ensure_unique(m, kind, ks, vs, mark_val);
    MoraMapBuf *b = m->buf;
    size_t pos = 0;
    if (mora_map_bsearch(b, key, &pos)) {
        memcpy(b->vals + pos * b->val_size, val, b->val_size);
        return;
    }
    if (b->len >= b->cap) {
        size_t new_cap = b->cap == 0 ? 8 : b->cap * 2;
        uint8_t *nk = (uint8_t *)realloc(b->keys, new_cap * b->key_size);
        uint8_t *nv = (uint8_t *)realloc(b->vals, new_cap * b->val_size);
        if (!nk || !nv) { fprintf(stderr, "mora native OOM (map grow)\n"); exit(1); }
        b->keys = nk;
        b->vals = nv;
        b->cap = new_cap;
    }
    if (pos < b->len) {
        memmove(b->keys + (pos + 1) * b->key_size, b->keys + pos * b->key_size, (b->len - pos) * b->key_size);
        memmove(b->vals + (pos + 1) * b->val_size, b->vals + pos * b->val_size, (b->len - pos) * b->val_size);
    }
    memcpy(b->keys + pos * b->key_size, key, b->key_size);
    memcpy(b->vals + pos * b->val_size, val, b->val_size);
    b->len++;
}

static const void *mora_map_find_ptr(MoraMap m, const void *key) {
    size_t pos = 0;
    if (!mora_map_bsearch(m.buf, key, &pos)) return NULL;
    return m.buf->vals + pos * m.buf->val_size;
}

static const void *mora_map_get_ptr(MoraMap m, const void *key, MoraMapKeyKind kind) {
    const void *p = mora_map_find_ptr(m, key);
    if (!p) {
        fprintf(stderr, "error[E0401]: kunci '");
        mora_map_fprint_key(stderr, kind, key);
        fprintf(stderr, "' tidak ditemukan dalam map\n");
        exit(1);
    }
    return p;
}

static void *mora_map_get_mut_ptr(MoraMap *m, const void *key, MoraMapKeyKind kind, size_t ks, size_t vs, void (*mark_val)(void *)) {
    size_t pos = 0;
    if (!mora_map_bsearch(m->buf, key, &pos)) {
        fprintf(stderr, "error[E0401]: kunci '");
        mora_map_fprint_key(stderr, kind, key);
        fprintf(stderr, "' tidak ditemukan pada map saat mutasi\n");
        exit(1);
    }
    mora_map_ensure_unique(m, kind, ks, vs, mark_val);
    return m->buf->vals + pos * m->buf->val_size;
}

static bool mora_map_has_raw(MoraMap m, const void *key) {
    size_t pos = 0;
    return mora_map_bsearch(m.buf, key, &pos);
}

static bool mora_map_remove_raw(MoraMap *m, MoraMapKeyKind kind, size_t ks, size_t vs, const void *key, void (*mark_val)(void *)) {
    size_t pos = 0;
    if (!mora_map_bsearch(m->buf, key, &pos)) return false;
    mora_map_ensure_unique(m, kind, ks, vs, mark_val);
    MoraMapBuf *b = m->buf;
    if (pos + 1 < b->len) {
        memmove(b->keys + pos * b->key_size, b->keys + (pos + 1) * b->key_size, (b->len - pos - 1) * b->key_size);
        memmove(b->vals + pos * b->val_size, b->vals + (pos + 1) * b->val_size, (b->len - pos - 1) * b->val_size);
    }
    b->len--;
    return true;
}

static int64_t mora_map_len(MoraMap m) {
    return m.buf ? (int64_t)m.buf->len : 0;
}

static MoraList mora_map_keys(MoraMap m, size_t key_size) {
    size_t n = m.buf ? m.buf->len : 0;
    size_t rks = key_size == 0 ? 1 : key_size;
    MoraList out = mora_list_new(rks, n);
    if (n > 0 && m.buf->keys) {
        memcpy(out.buf->data, m.buf->keys, n * rks);
    }
    return out;
}

static MoraList mora_map_values(MoraMap m, size_t val_size, void (*mark_val)(void *)) {
    size_t n = m.buf ? m.buf->len : 0;
    size_t rvs = val_size == 0 ? 1 : val_size;
    MoraList out = mora_list_new(rvs, n);
    if (n > 0 && m.buf->vals) {
        memcpy(out.buf->data, m.buf->vals, n * rvs);
        if (mark_val) {
            for (size_t i = 0; i < n; i++) {
                mark_val(out.buf->data + i * rvs);
            }
        }
    }
    return out;
}

typedef struct {
    char *buf;
    size_t len;
    size_t cap;
} MoraStrBuf;

static void mora_sb_init(MoraStrBuf *sb) {
    sb->cap = 64;
    sb->len = 0;
    sb->buf = (char *)malloc(sb->cap);
    if (!sb->buf) { fprintf(stderr, "mora native OOM (sb)\n"); exit(1); }
    sb->buf[0] = '\0';
}

static void mora_sb_reserve(MoraStrBuf *sb, size_t extra) {
    if (sb->len + extra + 1 <= sb->cap) return;
    size_t nc = sb->cap;
    while (nc < sb->len + extra + 1) nc *= 2;
    char *nb = (char *)realloc(sb->buf, nc);
    if (!nb) { fprintf(stderr, "mora native OOM (sb grow)\n"); exit(1); }
    sb->buf = nb;
    sb->cap = nc;
}

static void mora_sb_push_bytes(MoraStrBuf *sb, const char *s, size_t n) {
    if (n == 0) return;
    mora_sb_reserve(sb, n);
    memcpy(sb->buf + sb->len, s, n);
    sb->len += n;
    sb->buf[sb->len] = '\0';
}

static void mora_sb_push_str(MoraStrBuf *sb, const char *s) {
    if (!s) return;
    mora_sb_push_bytes(sb, s, strlen(s));
}

static void mora_sb_push_quoted_str(MoraStrBuf *sb, const char *s) {
    mora_sb_push_bytes(sb, "\"", 1);
    if (s) {
        for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
            unsigned char c = *p;
            if (c == '"') mora_sb_push_bytes(sb, "\\\"", 2);
            else if (c == '\\') mora_sb_push_bytes(sb, "\\\\", 2);
            else if (c == '\n') mora_sb_push_bytes(sb, "\\n", 2);
            else if (c == '\r') mora_sb_push_bytes(sb, "\\r", 2);
            else if (c == '\t') mora_sb_push_bytes(sb, "\\t", 2);
            else if (c < 0x20u) {
                char esc[12];
                int n = snprintf(esc, sizeof(esc), "\\u{%x}", (unsigned)c);
                mora_sb_push_bytes(sb, esc, (size_t)n);
            } else {
                char ch = (char)c;
                mora_sb_push_bytes(sb, &ch, 1);
            }
        }
    }
    mora_sb_push_bytes(sb, "\"", 1);
}

static const char *mora_sb_finish(MoraArena *a, MoraStrBuf *sb) {
    char *out = (char *)mora_arena_alloc(a, sb->len + 1u);
    if (sb->len > 0) memcpy(out, sb->buf, sb->len);
    out[sb->len] = '\0';
    free(sb->buf);
    sb->buf = NULL;
    sb->len = 0;
    sb->cap = 0;
    return out;
}

static int64_t mora_str_char_len(const char *s) {
    if (!s) return 0;
    int64_t count = 0;
    const unsigned char *u = (const unsigned char *)s;
    while (*u) {
        if ((*u & 0xC0u) != 0x80u) count++;
        u++;
    }
    return count;
}

static bool mora_str_contains(const char *t, const char *pat) {
    return strstr(t ? t : "", pat ? pat : "") != NULL;
}

static bool mora_str_starts_with(const char *t, const char *pref) {
    const char *ts = t ? t : "";
    const char *ps = pref ? pref : "";
    return strncmp(ts, ps, strlen(ps)) == 0;
}

static bool mora_str_ends_with(const char *t, const char *suf) {
    const char *ts = t ? t : "";
    const char *ss = suf ? suf : "";
    size_t lt = strlen(ts), ls = strlen(ss);
    return lt >= ls && memcmp(ts + (lt - ls), ss, ls) == 0;
}

static const char *mora_str_lower(MoraArena *a, const char *t) {
    const char *ts = t ? t : "";
    size_t n = strlen(ts);
    char *buf = (char *)mora_arena_alloc(a, n + 1u);
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)ts[i];
        buf[i] = (c >= 'A' && c <= 'Z') ? (char)(c + 32u) : (char)c;
    }
    buf[n] = '\0';
    return buf;
}

static const char *mora_str_upper(MoraArena *a, const char *t) {
    const char *ts = t ? t : "";
    size_t n = strlen(ts);
    char *buf = (char *)mora_arena_alloc(a, n + 1u);
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)ts[i];
        buf[i] = (c >= 'a' && c <= 'z') ? (char)(c - 32u) : (char)c;
    }
    buf[n] = '\0';
    return buf;
}

static bool mora_is_ws(unsigned char c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\v' || c == '\f';
}

static const char *mora_str_trim(MoraArena *a, const char *t) {
    const char *ts = t ? t : "";
    size_t n = strlen(ts);
    size_t st = 0;
    while (st < n && mora_is_ws((unsigned char)ts[st])) st++;
    size_t en = n;
    while (en > st && mora_is_ws((unsigned char)ts[en - 1])) en--;
    size_t len = en - st;
    char *buf = (char *)mora_arena_alloc(a, len + 1u);
    if (len > 0) memcpy(buf, ts + st, len);
    buf[len] = '\0';
    return buf;
}

static const char *mora_str_replace(MoraArena *a, const char *t, const char *from, const char *to) {
    const char *ts = t ? t : "";
    const char *fs = from ? from : "";
    const char *tos = to ? to : "";
    size_t lf = strlen(fs), lt_to = strlen(tos);
    MoraStrBuf sb;
    mora_sb_init(&sb);
    if (lf == 0) {
        mora_sb_push_bytes(&sb, tos, lt_to);
        const unsigned char *u = (const unsigned char *)ts;
        size_t n = strlen(ts), i = 0;
        while (i < n) {
            size_t step = 1;
            if ((u[i] & 0xE0u) == 0xC0u && i + 1 < n) step = 2;
            else if ((u[i] & 0xF0u) == 0xE0u && i + 2 < n) step = 3;
            else if ((u[i] & 0xF8u) == 0xF0u && i + 3 < n) step = 4;
            mora_sb_push_bytes(&sb, ts + i, step);
            mora_sb_push_bytes(&sb, tos, lt_to);
            i += step;
        }
        return mora_sb_finish(a, &sb);
    }
    const char *p = ts;
    for (;;) {
        const char *hit = strstr(p, fs);
        if (!hit) {
            mora_sb_push_str(&sb, p);
            break;
        }
        mora_sb_push_bytes(&sb, p, (size_t)(hit - p));
        mora_sb_push_bytes(&sb, tos, lt_to);
        p = hit + lf;
    }
    return mora_sb_finish(a, &sb);
}

static const char *mora_str_slice(MoraArena *a, const char *t, int64_t start, int64_t end) {
    if (start < 0 || end < start) {
        fprintf(stderr, "error[E0401]: rentang str.slice tidak valid: start=%lld, end=%lld\n", (long long)start, (long long)end);
        exit(1);
    }
    const char *ts = t ? t : "";
    const unsigned char *u = (const unsigned char *)ts;
    size_t byte_len = strlen(ts);
    size_t byte_st = byte_len, byte_en = byte_len;
    int64_t ch_idx = 0;
    size_t i = 0;
    while (i <= byte_len) {
        if (ch_idx == start && byte_st == byte_len) byte_st = i;
        if (ch_idx == end) { byte_en = i; break; }
        if (i == byte_len) break;
        size_t step = 1;
        if ((u[i] & 0xE0u) == 0xC0u && i + 1 < byte_len) step = 2;
        else if ((u[i] & 0xF0u) == 0xE0u && i + 2 < byte_len) step = 3;
        else if ((u[i] & 0xF8u) == 0xF0u && i + 3 < byte_len) step = 4;
        ch_idx++;
        i += step;
    }
    if (byte_st > byte_len) byte_st = byte_len;
    if (byte_en < byte_st) byte_en = byte_st;
    size_t out_n = byte_en - byte_st;
    char *buf = (char *)mora_arena_alloc(a, out_n + 1u);
    if (out_n > 0) memcpy(buf, ts + byte_st, out_n);
    buf[out_n] = '\0';
    return buf;
}

static MoraList mora_str_split(MoraArena *a, const char *t, const char *sep) {
    const char *ts = t ? t : "";
    const char *ss = sep ? sep : "";
    size_t lsep = strlen(ss);
    MoraList out = mora_list_new(sizeof(const char *), 0);
    if (lsep == 0) {
        const unsigned char *u = (const unsigned char *)ts;
        size_t n = strlen(ts), i = 0;
        while (i < n) {
            size_t step = 1;
            if ((u[i] & 0xE0u) == 0xC0u && i + 1 < n) step = 2;
            else if ((u[i] & 0xF0u) == 0xE0u && i + 2 < n) step = 3;
            else if ((u[i] & 0xF8u) == 0xF0u && i + 3 < n) step = 4;
            char *ch = (char *)mora_arena_alloc(a, step + 1u);
            memcpy(ch, ts + i, step);
            ch[step] = '\0';
            mora_list_push_raw(&out, &ch, sizeof(const char *), NULL);
            i += step;
        }
        return out;
    }
    const char *p = ts;
    for (;;) {
        const char *hit = strstr(p, ss);
        size_t seg_len = hit ? (size_t)(hit - p) : strlen(p);
        char *seg = (char *)mora_arena_alloc(a, seg_len + 1u);
        if (seg_len > 0) memcpy(seg, p, seg_len);
        seg[seg_len] = '\0';
        mora_list_push_raw(&out, &seg, sizeof(const char *), NULL);
        if (!hit) break;
        p = hit + lsep;
    }
    return out;
}

static const char *mora_str_join(MoraArena *a, MoraList items, const char *sep) {
    const char *ss = sep ? sep : "";
    MoraStrBuf sb;
    mora_sb_init(&sb);
    size_t n = items.buf ? items.buf->len : 0;
    const char **arr = items.buf ? (const char **)items.buf->data : NULL;
    for (size_t i = 0; i < n; i++) {
        if (i > 0) mora_sb_push_str(&sb, ss);
        mora_sb_push_str(&sb, arr[i]);
    }
    return mora_sb_finish(a, &sb);
}

static int64_t mora_str_byte_at(const char *t, int64_t idx) {
    const char *ts = t ? t : "";
    size_t n = strlen(ts);
    if (idx < 0 || (size_t)idx >= n) {
        fprintf(stderr, "error[E0401]: indeks byte %lld di luar batas untuk panjang byte %zu\n", (long long)idx, n);
        exit(1);
    }
    return (int64_t)(unsigned char)ts[idx];
}

static const char *mora_str_from_byte(MoraArena *a, int64_t b) {
    if (b < 0 || b > 127) {
        fprintf(stderr, "error[E0401]: argumen str.from_byte %lld harus byte UTF-8 tunggal 0..=127\n", (long long)b);
        exit(1);
    }
    char *buf = (char *)mora_arena_alloc(a, 2u);
    buf[0] = (char)b;
    buf[1] = '\0';
    return buf;
}

static int64_t mora_str_to_i64(const char *s) {
    const char *ts = s ? s : "";
    while (*ts && mora_is_ws((unsigned char)*ts)) ts++;
    if (*ts == '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke i64\n", s ? s : "");
        exit(1);
    }
    char *end = NULL;
    long long val = strtoll(ts, &end, 10);
    while (end && *end && mora_is_ws((unsigned char)*end)) end++;
    if (!end || *end != '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke i64\n", s ? s : "");
        exit(1);
    }
    return (int64_t)val;
}

static float mora_str_to_f32(const char *s) {
    const char *ts = s ? s : "";
    while (*ts && mora_is_ws((unsigned char)*ts)) ts++;
    if (*ts == '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke f32\n", s ? s : "");
        exit(1);
    }
    char *end = NULL;
    float val = strtof(ts, &end);
    while (end && *end && mora_is_ws((unsigned char)*end)) end++;
    if (!end || *end != '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke f32\n", s ? s : "");
        exit(1);
    }
    return val;
}
"#;

const C99_OS_RUNTIME: &str = r#"
#include <errno.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>

typedef struct {
    int64_t status;
    const char *f_stdout;
    const char *f_stderr;
} MoraProcResult;

static int g_mora_argc = 0;
static char **g_mora_argv = NULL;

static MoraList mora_os_args(void) {
    int n = g_mora_argc > 1 ? (g_mora_argc - 1) : 0;
    MoraList out = mora_list_new(sizeof(const char *), (size_t)n);
    if (n > 0) {
        const char **arr = (const char **)out.buf->data;
        for (int i = 0; i < n; i++) {
            arr[i] = g_mora_argv[i + 1];
        }
    }
    return out;
}

static void mora_os_exit(int64_t code) {
    fflush(stdout);
    fflush(stderr);
    exit((int)code);
}

static const char *mora_io_read_line(MoraArena *a) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    int c = 0;
    while ((c = fgetc(stdin)) != EOF) {
        if (c == '\n') break;
        char ch = (char)c;
        mora_sb_push_bytes(&sb, &ch, 1);
    }
    if (ferror(stdin)) {
        free(sb.buf);
        fprintf(stderr, "error[E0401]: gagal membaca stdin io.read_line: %s\n", strerror(errno));
        exit(1);
    }
    while (sb.len > 0 && (sb.buf[sb.len - 1] == '\n' || sb.buf[sb.len - 1] == '\r')) {
        sb.len--;
    }
    sb.buf[sb.len] = '\0';
    return mora_sb_finish(a, &sb);
}

static bool mora_mkdir_p(const char *path) {
    if (!path || !*path) {
        errno = ENOENT;
        return false;
    }
    size_t len = strlen(path);
    char *tmp = (char *)malloc(len + 1u);
    if (!tmp) { fprintf(stderr, "mora native OOM (mkdir)\n"); exit(1); }
    memcpy(tmp, path, len + 1u);
    if (len > 1 && tmp[len - 1] == '/') tmp[len - 1] = '\0';
    for (char *p = tmp + 1; *p; p++) {
        if (*p == '/') {
            *p = '\0';
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) {
                int saved = errno;
                free(tmp);
                errno = saved;
                return false;
            }
            *p = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) {
        int saved = errno;
        free(tmp);
        errno = saved;
        return false;
    }
    struct stat st;
    if (stat(tmp, &st) != 0 || !S_ISDIR(st.st_mode)) {
        free(tmp);
        errno = EEXIST;
        return false;
    }
    free(tmp);
    return true;
}

static const char *mora_fs_read(MoraArena *a, const char *path) {
    const char *p = path ? path : "";
    struct stat st;
    if (stat(p, &st) == 0 && S_ISDIR(st.st_mode)) {
        fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(EISDIR));
        exit(1);
    }
    FILE *fp = fopen(p, "rb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    MoraStrBuf sb;
    mora_sb_init(&sb);
    char buf[4096];
    for (;;) {
        size_t n = fread(buf, 1, sizeof(buf), fp);
        if (n > 0) mora_sb_push_bytes(&sb, buf, n);
        if (n < sizeof(buf)) {
            if (ferror(fp)) {
                int saved = errno;
                fclose(fp);
                free(sb.buf);
                fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(saved));
                exit(1);
            }
            break;
        }
    }
    fclose(fp);
    return mora_sb_finish(a, &sb);
}

static void mora_fs_write(const char *path, const char *content) {
    const char *p = path ? path : "";
    const char *c = content ? content : "";
    const char *slash = strrchr(p, '/');
    if (slash && slash > p) {
        size_t plen = (size_t)(slash - p);
        char *parent = (char *)malloc(plen + 1u);
        if (!parent) { fprintf(stderr, "mora native OOM (fs.write parent)\n"); exit(1); }
        memcpy(parent, p, plen);
        parent[plen] = '\0';
        if (strcmp(parent, ".") != 0 && !mora_mkdir_p(parent)) {
            int saved = errno;
            fprintf(stderr, "error[E0401]: gagal membuat direktori '%s': %s\n", parent, strerror(saved));
            free(parent);
            exit(1);
        }
        free(parent);
    }
    FILE *fp = fopen(p, "wb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal menulis file '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    size_t n = strlen(c);
    if (n > 0 && fwrite(c, 1, n, fp) != n) {
        int saved = errno;
        fclose(fp);
        fprintf(stderr, "error[E0401]: gagal menulis file '%s': %s\n", p, strerror(saved));
        exit(1);
    }
    if (fclose(fp) != 0) {
        fprintf(stderr, "error[E0401]: gagal menulis file '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static bool mora_fs_exists(const char *path) {
    struct stat st;
    return path && stat(path, &st) == 0;
}

static bool mora_fs_is_dir(const char *path) {
    struct stat st;
    return path && stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

static void mora_fs_mkdir(const char *path) {
    const char *p = path ? path : "";
    if (!mora_mkdir_p(p)) {
        fprintf(stderr, "error[E0401]: gagal membuat direktori '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static int mora_cstr_cmp(const void *a, const void *b) {
    const char *sa = *(const char *const *)a;
    const char *sb = *(const char *const *)b;
    return strcmp(sa ? sa : "", sb ? sb : "");
}

static MoraList mora_fs_list_dir(MoraArena *a, const char *path) {
    const char *p = path ? path : "";
    DIR *dir = opendir(p);
    if (!dir) {
        fprintf(stderr, "error[E0401]: gagal membaca direktori '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    MoraList out = mora_list_new(sizeof(const char *), 0);
    struct dirent *ent = NULL;
    while ((ent = readdir(dir)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        size_t nl = strlen(ent->d_name);
        char *copy = (char *)mora_arena_alloc(a, nl + 1u);
        memcpy(copy, ent->d_name, nl + 1u);
        mora_list_push_raw(&out, &copy, sizeof(const char *), NULL);
    }
    closedir(dir);
    if (out.buf && out.buf->len > 1) {
        qsort(out.buf->data, out.buf->len, sizeof(const char *), mora_cstr_cmp);
    }
    return out;
}

static void mora_fs_remove(const char *path) {
    const char *p = path ? path : "";
    struct stat st;
    if (lstat(p, &st) != 0) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    if (!S_ISDIR(st.st_mode)) {
        if (unlink(p) != 0) {
            fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
            exit(1);
        }
        return;
    }
    DIR *dir = opendir(p);
    if (!dir) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    size_t plen = strlen(p);
    bool need_slash = plen == 0 || p[plen - 1] != '/';
    struct dirent *ent = NULL;
    while ((ent = readdir(dir)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        size_t nlen = strlen(ent->d_name);
        char *child = (char *)malloc(plen + (need_slash ? 1u : 0u) + nlen + 1u);
        if (!child) { fprintf(stderr, "mora native OOM (fs.remove)\n"); exit(1); }
        sprintf(child, need_slash ? "%s/%s" : "%s%s", p, ent->d_name);
        mora_fs_remove(child);
        free(child);
    }
    closedir(dir);
    if (rmdir(p) != 0) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static MoraProcResult mora_proc_run(MoraArena *a, const char *cmd, MoraList args, bool has_env, MoraMap env_map) {
    const char *c = cmd ? cmd : "";
    size_t argc = args.buf ? args.buf->len : 0;
    const char **arg_items = args.buf ? (const char **)args.buf->data : NULL;
    char **c_argv = (char **)malloc((argc + 2u) * sizeof(char *));
    if (!c_argv) { fprintf(stderr, "mora native OOM (proc argv)\n"); exit(1); }
    c_argv[0] = (char *)c;
    for (size_t i = 0; i < argc; i++) {
        c_argv[i + 1] = (char *)(arg_items[i] ? arg_items[i] : "");
    }
    c_argv[argc + 1] = NULL;

    int out_pipe[2] = {-1, -1};
    int err_pipe[2] = {-1, -1};
    int exec_pipe[2] = {-1, -1};
    if (pipe(out_pipe) != 0 || pipe(err_pipe) != 0 || pipe(exec_pipe) != 0) {
        int saved = errno;
        if (out_pipe[0] >= 0) { close(out_pipe[0]); close(out_pipe[1]); }
        if (err_pipe[0] >= 0) { close(err_pipe[0]); close(err_pipe[1]); }
        if (exec_pipe[0] >= 0) { close(exec_pipe[0]); close(exec_pipe[1]); }
        free(c_argv);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': %s\n", c, strerror(saved));
        exit(1);
    }
    fcntl(exec_pipe[1], F_SETFD, FD_CLOEXEC);

    fflush(stdout);
    fflush(stderr);
    pid_t pid = fork();
    if (pid < 0) {
        int saved = errno;
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        close(exec_pipe[0]); close(exec_pipe[1]);
        free(c_argv);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': %s\n", c, strerror(saved));
        exit(1);
    }
    if (pid == 0) {
        close(out_pipe[0]);
        close(err_pipe[0]);
        close(exec_pipe[0]);
        dup2(out_pipe[1], STDOUT_FILENO);
        dup2(err_pipe[1], STDERR_FILENO);
        close(out_pipe[1]);
        close(err_pipe[1]);
        if (has_env && env_map.buf) {
            const char **ks = (const char **)env_map.buf->keys;
            const char **vs = (const char **)env_map.buf->vals;
            for (size_t i = 0; i < env_map.buf->len; i++) {
                setenv(ks[i] ? ks[i] : "", vs[i] ? vs[i] : "", 1);
            }
        }
        execvp(c, c_argv);
        int e = errno;
        ssize_t wr = write(exec_pipe[1], &e, sizeof(e));
        (void)wr;
        close(exec_pipe[1]);
        _exit(127);
    }

    close(out_pipe[1]);
    close(err_pipe[1]);
    close(exec_pipe[1]);

    MoraStrBuf out_sb;
    MoraStrBuf err_sb;
    mora_sb_init(&out_sb);
    mora_sb_init(&err_sb);
    struct pollfd pfds[2];
    pfds[0].fd = out_pipe[0];
    pfds[0].events = POLLIN;
    pfds[0].revents = 0;
    pfds[1].fd = err_pipe[0];
    pfds[1].events = POLLIN;
    pfds[1].revents = 0;
    int open_cnt = 2;
    char buf[4096];
    while (open_cnt > 0) {
        int pr = poll(pfds, 2, -1);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        for (int i = 0; i < 2; i++) {
            if (pfds[i].fd < 0) continue;
            if (pfds[i].revents & (POLLIN | POLLHUP | POLLERR | POLLNVAL)) {
                ssize_t n = read(pfds[i].fd, buf, sizeof(buf));
                if (n > 0) {
                    mora_sb_push_bytes(i == 0 ? &out_sb : &err_sb, buf, (size_t)n);
                } else if (n == 0 || (errno != EINTR)) {
                    close(pfds[i].fd);
                    pfds[i].fd = -1;
                    open_cnt--;
                }
            }
        }
    }
    if (pfds[0].fd >= 0) close(pfds[0].fd);
    if (pfds[1].fd >= 0) close(pfds[1].fd);

    int exec_err = 0;
    ssize_t er = 0;
    for (;;) {
        er = read(exec_pipe[0], &exec_err, sizeof(exec_err));
        if (er < 0 && errno == EINTR) continue;
        break;
    }
    close(exec_pipe[0]);

    int st = 0;
    while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
    free(c_argv);

    if (er == (ssize_t)sizeof(exec_err)) {
        free(out_sb.buf);
        free(err_sb.buf);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': %s\n", c, strerror(exec_err));
        exit(1);
    }

    MoraProcResult res;
    res.status = WIFEXITED(st) ? (int64_t)WEXITSTATUS(st) : -1;
    res.f_stdout = mora_sb_finish(a, &out_sb);
    res.f_stderr = mora_sb_finish(a, &err_sb);
    return res;
}
"#;

fn c_type_mode(ty: &IrType, uses_autograd: bool) -> String {
    match ty {
        IrType::I64 => "int64_t".to_string(),
        IrType::F32 => if uses_autograd { "MoraAgFloat" } else { "float" }.to_string(),
        IrType::Bool => "bool".to_string(),
        IrType::Str => "const char *".to_string(),
        IrType::Void => "void".to_string(),
        IrType::Tensor { .. } => {
            if uses_autograd { "MoraAgTensor" } else { "MoraTensor" }.to_string()
        }
        IrType::ShapeList => "MoraShape".to_string(),
        IrType::List(_) => "MoraList".to_string(),
        IrType::Map(_, _) => "MoraMap".to_string(),
        IrType::Schema(name) => format!("MoraSchema_{}", name),
        IrType::ProcResult => "MoraProcResult".to_string(),
    }
}

fn c_type(ty: &IrType) -> String {
    c_type_mode(ty, false)
}

fn c_zero_init_mode(ty: &IrType, uses_autograd: bool) -> &'static str {
    match ty {
        IrType::I64 => "0",
        IrType::F32 => if uses_autograd { "{0.0f, -1, 0u}" } else { "0.0f" },
        IrType::Bool => "false",
        IrType::Str => "\"\"",
        IrType::Void => "",
        IrType::Tensor { .. } => if uses_autograd { "{{{0}}, -1, 0u}" } else { "{0}" },
        IrType::ShapeList | IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_) => "{0}",
        IrType::ProcResult => "{0, \"\", \"\"}",
    }
}

fn escape_c_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn collect_reg_types(func: &IrFn) -> Vec<IrType> {
    let mut types = vec![IrType::I64; func.num_regs];
    for instr in &func.instrs {
        match instr {
            IrInstr::PromoteTensor { dst, .. } => types[dst.0] = IrType::Tensor { rank: 1 },
            IrInstr::PromoteStr { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::ConstInt { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::ConstFloat { dst, .. } => types[dst.0] = IrType::F32,
            IrInstr::ConstBool { dst, .. } => types[dst.0] = IrType::Bool,
            IrInstr::ConstStr { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::LoadVar { dst, ty, .. } => types[dst.0] = ty.clone(),
            IrInstr::Unary { dst, ty, .. } => types[dst.0] = ty.clone(),
            IrInstr::Binary { dst, out_ty, .. } => types[dst.0] = out_ty.clone(),
            IrInstr::TensorZeros { dst, dims, .. }
            | IrInstr::TensorOnes { dst, dims, .. }
            | IrInstr::TensorRand { dst, dims, .. } => {
                types[dst.0] = IrType::Tensor { rank: dims.len() };
            }
            IrInstr::TensorConst { dst, shape, .. } => {
                types[dst.0] = IrType::Tensor { rank: shape.len() };
            }
            IrInstr::TensorTranspose { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 2 };
            }
            IrInstr::TensorRelu { dst, src, .. }
            | IrInstr::TensorExp { dst, src, .. }
            | IrInstr::TensorLog { dst, src, .. }
            | IrInstr::TensorSigmoid { dst, src, .. }
            | IrInstr::TensorSilu { dst, src, .. }
            | IrInstr::TensorTanh { dst, src, .. }
            | IrInstr::TensorSoftmax { dst, src, .. }
            | IrInstr::AutogradTrack { dst, src, .. }
            | IrInstr::AutogradDetach { dst, src, .. }
            | IrInstr::AutogradGrad { dst, src, .. } => {
                types[dst.0] = types[src.0].clone();
            }
            IrInstr::GpuMatmulFused { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 2 };
            }
            IrInstr::TensorRmsNorm { dst, x, .. }
            | IrInstr::TensorRope { dst, x, .. } => {
                types[dst.0] = types[x.0].clone();
            }
            IrInstr::TensorEmbed { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 1 };
            }
            IrInstr::TensorCacheWrite { dst, cache, .. } => {
                types[dst.0] = types[cache.0].clone();
            }
            IrInstr::TensorKvAttention { dst, q, .. } => {
                types[dst.0] = types[q.0].clone();
            }
            IrInstr::TensorCausalAttention { dst, .. } => {
                types[dst.0] = IrType::Tensor { rank: 2 };
            }
            IrInstr::TensorArgmax { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::TensorSum { dst, .. }
            | IrInstr::TensorMean { dst, .. }
            | IrInstr::TensorMseLoss { dst, .. }
            | IrInstr::TensorCrossEntropy { dst, .. } => types[dst.0] = IrType::F32,
            IrInstr::TensorShape { dst, .. } => types[dst.0] = IrType::ShapeList,
            IrInstr::ShapeLen { dst, .. }
            | IrInstr::ShapeIndex { dst, .. }
            | IrInstr::StrLen { dst, .. }
            | IrInstr::CastInt { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::EnvGet { dst, .. }
            | IrInstr::EnvGetOr { dst, .. }
            | IrInstr::GgufMeta { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::GgufLoad { dst, .. } => types[dst.0] = IrType::Tensor { rank: 1 },
            IrInstr::CastFloat { dst, .. } => types[dst.0] = IrType::F32,
            IrInstr::ToStr { dst, .. } => types[dst.0] = IrType::Str,
            IrInstr::StructInit { dst, schema, .. } => {
                types[dst.0] = IrType::Schema(schema.clone());
            }
            IrInstr::FieldGet { dst, ty, .. } => types[dst.0] = ty.clone(),
            IrInstr::ListNew { dst, elem_ty, .. } | IrInstr::ListAppend { dst, elem_ty, .. } => {
                types[dst.0] = IrType::List(Box::new(elem_ty.clone()));
            }
            IrInstr::ListLen { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::ListGet { dst, elem_ty, .. } => types[dst.0] = elem_ty.clone(),
            IrInstr::ShapeToList { dst, .. } => {
                types[dst.0] = IrType::List(Box::new(IrType::I64));
            }
            IrInstr::StrOp { dst, out_ty, .. } | IrInstr::FsOp { dst, out_ty, .. } => {
                types[dst.0] = out_ty.clone();
            }
            IrInstr::MapNew {
                dst,
                key_ty,
                val_ty,
                ..
            } => {
                types[dst.0] = IrType::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
            }
            IrInstr::MapLen { dst, .. } => types[dst.0] = IrType::I64,
            IrInstr::MapGet { dst, val_ty, .. } | IrInstr::MapGetOr { dst, val_ty, .. } => {
                types[dst.0] = val_ty.clone();
            }
            IrInstr::MapHas { dst, .. } | IrInstr::MapRemove { dst, .. } => {
                types[dst.0] = IrType::Bool;
            }
            IrInstr::MapKeys { dst, key_ty, .. } => {
                types[dst.0] = IrType::List(Box::new(key_ty.clone()));
            }
            IrInstr::MapValues { dst, val_ty, .. } => {
                types[dst.0] = IrType::List(Box::new(val_ty.clone()));
            }
            IrInstr::OsArgs { dst } => {
                types[dst.0] = IrType::List(Box::new(IrType::Str));
            }
            IrInstr::ProcRun { dst, .. } => {
                types[dst.0] = IrType::ProcResult;
            }
            IrInstr::IoReadLine { dst, .. } => {
                types[dst.0] = IrType::Str;
            }
            IrInstr::Call { dst, ret_ty, .. } | IrInstr::ExternCall { dst, ret_ty, .. } => {
                if *ret_ty != IrType::Void {
                    types[dst.0] = ret_ty.clone();
                }
            }
            _ => {}
        }
    }
    types
}

#[derive(Debug, Clone, Default)]
pub struct NativeBuildOptions {
    pub emit_c_only: bool,
    pub shared: bool,
    pub portable: bool,
    pub emit_header: Option<PathBuf>,
    pub links: Vec<String>,
    pub gpu: GpuTarget,
    pub emit_gpu: Option<PathBuf>,
}

fn is_c_abi_type(ty: &IrType, allow_void: bool) -> bool {
    match ty {
        IrType::I64 | IrType::F32 | IrType::Bool | IrType::Str | IrType::Tensor { .. } => true,
        IrType::Void => allow_void,
        _ => false,
    }
}

fn ir_type_mangle(ty: &IrType) -> String {
    match ty {
        IrType::I64 => "i64".to_string(),
        IrType::F32 => "f32".to_string(),
        IrType::Bool => "bool".to_string(),
        IrType::Str => "str".to_string(),
        IrType::Void => "void".to_string(),
        IrType::Tensor { rank } => format!("t{}", rank),
        IrType::ShapeList => "shape".to_string(),
        IrType::List(inner) => format!("L_{}_E", ir_type_mangle(inner)),
        IrType::Map(k, v) => format!("M_{}_V_{}_E", ir_type_mangle(k), ir_type_mangle(v)),
        IrType::Schema(name) => format!("S{}_{}", name.len(), name),
        IrType::ProcResult => "proc_result".to_string(),
    }
}

fn map_key_kind_c(ty: &IrType) -> &'static str {
    match ty {
        IrType::I64 => "MORA_KEY_I64",
        IrType::Bool => "MORA_KEY_BOOL",
        _ => "MORA_KEY_STR",
    }
}

fn type_contains_cow_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    visiting: &mut HashSet<String>,
) -> bool {
    match ty {
        IrType::List(_) | IrType::Map(_, _) => true,
        IrType::Schema(name) => {
            if !visiting.insert(name.clone()) {
                return false;
            }
            let found = schema_map.get(name).map_or(false, |s| {
                s.fields
                    .iter()
                    .any(|(_, ft)| type_contains_cow_rec(ft, schema_map, visiting))
            });
            visiting.remove(name);
            found
        }
        _ => false,
    }
}

fn type_contains_cow(ty: &IrType, schema_map: &BTreeMap<String, &IrSchema>) -> bool {
    let mut visiting = HashSet::new();
    type_contains_cow_rec(ty, schema_map, &mut visiting)
}

fn ir_type_uses_proc_result(ty: &IrType) -> bool {
    match ty {
        IrType::ProcResult => true,
        IrType::List(inner) => ir_type_uses_proc_result(inner),
        IrType::Map(k, v) => ir_type_uses_proc_result(k) || ir_type_uses_proc_result(v),
        _ => false,
    }
}

fn program_uses_os(program: &IrProgram) -> bool {
    for s in &program.schemas {
        for (_, ft) in &s.fields {
            if ir_type_uses_proc_result(ft) {
                return true;
            }
        }
    }
    for func in &program.functions {
        if ir_type_uses_proc_result(&func.ret_ty)
            || func.params.iter().any(|(_, t)| ir_type_uses_proc_result(t))
            || func.locals.iter().any(|v| ir_type_uses_proc_result(&v.ty))
        {
            return true;
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::FsOp { .. }
                | IrInstr::OsArgs { .. }
                | IrInstr::OsExit { .. }
                | IrInstr::ProcRun { .. }
                | IrInstr::Eprint { .. }
                | IrInstr::IoReadLine { .. } => return true,
                IrInstr::FieldGet { schema, .. } if schema == "ProcResult" => return true,
                _ => {}
            }
        }
    }
    false
}

fn program_uses_sys(program: &IrProgram) -> bool {
    if program_uses_os(program) {
        return true;
    }
    for s in &program.schemas {
        for (_, ft) in &s.fields {
            if matches!(ft, IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_)) {
                return true;
            }
        }
    }
    for func in &program.functions {
        if matches!(func.ret_ty, IrType::List(_) | IrType::Map(_, _))
            || func
                .params
                .iter()
                .any(|(_, t)| matches!(t, IrType::List(_) | IrType::Map(_, _)))
            || func
                .locals
                .iter()
                .any(|v| matches!(v.ty, IrType::List(_) | IrType::Map(_, _)))
        {
            return true;
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::ListNew { .. }
                | IrInstr::ListLen { .. }
                | IrInstr::ListGet { .. }
                | IrInstr::ListSet { .. }
                | IrInstr::ListPush { .. }
                | IrInstr::ListAppend { .. }
                | IrInstr::ShapeToList { .. }
                | IrInstr::StrOp { .. }
                | IrInstr::StrLen { .. }
                | IrInstr::MapNew { .. }
                | IrInstr::MapLen { .. }
                | IrInstr::MapGet { .. }
                | IrInstr::MapGetOr { .. }
                | IrInstr::MapHas { .. }
                | IrInstr::MapSet { .. }
                | IrInstr::MapRemove { .. }
                | IrInstr::MapKeys { .. }
                | IrInstr::MapValues { .. } => return true,
                IrInstr::FieldSet { path, .. }
                    if path
                        .iter()
                        .any(|s| matches!(s, IrLValueStep::Index { .. } | IrLValueStep::MapIndex { .. })) =>
                {
                    return true;
                }
                IrInstr::Binary { lhs_ty, .. }
                    if matches!(lhs_ty, IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_)) =>
                {
                    return true;
                }
                IrInstr::Print { ty, .. }
                    if matches!(ty, IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_)) =>
                {
                    return true;
                }
                IrInstr::ToStr { src_ty, .. }
                    if matches!(src_ty, IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_)) =>
                {
                    return true;
                }
                IrInstr::CastInt { src_ty, .. } | IrInstr::CastFloat { src_ty, .. }
                    if *src_ty == IrType::Str =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

fn collect_schema_deps_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    visiting: &mut HashSet<String>,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    match ty {
        IrType::List(inner) => collect_schema_deps_rec(inner, schema_map, visiting, visited, out),
        IrType::Map(k, v) => {
            collect_schema_deps_rec(k, schema_map, visiting, visited, out);
            collect_schema_deps_rec(v, schema_map, visiting, visited, out);
        }
        IrType::Schema(name) => {
            if visited.contains(name) || !visiting.insert(name.clone()) {
                return;
            }
            if let Some(s) = schema_map.get(name) {
                for (_, ft) in &s.fields {
                    collect_schema_deps_rec(ft, schema_map, visiting, visited, out);
                }
            }
            visiting.remove(name);
            if visited.insert(name.clone()) {
                out.push(name.clone());
            }
        }
        _ => {}
    }
}

fn topo_sort_schemas<'a>(schemas: &'a [IrSchema]) -> Vec<&'a IrSchema> {
    let mut schema_map = BTreeMap::new();
    for s in schemas {
        schema_map.insert(s.name.clone(), s);
    }
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    let mut names = Vec::new();
    for s in schemas {
        collect_schema_deps_rec(
            &IrType::Schema(s.name.clone()),
            &schema_map,
            &mut visiting,
            &mut visited,
            &mut names,
        );
    }
    names
        .into_iter()
        .filter_map(|n| schema_map.get(&n).copied())
        .collect()
}

fn collect_ir_type_rec(
    ty: &IrType,
    schema_map: &BTreeMap<String, &IrSchema>,
    seen: &mut HashSet<String>,
    visiting: &mut HashSet<String>,
    out: &mut Vec<IrType>,
) {
    if *ty == IrType::Void {
        return;
    }
    let m = ir_type_mangle(ty);
    if seen.contains(&m) || !visiting.insert(m.clone()) {
        return;
    }
    match ty {
        IrType::List(inner) => {
            collect_ir_type_rec(inner, schema_map, seen, visiting, out);
        }
        IrType::Map(k, v) => {
            collect_ir_type_rec(k, schema_map, seen, visiting, out);
            collect_ir_type_rec(v, schema_map, seen, visiting, out);
        }
        IrType::Schema(name) => {
            if let Some(s) = schema_map.get(name) {
                for (_, ft) in &s.fields {
                    collect_ir_type_rec(ft, schema_map, seen, visiting, out);
                }
            }
        }
        _ => {}
    }
    visiting.remove(&m);
    if seen.insert(m) {
        out.push(ty.clone());
    }
}

fn emit_sys_type_helpers(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
    uses_autograd: bool,
) {
    let mut seen = HashSet::new();
    let mut visiting = HashSet::new();
    let mut order = Vec::new();

    for s in &program.schemas {
        collect_ir_type_rec(
            &IrType::Schema(s.name.clone()),
            schema_map,
            &mut seen,
            &mut visiting,
            &mut order,
        );
    }
    for func in &program.functions {
        collect_ir_type_rec(&func.ret_ty, schema_map, &mut seen, &mut visiting, &mut order);
        for (_, pty) in &func.params {
            collect_ir_type_rec(pty, schema_map, &mut seen, &mut visiting, &mut order);
        }
        for v in &func.locals {
            collect_ir_type_rec(&v.ty, schema_map, &mut seen, &mut visiting, &mut order);
        }
        for instr in &func.instrs {
            match instr {
                IrInstr::ListNew { elem_ty, .. }
                | IrInstr::ListGet { elem_ty, .. }
                | IrInstr::ListSet { elem_ty, .. }
                | IrInstr::ListPush { elem_ty, .. }
                | IrInstr::ListAppend { elem_ty, .. } => {
                    let list_ty = IrType::List(Box::new(elem_ty.clone()));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapNew { key_ty, val_ty, .. }
                | IrInstr::MapGet { key_ty, val_ty, .. }
                | IrInstr::MapGetOr { key_ty, val_ty, .. }
                | IrInstr::MapSet { key_ty, val_ty, .. }
                | IrInstr::MapRemove { key_ty, val_ty, .. } => {
                    let map_ty = IrType::Map(Box::new(key_ty.clone()), Box::new(val_ty.clone()));
                    collect_ir_type_rec(&map_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapHas { key_ty, .. } => {
                    collect_ir_type_rec(key_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapKeys { key_ty, .. } => {
                    let list_ty = IrType::List(Box::new(key_ty.clone()));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::MapValues { val_ty, .. } => {
                    let list_ty = IrType::List(Box::new(val_ty.clone()));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::ShapeToList { .. } => {
                    let list_ty = IrType::List(Box::new(IrType::I64));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::StrOp { out_ty, .. } | IrInstr::FsOp { out_ty, .. } => {
                    collect_ir_type_rec(out_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::OsArgs { .. } => {
                    let list_ty = IrType::List(Box::new(IrType::Str));
                    collect_ir_type_rec(&list_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::ProcRun { .. } => {
                    collect_ir_type_rec(
                        &IrType::ProcResult,
                        schema_map,
                        &mut seen,
                        &mut visiting,
                        &mut order,
                    );
                }
                IrInstr::Binary { lhs_ty, rhs_ty, .. } => {
                    collect_ir_type_rec(lhs_ty, schema_map, &mut seen, &mut visiting, &mut order);
                    collect_ir_type_rec(rhs_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::Print { ty, .. } | IrInstr::Eprint { ty, .. } => {
                    collect_ir_type_rec(ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                IrInstr::ToStr { src_ty, .. } => {
                    collect_ir_type_rec(src_ty, schema_map, &mut seen, &mut visiting, &mut order);
                }
                _ => {}
            }
        }
    }

    // Forward declarations for mark_shared, eq, fmt
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v);", m, ct);
            let _ = writeln!(out, "static void mora_mark_raw_{}(void *p);", m);
        }
        let _ = writeln!(out, "static bool mora_eq_{}({} a, {} b);", m, ct, ct);
        let _ = writeln!(
            out,
            "static void mora_fmt_{}(MoraStrBuf *sb, {} v, bool quote_str);",
            m, ct
        );
    }
    out.push('\n');

    // Definitions in post-order
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v) {{", m, ct);
            match ty {
                IrType::List(_) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Map(_, _) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Schema(sname) => {
                    if let Some(s) = schema_map.get(sname) {
                        for (fname, ft) in &s.fields {
                            if type_contains_cow(ft, schema_map) {
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "    mora_mark_shared_{}(&v->f_{});",
                                    fm, fname
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
            let _ = writeln!(out, "}}");
            let _ = writeln!(
                out,
                "static void mora_mark_raw_{}(void *p) {{ mora_mark_shared_{}(({} *)p); }}\n",
                m, m, ct
            );
        }

        // Equality helper
        let _ = writeln!(out, "static bool mora_eq_{}({} a, {} b) {{", m, ct, ct);
        match ty {
            IrType::I64 | IrType::Bool => {
                let _ = writeln!(out, "    return a == b;");
            }
            IrType::F32 => {
                if uses_autograd {
                    let _ = writeln!(out, "    return a.val == b.val;");
                } else {
                    let _ = writeln!(out, "    return a == b;");
                }
            }
            IrType::Str => {
                let _ = writeln!(
                    out,
                    "    return strcmp(a ? a : \"\", b ? b : \"\") == 0;"
                );
            }
            IrType::ShapeList => {
                let _ = writeln!(
                    out,
                    "    if (a.len != b.len) return false;\n    for (size_t i = 0; i < a.len; i++) if (a.dims[i] != b.dims[i]) return false;\n    return true;"
                );
            }
            IrType::Tensor { .. } => {
                let ta = if uses_autograd { "a.t" } else { "a" };
                let tb = if uses_autograd { "b.t" } else { "b" };
                let _ = writeln!(
                    out,
                    "    MoraTensor ta = {}, tb = {};\n    if (ta.rank != tb.rank) return false;\n    for (size_t i = 0; i < ta.rank; i++) if (ta.dims[i] != tb.dims[i]) return false;\n    for (size_t i = 0; i < ta.len; i++) if (ta.data[i] != tb.data[i]) return false;\n    return true;",
                    ta, tb
                );
            }
            IrType::List(inner) => {
                let im = ir_type_mangle(inner);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(
                    out,
                    "    size_t la = a.buf ? a.buf->len : 0;\n    size_t lb = b.buf ? b.buf->len : 0;\n    if (la != lb) return false;\n    const {} *pa = a.buf ? (const {} *)a.buf->data : NULL;\n    const {} *pb = b.buf ? (const {} *)b.buf->data : NULL;\n    for (size_t i = 0; i < la; i++) if (!mora_eq_{}(pa[i], pb[i])) return false;\n    return true;",
                    ci, ci, ci, ci, im
                );
            }
            IrType::Map(k, v) => {
                let km = ir_type_mangle(k);
                let vm = ir_type_mangle(v);
                let ck = c_type_mode(k, uses_autograd);
                let cv = c_type_mode(v, uses_autograd);
                let _ = writeln!(
                    out,
                    "    size_t la = a.buf ? a.buf->len : 0;\n    size_t lb = b.buf ? b.buf->len : 0;\n    if (la != lb) return false;\n    const {} *ka = a.buf ? (const {} *)a.buf->keys : NULL;\n    const {} *kb = b.buf ? (const {} *)b.buf->keys : NULL;\n    const {} *va = a.buf ? (const {} *)a.buf->vals : NULL;\n    const {} *vb = b.buf ? (const {} *)b.buf->vals : NULL;\n    for (size_t i = 0; i < la; i++) {{\n        if (!mora_eq_{}(ka[i], kb[i])) return false;\n        if (!mora_eq_{}(va[i], vb[i])) return false;\n    }}\n    return true;",
                    ck, ck, ck, ck, cv, cv, cv, cv, km, vm
                );
            }
            IrType::ProcResult => {
                let _ = writeln!(
                    out,
                    "    return a.status == b.status && strcmp(a.f_stdout ? a.f_stdout : \"\", b.f_stdout ? b.f_stdout : \"\") == 0 && strcmp(a.f_stderr ? a.f_stderr : \"\", b.f_stderr ? b.f_stderr : \"\") == 0;"
                );
            }
            IrType::Schema(sname) => {
                if let Some(s) = schema_map.get(sname) {
                    for (fname, ft) in &s.fields {
                        let fm = ir_type_mangle(ft);
                        let _ = writeln!(
                            out,
                            "    if (!mora_eq_{}(a.f_{}, b.f_{})) return false;",
                            fm, fname, fname
                        );
                    }
                }
                let _ = writeln!(out, "    return true;");
            }
            IrType::Void => {
                let _ = writeln!(out, "    (void)a; (void)b; return true;");
            }
        }
        let _ = writeln!(out, "}}\n");

        // Display formatter helper
        let _ = writeln!(
            out,
            "static void mora_fmt_{}(MoraStrBuf *sb, {} v, bool quote_str) {{",
            m, ct
        );
        let _ = writeln!(out, "    (void)quote_str;");
        match ty {
            IrType::I64 => {
                let _ = writeln!(
                    out,
                    "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::F32 => {
                let fv = if uses_autograd { "v.val" } else { "v" };
                let _ = writeln!(
                    out,
                    "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%.7g\", (double)({})); mora_sb_push_str(sb, tmp);",
                    fv
                );
            }
            IrType::Bool => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, v ? \"true\" : \"false\");"
                );
            }
            IrType::Str => {
                let _ = writeln!(
                    out,
                    "    if (quote_str) mora_sb_push_quoted_str(sb, v); else mora_sb_push_str(sb, v);"
                );
            }
            IrType::ShapeList => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"[\", 1);\n    for (size_t i = 0; i < v.len; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);"
                );
            }
            IrType::Tensor { .. } => {
                let tv = if uses_autograd { "v.t" } else { "v" };
                let _ = writeln!(
                    out,
                    "    MoraTensor tv = {};\n    mora_sb_push_str(sb, \"f32[\");\n    for (size_t i = 0; i < tv.rank; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)tv.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_str(sb, \"]([\");\n    size_t prev = tv.len < 6 ? tv.len : 6;\n    for (size_t i = 0; i < prev; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%.4f\", (double)tv.data[i]); mora_sb_push_str(sb, tmp);\n    }}\n    if (tv.len > prev) mora_sb_push_str(sb, \", ...\");\n    mora_sb_push_str(sb, \"])\");",
                    tv
                );
            }
            IrType::List(inner) => {
                let im = ir_type_mangle(inner);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"[\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *p = v.buf ? (const {} *)v.buf->data : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        mora_fmt_{}(sb, p[i], true);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);",
                    ci, ci, im
                );
            }
            IrType::Map(k, v) => {
                let km = ir_type_mangle(k);
                let vm = ir_type_mangle(v);
                let ck = c_type_mode(k, uses_autograd);
                let cv = c_type_mode(v, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"{{\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *pk = v.buf ? (const {} *)v.buf->keys : NULL;\n    const {} *pv = v.buf ? (const {} *)v.buf->vals : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        mora_fmt_{}(sb, pk[i], true);\n        mora_sb_push_bytes(sb, \": \", 2);\n        mora_fmt_{}(sb, pv[i], true);\n    }}\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                    ck, ck, cv, cv, km, vm
                );
            }
            IrType::ProcResult => {
                let _ = writeln!(
                    out,
                    "    char tmp[64]; snprintf(tmp, sizeof(tmp), \"ProcResult(status=%lld)\", (long long)v.status); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::Schema(sname) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"{} {{ \");", sname);
                if let Some(s) = schema_map.get(sname) {
                    let mut sorted = s.fields.clone();
                    sorted.sort_by(|a, b| a.0.cmp(&b.0));
                    for (idx, (fname, ft)) in sorted.iter().enumerate() {
                        if idx > 0 {
                            let _ = writeln!(out, "    mora_sb_push_bytes(sb, \", \", 2);");
                        }
                        let _ = writeln!(out, "    mora_sb_push_str(sb, \"{}: \");", fname);
                        let fm = ir_type_mangle(ft);
                        let _ = writeln!(out, "    mora_fmt_{}(sb, v.f_{}, true);", fm, fname);
                    }
                }
                let _ = writeln!(out, "    mora_sb_push_str(sb, \" }}\");");
            }
            IrType::Void => {}
        }
        let _ = writeln!(out, "}}\n");
    }
}

fn lvalue_target_c_expr(
    var: crate::ir::VarId,
    root_ty: &IrType,
    path: &[IrLValueStep],
    schema_map: &BTreeMap<String, &IrSchema>,
    uses_autograd: bool,
) -> (String, IrType) {
    let mut expr = format!("(&v{})", var.0);
    let mut cur_ty = root_ty.clone();
    for step in path {
        match step {
            IrLValueStep::Field { owner_schema, field } => {
                expr = format!("(&({}->f_{}))", expr, field);
                cur_ty = schema_map
                    .get(owner_schema)
                    .and_then(|s| s.fields.iter().find(|(n, _)| n == field))
                    .map(|(_, t)| t.clone())
                    .unwrap_or(IrType::Void);
            }
            IrLValueStep::Index { idx, elem_ty } => {
                let c_elem = c_type_mode(elem_ty, uses_autograd);
                let mark_fn = if type_contains_cow(elem_ty, schema_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                expr = format!(
                    "(({} *)mora_list_get_mut_ptr((MoraList *){}, r{}, sizeof({}), {}))",
                    c_elem, expr, idx.0, c_elem, mark_fn
                );
                cur_ty = elem_ty.clone();
            }
            IrLValueStep::MapIndex {
                key,
                key_ty,
                val_ty,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let mark_fn = if type_contains_cow(val_ty, schema_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                expr = format!(
                    "(({} *)mora_map_get_mut_ptr((MoraMap *){}, &r{}, {}, sizeof({}), sizeof({}), {}))",
                    cv, expr, key.0, kind, ck, cv, mark_fn
                );
                cur_ty = val_ty.clone();
            }
        }
    }
    (expr, cur_ty)
}

pub fn emit_c99(program: &IrProgram) -> String {
    emit_c99_with_options(program, false, GpuTarget::None)
}

pub fn emit_c99_with_mode(program: &IrProgram, shared: bool) -> String {
    emit_c99_with_options(program, shared, GpuTarget::None)
}

pub fn emit_c99_with_options(program: &IrProgram, shared: bool, gpu: GpuTarget) -> String {
    let mut out = String::with_capacity(8192);
    out.push_str(C99_RUNTIME_PREAMBLE);
    out.push('\n');
    let uses_gguf = program.functions.iter().any(|f| {
        f.instrs
            .iter()
            .any(|i| matches!(i, IrInstr::GgufMeta { .. } | IrInstr::GgufLoad { .. }))
    });
    if uses_gguf {
        out.push_str(C99_GGUF_RUNTIME);
        out.push('\n');
    }
    if gpu.is_enabled() {
        match gpu {
            GpuTarget::Cuda => out.push_str(&emit_cuda_gpu_runtime()),
            GpuTarget::Metal => out.push_str(&emit_metal_gpu_runtime()),
            GpuTarget::Auto | GpuTarget::Vulkan | GpuTarget::None => {
                out.push_str(&emit_c99_vulkan_runtime());
            }
        }
        out.push('\n');
    }
    let uses_autograd = program.functions.iter().any(|f| {
        f.instrs.iter().any(|i| {
            matches!(
                i,
                IrInstr::AutogradReset
                    | IrInstr::AutogradTrack { .. }
                    | IrInstr::AutogradDetach { .. }
                    | IrInstr::AutogradBackward { .. }
                    | IrInstr::AutogradGrad { .. }
            )
        })
    });
    if uses_autograd {
        if gpu.is_enabled() {
            out.push_str(
                &C99_AUTOGRAD_RUNTIME.replace("mora_matmul_tensor(", "mora_gpu_matmul_tensor("),
            );
        } else {
            out.push_str(C99_AUTOGRAD_RUNTIME);
        }
        out.push('\n');
    }

    let uses_os = program_uses_os(program);
    let uses_sys = program_uses_sys(program);
    if uses_sys {
        out.push_str(C99_SYS_RUNTIME);
        out.push('\n');
    }
    if uses_os {
        out.push_str(C99_OS_RUNTIME);
        out.push('\n');
    }

    let mut schema_map = BTreeMap::new();
    for s in &program.schemas {
        schema_map.insert(s.name.clone(), s);
    }

    // Struct typedefs (topologically sorted when sys features are active)
    let ordered_schemas: Vec<&IrSchema> = if uses_sys {
        topo_sort_schemas(&program.schemas)
    } else {
        program.schemas.iter().collect()
    };
    for s in ordered_schemas {
        let _ = writeln!(out, "typedef struct MoraSchema_{} {{", s.name);
        if s.fields.is_empty() {
            let _ = writeln!(out, "    int _empty;");
        } else {
            for (fname, fty) in &s.fields {
                let _ = writeln!(out, "    {} f_{};", c_type_mode(fty, uses_autograd), fname);
            }
        }
        let _ = writeln!(out, "}} MoraSchema_{};\n", s.name);
    }

    if uses_sys {
        emit_sys_type_helpers(&mut out, program, &schema_map, uses_autograd);
    }

    // Extern C FFI declarations always use plain C ABI types
    for ef in &program.extern_fns {
        let param_list = if ef.params.is_empty() {
            "void".to_string()
        } else {
            ef.params
                .iter()
                .enumerate()
                .map(|(i, pty)| format!("{} arg_{}", c_type(pty), i))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(out, "extern {} {}({});", c_type(&ef.ret_ty), ef.name, param_list);
    }
    if !program.extern_fns.is_empty() {
        out.push('\n');
    }

    // Function forward declarations
    for func in &program.functions {
        let mut sig = format!(
            "static {} mora_fn_{}(MoraArenaPool *pool, size_t depth",
            c_type_mode(&func.ret_ty, uses_autograd),
            func.name
        );
        for (vid, pty) in &func.params {
            let _ = write!(sig, ", {} p_{}", c_type_mode(pty, uses_autograd), vid.0);
        }
        sig.push_str(");");
        let _ = writeln!(out, "{}", sig);
    }
    out.push('\n');

    // Function definitions
    for func in &program.functions {
        emit_fn(&mut out, func, uses_autograd, uses_sys, &schema_map, gpu);
    }

    if shared {
        out.push_str(
            r#"MORA_EXPORT MoraTensor mora_tensor_view(float *data, size_t rank, const int64_t *dims) {
    MoraTensor t = {0};
    if (rank > 8) {
        fprintf(stderr, "error[E0402]: rank tensor melebihi batas 8\n");
        exit(1);
    }
    t.rank = rank;
    size_t total = 1;
    for (size_t i = 0; i < rank; i++) {
        t.dims[i] = dims[i];
        total *= (size_t)dims[i];
    }
    t.len = total;
    t.data = data;
    return t;
}

MORA_EXPORT void mora_free_tensor(MoraTensor t) {
    free(t.data);
}

MORA_EXPORT void mora_free_str(char *s) {
    free(s);
}

"#,
        );
        for func in &program.functions {
            if func.name == "main" {
                continue;
            }
            if !func.params.iter().all(|(_, ty)| is_c_abi_type(ty, false))
                || !is_c_abi_type(&func.ret_ty, true)
            {
                continue;
            }
            let c_params = if func.params.is_empty() {
                "void".to_string()
            } else {
                func.params
                    .iter()
                    .map(|(vid, pty)| format!("{} p_{}", c_type(pty), vid.0))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let _ = writeln!(
                out,
                "MORA_EXPORT {} mora_{}({}) {{",
                c_type(&func.ret_ty),
                func.name,
                c_params
            );
            let _ = writeln!(out, "    MoraArenaPool pool = {{NULL, 0}};");
            let mut call_args = vec!["&pool".to_string(), "1".to_string()];
            for (vid, pty) in &func.params {
                if uses_autograd {
                    match pty {
                        IrType::F32 => call_args.push(format!("mora_ag_float(p_{})", vid.0)),
                        IrType::Tensor { .. } => call_args.push(format!("mora_ag_wrap(p_{})", vid.0)),
                        _ => call_args.push(format!("p_{}", vid.0)),
                    }
                } else {
                    call_args.push(format!("p_{}", vid.0));
                }
            }
            match &func.ret_ty {
                IrType::Void => {
                    let _ = writeln!(
                        out,
                        "    mora_fn_{}({});",
                        func.name,
                        call_args.join(", ")
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);");
                }
                IrType::Tensor { .. } => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    MoraTensor res = mora_fn_{}({}).t;",
                            func.name,
                            call_args.join(", ")
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "    MoraTensor res = mora_fn_{}({});",
                            func.name,
                            call_args.join(", ")
                        );
                    }
                    let _ = writeln!(
                        out,
                        "    float *heap_buf = NULL;\n    if (res.len > 0) {{\n        heap_buf = (float *)malloc(res.len * sizeof(float));\n        if (!heap_buf) {{ fprintf(stderr, \"mora native OOM (export tensor)\\n\"); exit(1); }}\n        memcpy(heap_buf, res.data, res.len * sizeof(float));\n    }}\n    res.data = heap_buf;"
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);\n    return res;");
                }
                IrType::F32 => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    float res = mora_fn_{}({}).val;",
                            func.name,
                            call_args.join(", ")
                        );
                        let _ = writeln!(out, "    mora_ag_free();");
                    } else {
                        let _ = writeln!(
                            out,
                            "    float res = mora_fn_{}({});",
                            func.name,
                            call_args.join(", ")
                        );
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);");
                    let _ = writeln!(out, "    return res;");
                }
                IrType::Str => {
                    let _ = writeln!(
                        out,
                        "    const char *res = mora_fn_{}({});",
                        func.name,
                        call_args.join(", ")
                    );
                    let _ = writeln!(
                        out,
                        "    size_t slen = res ? strlen(res) + 1 : 1;\n    char *heap_str = (char *)malloc(slen);\n    if (!heap_str) {{ fprintf(stderr, \"mora native OOM (export str)\\n\"); exit(1); }}\n    if (res) memcpy(heap_str, res, slen); else heap_str[0] = '\\0';"
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);\n    return heap_str;");
                }
                _ => {
                    let _ = writeln!(
                        out,
                        "    {} res = mora_fn_{}({});",
                        c_type(&func.ret_ty),
                        func.name,
                        call_args.join(", ")
                    );
                    if uses_autograd {
                        let _ = writeln!(out, "    mora_ag_free();");
                    }
                    let _ = writeln!(out, "    mora_pool_free(&pool);");
                    let _ = writeln!(out, "    return res;");
                }
            }
            let _ = writeln!(out, "}}\n");
        }
    } else {
        // C main entry point
        let gpu_cleanup = if gpu.is_enabled() {
            "\n    mora_gpu_free();"
        } else {
            ""
        };
        let ag_cleanup = if uses_autograd { "\n    mora_ag_free();" } else { "" };
        let sys_cleanup = if uses_sys { "\n    mora_sys_free();" } else { "" };
        if uses_os {
            let _ = writeln!(
                out,
                "int main(int argc, char **argv) {{\n    g_mora_argc = argc;\n    g_mora_argv = argv;\n    MoraArenaPool pool = {{NULL, 0}};\n    mora_fn_main(&pool, 0);{}{}{}\n    mora_pool_free(&pool);\n    return 0;\n}}",
                ag_cleanup,
                gpu_cleanup,
                sys_cleanup
            );
        } else {
            let _ = writeln!(
                out,
                "int main(void) {{\n    MoraArenaPool pool = {{NULL, 0}};\n    mora_fn_main(&pool, 0);{}{}{}\n    mora_pool_free(&pool);\n    return 0;\n}}",
                ag_cleanup,
                gpu_cleanup,
                sys_cleanup
            );
        }
    }
    out
}

pub fn emit_c_header(program: &IrProgram) -> String {
    let mut out = String::new();
    out.push_str(
        r#"#ifndef MORA_EXPORTS_H
#define MORA_EXPORTS_H

#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifndef MORA_TENSOR_DEFINED
#define MORA_TENSOR_DEFINED
typedef struct {
    int64_t dims[8];
    size_t rank;
    size_t len;
    float *data;
} MoraTensor;
#endif

MoraTensor mora_tensor_view(float *data, size_t rank, const int64_t *dims);
void mora_free_tensor(MoraTensor t);
void mora_free_str(char *s);

"#,
    );

    for func in &program.functions {
        if func.name == "main" {
            continue;
        }
        if !func.params.iter().all(|(_, ty)| is_c_abi_type(ty, false))
            || !is_c_abi_type(&func.ret_ty, true)
        {
            continue;
        }
        let c_params = if func.params.is_empty() {
            "void".to_string()
        } else {
            func.params
                .iter()
                .map(|(vid, pty)| format!("{} p_{}", c_type(pty), vid.0))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            out,
            "{} mora_{}({});",
            c_type(&func.ret_ty),
            func.name,
            c_params
        );
    }

    out.push_str(
        r#"
#ifdef __cplusplus
}
#endif

#endif /* MORA_EXPORTS_H */
"#,
    );
    out
}

fn emit_fn(
    out: &mut String,
    func: &IrFn,
    uses_autograd: bool,
    uses_sys: bool,
    schema_map: &BTreeMap<String, &IrSchema>,
    gpu: GpuTarget,
) {
    let mut sig = format!(
        "static {} mora_fn_{}(MoraArenaPool *pool, size_t depth",
        c_type_mode(&func.ret_ty, uses_autograd),
        func.name
    );
    for (vid, pty) in &func.params {
        let _ = write!(sig, ", {} p_{}", c_type_mode(pty, uses_autograd), vid.0);
    }
    sig.push_str(") {");
    let _ = writeln!(out, "{}", sig);

    // Silence unused parameter warnings if a function never allocates
    let _ = writeln!(out, "    (void)pool; (void)depth;");

    let mut local_tys = BTreeMap::new();
    let param_ids: BTreeSet<usize> = func.params.iter().map(|(v, _)| v.0).collect();
    for var in &func.locals {
        local_tys.insert(var.id.0, var.ty.clone());
        if param_ids.contains(&var.id.0) {
            let _ = writeln!(
                out,
                "    {} v{} = p_{};",
                c_type_mode(&var.ty, uses_autograd),
                var.id.0,
                var.id.0
            );
        } else {
            let _ = writeln!(
                out,
                "    {} v{} = {};",
                c_type_mode(&var.ty, uses_autograd),
                var.id.0,
                c_zero_init_mode(&var.ty, uses_autograd)
            );
        }
    }

    // Declare registers (only non-void ones)
    let reg_types = collect_reg_types(func);
    for (idx, rty) in reg_types.iter().enumerate() {
        if *rty != IrType::Void {
            let _ = writeln!(
                out,
                "    {} r{} = {};",
                c_type_mode(rty, uses_autograd),
                idx,
                c_zero_init_mode(rty, uses_autograd)
            );
        }
    }

    let mut mark_ids = BTreeSet::new();
    for instr in &func.instrs {
        if let IrInstr::ArenaMark { id, .. } = instr {
            mark_ids.insert(*id);
        }
    }
    for mid in mark_ids {
        let _ = writeln!(out, "    MoraMark mark_{} = {{0, 0}};", mid);
    }

    let arena_expr = |region: ArenaRegion| -> &'static str {
        match region {
            ArenaRegion::Frame => "mora_pool_get(pool, depth)",
            ArenaRegion::Caller => "mora_pool_get(pool, depth == 0 ? 0 : depth - 1)",
        }
    };
    let str_arena_expr = |region: ArenaRegion| -> &'static str {
        if uses_sys {
            "&g_mora_sys_arena"
        } else {
            arena_expr(region)
        }
    };
    let t_arg = |r: crate::ir::Reg| -> String {
        if uses_autograd { format!("r{}.t", r.0) } else { format!("r{}", r.0) }
    };
    let f_arg = |r: crate::ir::Reg| -> String {
        if uses_autograd { format!("r{}.val", r.0) } else { format!("r{}", r.0) }
    };
    let wrap_t = |expr: &str| -> String {
        if uses_autograd { format!("mora_ag_wrap({})", expr) } else { expr.to_string() }
    };
    let ag_prefix = if uses_autograd { "mora_ag_" } else { "mora_tensor_" };

    for instr in &func.instrs {
        match instr {
            IrInstr::ArenaMark { id, region } => {
                let _ = writeln!(
                    out,
                    "    mark_{} = mora_arena_mark({});",
                    id,
                    arena_expr(*region)
                );
            }
            IrInstr::ArenaReset { id, region } => {
                let _ = writeln!(
                    out,
                    "    mora_arena_reset({}, mark_{});",
                    arena_expr(*region),
                    id
                );
            }
            IrInstr::PromoteTensor { dst, src } => {
                let fn_name = if uses_autograd {
                    "mora_ag_tensor_promote"
                } else {
                    "mora_tensor_promote"
                };
                let _ = writeln!(
                    out,
                    "    r{} = {}({}, r{});",
                    dst.0,
                    fn_name,
                    arena_expr(ArenaRegion::Caller),
                    src.0
                );
            }
            IrInstr::PromoteStr { dst, src } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_str_promote({}, r{});",
                    dst.0,
                    str_arena_expr(ArenaRegion::Caller),
                    src.0
                );
            }
            IrInstr::ConstInt { dst, val } => {
                let _ = writeln!(out, "    r{} = (int64_t)({}LL);", dst.0, val);
            }
            IrInstr::ConstFloat { dst, val } => {
                if uses_autograd {
                    let _ = writeln!(out, "    r{} = mora_ag_float((float)({:.9e}));", dst.0, val);
                } else {
                    let _ = writeln!(out, "    r{} = (float)({:.9e});", dst.0, val);
                }
            }
            IrInstr::ConstBool { dst, val } => {
                let _ = writeln!(out, "    r{} = {};", dst.0, val);
            }
            IrInstr::ConstStr { dst, val } => {
                let _ = writeln!(out, "    r{} = {};", dst.0, escape_c_str(val));
            }
            IrInstr::LoadVar { dst, var, .. } => {
                let _ = writeln!(out, "    r{} = v{};", dst.0, var.0);
            }
            IrInstr::StoreVar { var, src, ty } => {
                if uses_sys && type_contains_cow(ty, schema_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(ty),
                        src.0
                    );
                }
                let _ = writeln!(out, "    v{} = r{};", var.0, src.0);
            }
            IrInstr::Unary {
                dst,
                op,
                src,
                ty,
                region,
            } => match (op, ty) {
                (UnaryOp::Neg, IrType::I64) => {
                    let _ = writeln!(out, "    r{} = -r{};", dst.0, src.0);
                }
                (UnaryOp::Neg, IrType::F32) => {
                    if uses_autograd {
                        let _ = writeln!(out, "    r{} = mora_ag_scalar_neg(r{});", dst.0, src.0);
                    } else {
                        let _ = writeln!(out, "    r{} = -r{};", dst.0, src.0);
                    }
                }
                (UnaryOp::Neg, IrType::Tensor { .. }) => {
                    let fn_name = if uses_autograd { "mora_ag_neg" } else { "mora_tensor_neg" };
                    let _ = writeln!(
                        out,
                        "    r{} = {}({}, r{});",
                        dst.0,
                        fn_name,
                        arena_expr(*region),
                        src.0
                    );
                }
                (UnaryOp::Not, IrType::Bool) => {
                    let _ = writeln!(out, "    r{} = !r{};", dst.0, src.0);
                }
                _ => {}
            },
            IrInstr::Binary {
                dst,
                op,
                lhs,
                rhs,
                lhs_ty,
                rhs_ty,
                out_ty,
                region,
            } => emit_binary_c(
                out,
                *dst,
                *op,
                *lhs,
                *rhs,
                lhs_ty,
                rhs_ty,
                out_ty,
                arena_expr(*region),
                str_arena_expr(*region),
                uses_autograd,
                uses_sys,
                gpu,
            ),
            IrInstr::TensorZeros { dst, dims, region } => {
                let d_list: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
                let call = format!("mora_zeros({}, {}, d)", arena_expr(*region), dims.len());
                let _ = writeln!(
                    out,
                    "    {{ int64_t d[] = {{{}}}; r{} = {}; }}",
                    d_list.join(", "),
                    dst.0,
                    wrap_t(&call)
                );
            }
            IrInstr::TensorOnes { dst, dims, region } => {
                let d_list: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
                let call = format!("mora_ones({}, {}, d)", arena_expr(*region), dims.len());
                let _ = writeln!(
                    out,
                    "    {{ int64_t d[] = {{{}}}; r{} = {}; }}",
                    d_list.join(", "),
                    dst.0,
                    wrap_t(&call)
                );
            }
            IrInstr::TensorRand { dst, dims, region } => {
                let d_list: Vec<String> = dims.iter().map(|r| format!("r{}", r.0)).collect();
                let call = format!("mora_rand({}, {}, d)", arena_expr(*region), dims.len());
                let _ = writeln!(
                    out,
                    "    {{ int64_t d[] = {{{}}}; r{} = {}; }}",
                    d_list.join(", "),
                    dst.0,
                    wrap_t(&call)
                );
            }
            IrInstr::TensorConst {
                dst,
                shape,
                data,
                region,
            } => {
                let dims_str: Vec<String> = shape.iter().map(|d| format!("{}LL", d)).collect();
                let a = arena_expr(*region);
                if data.is_empty() {
                    let call = format!("mora_tensor_from_const({}, {}u, _cd, 0u, NULL)", a, shape.len());
                    let _ = writeln!(
                        out,
                        "    {{ const int64_t _cd[] = {{{}}}; r{} = {}; }}",
                        if dims_str.is_empty() { "0LL".to_string() } else { dims_str.join(", ") },
                        dst.0,
                        wrap_t(&call)
                    );
                } else {
                    let vals_str: Vec<String> =
                        data.iter().map(|v| format!("(float)({:.9e})", v)).collect();
                    let call = format!(
                        "mora_tensor_from_const({}, {}u, _cd, {}u, _cv)",
                        a,
                        shape.len(),
                        data.len()
                    );
                    let _ = writeln!(
                        out,
                        "    {{ const int64_t _cd[] = {{{}}}; static const float _cv[] = {{{}}}; r{} = {}; }}",
                        dims_str.join(", "),
                        vals_str.join(", "),
                        dst.0,
                        wrap_t(&call)
                    );
                }
            }
            IrInstr::TensorRelu { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}relu({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorTranspose { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}transpose({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorExp { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}exp({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorLog { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}log({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorSigmoid { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}sigmoid({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorTanh { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}tanh({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorSoftmax { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}softmax({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorSilu { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}silu({}, r{});",
                    dst.0,
                    ag_prefix,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::GpuMatmulFused {
                dst,
                lhs,
                rhs,
                bias,
                act,
                region,
            } => {
                let bias_expr = match bias {
                    Some(b) => format!("&{}", t_arg(*b)),
                    None => "NULL".to_string(),
                };
                let call = format!(
                    "mora_gpu_matmul_fused({}, {}, {}, {}, {}u)",
                    arena_expr(*region),
                    t_arg(*lhs),
                    t_arg(*rhs),
                    bias_expr,
                    act.code()
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorRmsNorm {
                dst,
                x,
                weight,
                eps,
                region,
            } => {
                let call = format!(
                    "mora_tensor_rmsnorm({}, {}, {}, {})",
                    arena_expr(*region),
                    t_arg(*x),
                    t_arg(*weight),
                    f_arg(*eps)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorEmbed {
                dst,
                table,
                id,
                region,
            } => {
                let call = format!(
                    "mora_tensor_embed({}, {}, r{})",
                    arena_expr(*region),
                    t_arg(*table),
                    id.0
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorRope {
                dst,
                x,
                pos,
                theta,
                region,
            } => {
                let call = format!(
                    "mora_tensor_rope({}, {}, r{}, {})",
                    arena_expr(*region),
                    t_arg(*x),
                    pos.0,
                    f_arg(*theta)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorCacheWrite {
                dst,
                cache,
                pos,
                row,
                region,
            } => {
                let call = format!(
                    "mora_tensor_cache_write({}, {}, r{}, {})",
                    arena_expr(*region),
                    t_arg(*cache),
                    pos.0,
                    t_arg(*row)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorKvAttention {
                dst,
                q,
                k_cache,
                v_cache,
                kv_len,
                region,
            } => {
                let call = format!(
                    "mora_tensor_kv_attention({}, {}, {}, {}, r{})",
                    arena_expr(*region),
                    t_arg(*q),
                    t_arg(*k_cache),
                    t_arg(*v_cache),
                    kv_len.0
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorCausalAttention {
                dst,
                q,
                k,
                v,
                region,
            } => {
                let call = format!(
                    "mora_tensor_causal_attention({}, {}, {}, {})",
                    arena_expr(*region),
                    t_arg(*q),
                    t_arg(*k),
                    t_arg(*v)
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::TensorArgmax { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_tensor_argmax({});", dst.0, t_arg(*src));
            }
            IrInstr::TensorSum { dst, src } => {
                let _ = writeln!(out, "    r{} = {}sum(r{});", dst.0, ag_prefix, src.0);
            }
            IrInstr::TensorMean { dst, src } => {
                let _ = writeln!(out, "    r{} = {}mean(r{});", dst.0, ag_prefix, src.0);
            }
            IrInstr::TensorMseLoss { dst, pred, target } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}mse_loss(r{}, r{});",
                    dst.0, ag_prefix, pred.0, target.0
                );
            }
            IrInstr::TensorCrossEntropy {
                dst,
                logits,
                targets,
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = {}cross_entropy(r{}, r{});",
                    dst.0, ag_prefix, logits.0, targets.0
                );
            }
            IrInstr::AutogradReset => {
                let _ = writeln!(out, "    mora_ag_reset();");
            }
            IrInstr::AutogradTrack { dst, src, .. } => {
                let _ = writeln!(out, "    r{} = mora_ag_track(r{});", dst.0, src.0);
            }
            IrInstr::AutogradDetach { dst, src, .. } => {
                let _ = writeln!(out, "    r{} = mora_ag_detach(r{});", dst.0, src.0);
            }
            IrInstr::AutogradBackward { loss } => {
                let _ = writeln!(out, "    mora_ag_backward(r{});", loss.0);
            }
            IrInstr::AutogradGrad { dst, src, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_ag_grad({}, r{});",
                    dst.0,
                    arena_expr(*region),
                    src.0
                );
            }
            IrInstr::TensorShape { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_tensor_shape({});", dst.0, t_arg(*src));
            }
            IrInstr::ShapeLen { dst, src } => {
                let _ = writeln!(out, "    r{} = (int64_t)(r{}.len);", dst.0, src.0);
            }
            IrInstr::ShapeIndex { dst, src, idx } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_shape_index(r{}, r{});",
                    dst.0, src.0, idx.0
                );
            }
            IrInstr::StrLen { dst, src } => {
                if uses_sys {
                    let _ = writeln!(out, "    r{} = mora_str_char_len(r{});", dst.0, src.0);
                } else {
                    let _ = writeln!(out, "    r{} = (int64_t)strlen(r{});", dst.0, src.0);
                }
            }
            IrInstr::EnvGet { dst, key, region } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_env_get({}, r{});",
                    dst.0,
                    str_arena_expr(*region),
                    key.0
                );
            }
            IrInstr::EnvGetOr {
                dst,
                key,
                default,
                region,
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_env_get_or({}, r{}, r{});",
                    dst.0,
                    str_arena_expr(*region),
                    key.0,
                    default.0
                );
            }
            IrInstr::GgufMeta {
                dst,
                path,
                key,
                region,
            } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_gguf_meta({}, r{}, r{});",
                    dst.0,
                    str_arena_expr(*region),
                    path.0,
                    key.0
                );
            }
            IrInstr::GgufLoad {
                dst,
                path,
                name,
                region,
            } => {
                let call = format!(
                    "mora_gguf_load({}, r{}, r{})",
                    arena_expr(*region),
                    path.0,
                    name.0
                );
                let _ = writeln!(out, "    r{} = {};", dst.0, wrap_t(&call));
            }
            IrInstr::AssertTensorShape { src, expected_dims } => {
                let dim_lits: Vec<String> = expected_dims
                    .iter()
                    .map(|d| match d {
                        Some(v) => format!("{}LL", v),
                        None => "-1LL".to_string(),
                    })
                    .collect();
                let _ = writeln!(
                    out,
                    "    {{ const int64_t _exp[] = {{ {} }}; mora_assert_tensor_shape({}, {}u, _exp); }}",
                    dim_lits.join(", "),
                    t_arg(*src),
                    expected_dims.len()
                );
            }
            IrInstr::CastInt { dst, src, src_ty } => match src_ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(out, "    r{} = (int64_t){};", dst.0, f_arg(*src));
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    r{} = r{} ? 1 : 0;", dst.0, src.0);
                }
                IrType::Str => {
                    if uses_sys {
                        let _ = writeln!(out, "    r{} = mora_str_to_i64(r{});", dst.0, src.0);
                    } else {
                        let _ = writeln!(out, "    r{} = strtoll(r{}, NULL, 10);", dst.0, src.0);
                    }
                }
                _ => {}
            },
            IrInstr::CastFloat { dst, src, src_ty } => {
                let wrap_f = |expr: &str| -> String {
                    if uses_autograd {
                        format!("mora_ag_float({})", expr)
                    } else {
                        expr.to_string()
                    }
                };
                match src_ty {
                    IrType::F32 => {
                        let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                    }
                    IrType::I64 => {
                        let e = format!("(float)r{}", src.0);
                        let _ = writeln!(out, "    r{} = {};", dst.0, wrap_f(&e));
                    }
                    IrType::Str => {
                        let e = if uses_sys {
                            format!("mora_str_to_f32(r{})", src.0)
                        } else {
                            format!("strtof(r{}, NULL)", src.0)
                        };
                        let _ = writeln!(out, "    r{} = {};", dst.0, wrap_f(&e));
                    }
                    _ => {}
                }
            }
            IrInstr::ToStr {
                dst,
                src,
                src_ty,
                region,
            } => {
                let a = str_arena_expr(*region);
                match src_ty {
                    IrType::I64 => {
                        let _ = writeln!(out, "    r{} = mora_i64_to_str({}, r{});", dst.0, a, src.0);
                    }
                    IrType::F32 => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_f32_to_str({}, {});",
                            dst.0,
                            a,
                            f_arg(*src)
                        );
                    }
                    IrType::Bool => {
                        let _ = writeln!(
                            out,
                            "    r{} = r{} ? \"true\" : \"false\";",
                            dst.0, src.0
                        );
                    }
                    IrType::Str => {
                        let _ = writeln!(out, "    r{} = r{};", dst.0, src.0);
                    }
                    IrType::ShapeList => {
                        let _ = writeln!(
                            out,
                            "    r{} = mora_shape_to_str({}, r{});",
                            dst.0, a, src.0
                        );
                    }
                    IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_) | IrType::ProcResult => {
                        let m = ir_type_mangle(src_ty);
                        let _ = writeln!(
                            out,
                            "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); r{} = mora_sb_finish(&g_mora_sys_arena, &_sb); }}",
                            m, src.0, dst.0
                        );
                    }
                    _ => {}
                }
            }
            IrInstr::StructInit {
                dst,
                schema,
                fields,
            } => {
                let _ = writeln!(out, "    {{ MoraSchema_{} tmp = {{0}};", schema);
                for (fname, reg, fty) in fields {
                    if uses_sys && type_contains_cow(fty, schema_map) {
                        let _ = writeln!(
                            out,
                            "      mora_mark_shared_{}(&r{});",
                            ir_type_mangle(fty),
                            reg.0
                        );
                    }
                    let _ = writeln!(out, "      tmp.f_{} = r{};", fname, reg.0);
                }
                let _ = writeln!(out, "      r{} = tmp; }}", dst.0);
            }
            IrInstr::FieldGet {
                dst,
                obj,
                schema,
                field,
                ..
            } => {
                if schema == "ProcResult" && (field == "stdout" || field == "stderr") {
                    let _ = writeln!(out, "    r{} = r{}.f_{};", dst.0, obj.0, field);
                } else if schema == "ProcResult" && field == "status" {
                    let _ = writeln!(out, "    r{} = r{}.status;", dst.0, obj.0);
                } else {
                    let _ = writeln!(out, "    r{} = r{}.f_{};", dst.0, obj.0, field);
                }
            }
            IrInstr::FieldSet {
                var, path, val, ty, ..
            } => {
                if uses_sys && type_contains_cow(ty, schema_map) {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(ty),
                        val.0
                    );
                }
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (ptr_expr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, uses_autograd);
                let _ = writeln!(out, "    *{} = r{};", ptr_expr, val.0);
            }
            IrInstr::ListNew {
                dst,
                elem_ty,
                items,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                for r in items {
                    if type_contains_cow(elem_ty, schema_map) {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(elem_ty),
                            r.0
                        );
                    }
                }
                let _ = writeln!(
                    out,
                    "    r{} = mora_list_new(sizeof({}), {}u);",
                    dst.0,
                    ce,
                    items.len()
                );
                if !items.is_empty() {
                    let _ = writeln!(
                        out,
                        "    {{ {} *_lp = ({} *)r{}.buf->data;",
                        ce, ce, dst.0
                    );
                    for (idx, r) in items.iter().enumerate() {
                        let _ = writeln!(out, "      _lp[{}u] = r{};", idx, r.0);
                    }
                    let _ = writeln!(out, "    }}");
                }
            }
            IrInstr::ListLen { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_list_len(r{});", dst.0, src.0);
            }
            IrInstr::ListGet {
                dst,
                list,
                idx,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    r{} = *(const {} *)mora_list_get_ptr(r{}, r{}, sizeof({}));",
                    dst.0, ce, list.0, idx.0, ce
                );
            }
            IrInstr::ListSet {
                var,
                path,
                idx,
                val,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let elem_has_cow = type_contains_cow(elem_ty, schema_map);
                if elem_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(elem_ty),
                        val.0
                    );
                }
                let mark_fn = if elem_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (list_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    *(({} *)mora_list_get_mut_ptr((MoraList *){}, r{}, sizeof({}), {})) = r{};",
                    ce, list_ptr, idx.0, ce, mark_fn, val.0
                );
            }
            IrInstr::ListPush {
                var,
                path,
                val,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let elem_has_cow = type_contains_cow(elem_ty, schema_map);
                if elem_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(elem_ty),
                        val.0
                    );
                }
                let mark_fn = if elem_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (list_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_list_push_raw((MoraList *){}, &r{}, sizeof({}), {});",
                    list_ptr, val.0, ce, mark_fn
                );
            }
            IrInstr::ListAppend {
                dst,
                list,
                val,
                elem_ty,
            } => {
                let ce = c_type_mode(elem_ty, uses_autograd);
                let elem_has_cow = type_contains_cow(elem_ty, schema_map);
                if elem_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(elem_ty),
                        val.0
                    );
                }
                let mark_fn = if elem_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(elem_ty))
                } else {
                    "NULL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_list_append_raw(r{}, &r{}, sizeof({}), {});",
                    dst.0, list.0, val.0, ce, mark_fn
                );
            }
            IrInstr::ShapeToList { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_shape_to_list(r{});", dst.0, src.0);
            }
            IrInstr::StrOp { dst, op, args, .. } => match op {
                StrOpKind::Split => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_split(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::Contains => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_contains(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::StartsWith => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_starts_with(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::EndsWith => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_ends_with(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::Lower => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_lower(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::Upper => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_upper(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::Trim => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_trim(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                StrOpKind::Replace => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_replace(&g_mora_sys_arena, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                StrOpKind::Slice => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_slice(&g_mora_sys_arena, r{}, r{}, r{});",
                        dst.0, args[0].0, args[1].0, args[2].0
                    );
                }
                StrOpKind::Join => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_join(&g_mora_sys_arena, r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::ByteAt => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_byte_at(r{}, r{});",
                        dst.0, args[0].0, args[1].0
                    );
                }
                StrOpKind::FromByte => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_str_from_byte(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
            },
            IrInstr::MapNew {
                dst,
                key_ty,
                val_ty,
                entries,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let val_has_cow = type_contains_cow(val_ty, schema_map);
                let mark_fn = if val_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_new({}, sizeof({}), sizeof({}));",
                    dst.0, kind, ck, cv
                );
                for (kr, vr) in entries {
                    if val_has_cow {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(val_ty),
                            vr.0
                        );
                    }
                    let _ = writeln!(
                        out,
                        "    mora_map_set_raw(&r{}, {}, sizeof({}), sizeof({}), &r{}, &r{}, {});",
                        dst.0, kind, ck, cv, kr.0, vr.0, mark_fn
                    );
                }
            }
            IrInstr::MapLen { dst, src } => {
                let _ = writeln!(out, "    r{} = mora_map_len(r{});", dst.0, src.0);
            }
            IrInstr::MapGet {
                dst,
                map,
                key,
                key_ty,
                val_ty,
            } => {
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let _ = writeln!(
                    out,
                    "    r{} = *(const {} *)mora_map_get_ptr(r{}, &r{}, {});",
                    dst.0, cv, map.0, key.0, kind
                );
            }
            IrInstr::MapGetOr {
                dst,
                map,
                key,
                default,
                val_ty,
                ..
            } => {
                let cv = c_type_mode(val_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    {{ const {} *_mp = (const {} *)mora_map_find_ptr(r{}, &r{}); r{} = _mp ? *_mp : r{}; }}",
                    cv, cv, map.0, key.0, dst.0, default.0
                );
            }
            IrInstr::MapHas { dst, map, key, .. } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_has_raw(r{}, &r{});",
                    dst.0, map.0, key.0
                );
            }
            IrInstr::MapSet {
                var,
                path,
                key,
                val,
                key_ty,
                val_ty,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let val_has_cow = type_contains_cow(val_ty, schema_map);
                if val_has_cow {
                    let _ = writeln!(
                        out,
                        "    mora_mark_shared_{}(&r{});",
                        ir_type_mangle(val_ty),
                        val.0
                    );
                }
                let mark_fn = if val_has_cow {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (map_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_map_set_raw((MoraMap *){}, {}, sizeof({}), sizeof({}), &r{}, &r{}, {});",
                    map_ptr, kind, ck, cv, key.0, val.0, mark_fn
                );
            }
            IrInstr::MapRemove {
                dst,
                var,
                path,
                key,
                key_ty,
                val_ty,
            } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let cv = c_type_mode(val_ty, uses_autograd);
                let kind = map_key_kind_c(key_ty);
                let mark_fn = if type_contains_cow(val_ty, schema_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let root_ty = local_tys.get(&var.0).cloned().unwrap_or(IrType::Void);
                let (map_ptr, _) =
                    lvalue_target_c_expr(*var, &root_ty, path, schema_map, uses_autograd);
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_remove_raw((MoraMap *){}, {}, sizeof({}), sizeof({}), &r{}, {});",
                    dst.0, map_ptr, kind, ck, cv, key.0, mark_fn
                );
            }
            IrInstr::MapKeys { dst, map, key_ty } => {
                let ck = c_type_mode(key_ty, uses_autograd);
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_keys(r{}, sizeof({}));",
                    dst.0, map.0, ck
                );
            }
            IrInstr::MapValues { dst, map, val_ty } => {
                let cv = c_type_mode(val_ty, uses_autograd);
                let mark_fn = if type_contains_cow(val_ty, schema_map) {
                    format!("mora_mark_raw_{}", ir_type_mangle(val_ty))
                } else {
                    "NULL".to_string()
                };
                let _ = writeln!(
                    out,
                    "    r{} = mora_map_values(r{}, sizeof({}), {});",
                    dst.0, map.0, cv, mark_fn
                );
            }
            IrInstr::FsOp { dst, op, args, .. } => match op {
                FsOpKind::Read => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fs_read(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                FsOpKind::Write => {
                    let _ = writeln!(
                        out,
                        "    mora_fs_write(r{}, r{});",
                        args[0].0, args[1].0
                    );
                }
                FsOpKind::Exists => {
                    let _ = writeln!(out, "    r{} = mora_fs_exists(r{});", dst.0, args[0].0);
                }
                FsOpKind::ListDir => {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fs_list_dir(&g_mora_sys_arena, r{});",
                        dst.0, args[0].0
                    );
                }
                FsOpKind::Mkdir => {
                    let _ = writeln!(out, "    mora_fs_mkdir(r{});", args[0].0);
                }
                FsOpKind::Remove => {
                    let _ = writeln!(out, "    mora_fs_remove(r{});", args[0].0);
                }
                FsOpKind::IsDir => {
                    let _ = writeln!(out, "    r{} = mora_fs_is_dir(r{});", dst.0, args[0].0);
                }
            },
            IrInstr::OsArgs { dst } => {
                let _ = writeln!(out, "    r{} = mora_os_args();", dst.0);
            }
            IrInstr::OsExit { code } => {
                let _ = writeln!(out, "    mora_os_exit(r{});", code.0);
            }
            IrInstr::ProcRun { dst, cmd, args, env, .. } => {
                if let Some(er) = env {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_proc_run(&g_mora_sys_arena, r{}, r{}, true, r{});",
                        dst.0, cmd.0, args.0, er.0
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    {{ MoraMap _empty_env = {{NULL}}; r{} = mora_proc_run(&g_mora_sys_arena, r{}, r{}, false, _empty_env); }}",
                        dst.0, cmd.0, args.0
                    );
                }
            }
            IrInstr::Eprint { src, ty } => match ty {
                IrType::I64 => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%lld\\n\", (long long)r{});",
                        src.0
                    );
                }
                IrType::F32 => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%.7g\\n\", (double){});",
                        f_arg(*src)
                    );
                }
                IrType::Bool => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%s\\n\", r{} ? \"true\" : \"false\");",
                        src.0
                    );
                }
                IrType::Str => {
                    let _ = writeln!(out, "    fprintf(stderr, \"%s\\n\", r{});", src.0);
                }
                IrType::ShapeList => {
                    let _ = writeln!(
                        out,
                        "    fprintf(stderr, \"%s\\n\", mora_shape_to_str(&g_mora_sys_arena, r{}));",
                        src.0
                    );
                }
                IrType::Void => {
                    let _ = writeln!(out, "    fprintf(stderr, \"()\\n\");");
                }
                IrType::Tensor { .. } => {
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); fprintf(stderr, \"%s\\n\", mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        ir_type_mangle(ty), src.0
                    );
                }
                IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_) | IrType::ProcResult => {
                    let m = ir_type_mangle(ty);
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); fprintf(stderr, \"%s\\n\", mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        m, src.0
                    );
                }
            },
            IrInstr::IoReadLine { dst, .. } => {
                let _ = writeln!(
                    out,
                    "    r{} = mora_io_read_line(&g_mora_sys_arena);",
                    dst.0
                );
            }
            IrInstr::Call {
                dst,
                func: callee_name,
                args,
                ret_ty,
                ..
            } => {
                let mut call_args = vec!["pool".to_string(), "depth + 1".to_string()];
                for (r, aty) in args {
                    if uses_sys && type_contains_cow(aty, schema_map) {
                        let _ = writeln!(
                            out,
                            "    mora_mark_shared_{}(&r{});",
                            ir_type_mangle(aty),
                            r.0
                        );
                    }
                    call_args.push(format!("r{}", r.0));
                }
                if *ret_ty == IrType::Void {
                    let _ = writeln!(
                        out,
                        "    mora_fn_{}({});",
                        callee_name,
                        call_args.join(", ")
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "    r{} = mora_fn_{}({});",
                        dst.0,
                        callee_name,
                        call_args.join(", ")
                    );
                }
            }
            IrInstr::ExternCall {
                dst,
                func: callee_name,
                args,
                ret_ty,
            } => {
                let call_args: Vec<String> = args
                    .iter()
                    .map(|(r, ty)| {
                        if uses_autograd {
                            match ty {
                                IrType::F32 => format!("r{}.val", r.0),
                                IrType::Tensor { .. } => format!("r{}.t", r.0),
                                _ => format!("r{}", r.0),
                            }
                        } else {
                            format!("r{}", r.0)
                        }
                    })
                    .collect();
                let call_expr = format!("{}({})", callee_name, call_args.join(", "));
                match ret_ty {
                    IrType::Void => {
                        let _ = writeln!(out, "    {};", call_expr);
                    }
                    IrType::F32 if uses_autograd => {
                        let _ = writeln!(out, "    r{} = mora_ag_float({});", dst.0, call_expr);
                    }
                    IrType::Tensor { .. } if uses_autograd => {
                        let _ = writeln!(out, "    r{} = mora_ag_wrap({});", dst.0, call_expr);
                    }
                    _ => {
                        let _ = writeln!(out, "    r{} = {};", dst.0, call_expr);
                    }
                }
            }
            IrInstr::Print { src, ty } => match ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    printf(\"%lld\\n\", (long long)r{});", src.0);
                }
                IrType::F32 => {
                    let _ = writeln!(
                        out,
                        "    printf(\"%.7g\\n\", (double){});",
                        f_arg(*src)
                    );
                }
                IrType::Bool => {
                    let _ = writeln!(
                        out,
                        "    puts(r{} ? \"true\" : \"false\");",
                        src.0
                    );
                }
                IrType::Str => {
                    let _ = writeln!(out, "    puts(r{});", src.0);
                }
                IrType::ShapeList => {
                    let _ = writeln!(out, "    mora_print_shape(r{});", src.0);
                }
                IrType::Tensor { .. } => {
                    let _ = writeln!(out, "    mora_print_tensor({});", t_arg(*src));
                }
                IrType::List(_) | IrType::Map(_, _) | IrType::Schema(_) | IrType::ProcResult => {
                    let m = ir_type_mangle(ty);
                    let _ = writeln!(
                        out,
                        "    {{ MoraStrBuf _sb; mora_sb_init(&_sb); mora_fmt_{}(&_sb, r{}, false); puts(mora_sb_finish(&g_mora_sys_arena, &_sb)); }}",
                        m, src.0
                    );
                }
                _ => {}
            },
            IrInstr::LoopStart { .. } | IrInstr::LoopEnd { .. } => {}
            IrInstr::Label(l) => {
                let _ = writeln!(out, "L{}:;", l.0);
            }
            IrInstr::Jump(l) => {
                let _ = writeln!(out, "    goto L{};", l.0);
            }
            IrInstr::JumpIfFalse { cond, target } => {
                let _ = writeln!(out, "    if (!r{}) goto L{};", cond.0, target.0);
            }
            IrInstr::Return(Some((r, _))) => {
                let _ = writeln!(out, "    return r{};", r.0);
            }
            IrInstr::Return(None) => {
                let _ = writeln!(out, "    return;");
            }
        }
    }

    let _ = writeln!(out, "}}\n");
}

#[allow(clippy::too_many_arguments)]
fn emit_binary_c(
    out: &mut String,
    dst: crate::ir::Reg,
    op: BinaryOp,
    lhs: crate::ir::Reg,
    rhs: crate::ir::Reg,
    lhs_ty: &IrType,
    rhs_ty: &IrType,
    out_ty: &IrType,
    arena: &str,
    str_arena: &str,
    uses_autograd: bool,
    uses_sys: bool,
    gpu: GpuTarget,
) {
    let ag = if uses_autograd { "mora_ag_" } else { "mora_" };
    match (op, lhs_ty, rhs_ty, out_ty) {
        (BinaryOp::MatMul, IrType::Tensor { .. }, IrType::Tensor { .. }, IrType::Tensor { .. }) => {
            if gpu.is_enabled() && !uses_autograd {
                let _ = writeln!(
                    out,
                    "    r{} = mora_gpu_matmul_tensor({}, r{}, r{});",
                    dst.0, arena, lhs.0, rhs.0
                );
            } else {
                let _ = writeln!(
                    out,
                    "    r{} = {}matmul_tensor({}, r{}, r{});",
                    dst.0, ag, arena, lhs.0, rhs.0
                );
            }
        }
        (BinaryOp::MatMul, IrType::Tensor { .. }, IrType::Tensor { .. }, IrType::F32) => {
            let _ = writeln!(
                out,
                "    r{} = {}matmul_scalar(r{}, r{});",
                dst.0, ag, lhs.0, rhs.0
            );
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::Tensor { .. }, IrType::Tensor { .. }, _) => {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            if gpu.is_enabled() && !uses_autograd {
                let _ = writeln!(
                    out,
                    "    r{} = mora_gpu_broadcast_op({}, r{}, r{}, {});",
                    dst.0, arena, lhs.0, rhs.0, op_id
                );
            } else {
                let _ = writeln!(
                    out,
                    "    r{} = {}broadcast_op({}, r{}, r{}, {});",
                    dst.0, ag, arena, lhs.0, rhs.0, op_id
                );
            }
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::Tensor { .. }, IrType::F32, _) => {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            let _ = writeln!(
                out,
                "    r{} = {}scalar_op({}, r{}, r{}, false, {});",
                dst.0, ag, arena, lhs.0, rhs.0, op_id
            );
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::F32, IrType::Tensor { .. }, _) => {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            let _ = writeln!(
                out,
                "    r{} = {}scalar_op({}, r{}, r{}, true, {});",
                dst.0, ag, arena, rhs.0, lhs.0, op_id
            );
        }
        (op @ (BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div), IrType::F32, IrType::F32, _)
            if uses_autograd =>
        {
            let op_id = match op {
                BinaryOp::Add => 0,
                BinaryOp::Sub => 1,
                BinaryOp::Mul => 2,
                _ => 3,
            };
            let _ = writeln!(
                out,
                "    r{} = mora_ag_scalar_scalar_op(r{}, r{}, {});",
                dst.0, lhs.0, rhs.0, op_id
            );
        }
        (
            op @ (BinaryOp::Eq | BinaryOp::NotEq | BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq),
            IrType::F32,
            IrType::F32,
            _,
        ) if uses_autograd => {
            let c_op = match op {
                BinaryOp::Eq => "==",
                BinaryOp::NotEq => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::LtEq => "<=",
                BinaryOp::Gt => ">",
                _ => ">=",
            };
            let _ = writeln!(out, "    r{} = (r{}.val {} r{}.val);", dst.0, lhs.0, c_op, rhs.0);
        }
        (BinaryOp::Add, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(
                out,
                "    r{} = mora_str_concat({}, r{}, r{});",
                dst.0, str_arena, lhs.0, rhs.0
            );
        }
        (BinaryOp::Eq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) == 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::NotEq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) != 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::Eq, IrType::List(_), IrType::List(_), _)
        | (BinaryOp::Eq, IrType::Map(_, _), IrType::Map(_, _), _)
        | (BinaryOp::Eq, IrType::Schema(_), IrType::Schema(_), _)
        | (BinaryOp::Eq, IrType::ProcResult, IrType::ProcResult, _)
            if uses_sys =>
        {
            let m = ir_type_mangle(lhs_ty);
            let _ = writeln!(out, "    r{} = mora_eq_{}(r{}, r{});", dst.0, m, lhs.0, rhs.0);
        }
        (BinaryOp::NotEq, IrType::List(_), IrType::List(_), _)
        | (BinaryOp::NotEq, IrType::Map(_, _), IrType::Map(_, _), _)
        | (BinaryOp::NotEq, IrType::Schema(_), IrType::Schema(_), _)
        | (BinaryOp::NotEq, IrType::ProcResult, IrType::ProcResult, _)
            if uses_sys =>
        {
            let m = ir_type_mangle(lhs_ty);
            let _ = writeln!(out, "    r{} = !mora_eq_{}(r{}, r{});", dst.0, m, lhs.0, rhs.0);
        }
        (BinaryOp::Lt, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) < 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::LtEq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) <= 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::Gt, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) > 0;", dst.0, lhs.0, rhs.0);
        }
        (BinaryOp::GtEq, IrType::Str, IrType::Str, _) => {
            let _ = writeln!(out, "    r{} = strcmp(r{}, r{}) >= 0;", dst.0, lhs.0, rhs.0);
        }
        _ => {
            let c_op = match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::Mod => "%",
                BinaryOp::Eq => "==",
                BinaryOp::NotEq => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::LtEq => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::GtEq => ">=",
                BinaryOp::And => "&&",
                BinaryOp::Or => "||",
                BinaryOp::MatMul => "*",
            };
            let _ = writeln!(out, "    r{} = (r{} {} r{});", dst.0, lhs.0, c_op, rhs.0);
        }
    }
}

pub fn compile_native(
    source_path: &Path,
    output_path: &Path,
    opts: &NativeBuildOptions,
) -> Result<(), BuildError> {
    let filename = source_path.to_string_lossy().into_owned();
    let (src_file, checked) = crate::check_file(source_path).map_err(BuildError::Diagnostics)?;

    if !opts.shared && !checked.functions.contains_key("main") {
        return Err(BuildError::Diagnostics(vec![Diagnostic {
            code: codes::E0307_UNDEFINED_SYMBOL.to_string(),
            severity: Severity::Error,
            kind: "type".to_string(),
            message: "fungsi 'main()' wajib ada untuk `mora build --native`".to_string(),
            file: filename,
            line: 1,
            col: 1,
            end_col: 1,
            snippet: String::new(),
            help: Some(
                "tambahkan `fn main() { ... }` atau gunakan flag `--shared` untuk library C"
                    .to_string(),
            ),
        }]));
    }

    let mut ir = lower_program(&src_file, &checked).map_err(BuildError::Diagnostics)?;
    if opts.gpu.is_enabled() {
        let _gpu_stats = plan_gpu_offload(&mut ir, opts.gpu);
    }
    let _stats = plan_arenas(&mut ir);
    if let Some(gpu_path) = &opts.emit_gpu {
        if let Some(parent) = gpu_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    BuildError::Io(format!(
                        "gagal membuat direktori GPU '{}': {}",
                        parent.display(),
                        e
                    ))
                })?;
            }
        }
        let target = if opts.gpu.is_enabled() {
            opts.gpu
        } else {
            GpuTarget::from_output_path(gpu_path)
        };
        fs::write(gpu_path, emit_gpu_kernels(&ir, target)).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis kernel GPU ke '{}': {}",
                gpu_path.display(),
                e
            ))
        })?;
    }
    let c_code = emit_c99_with_options(&ir, opts.shared, opts.gpu);

    if let Some(hdr_path) = &opts.emit_header {
        if let Some(parent) = hdr_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    BuildError::Io(format!(
                        "gagal membuat direktori header '{}': {}",
                        parent.display(),
                        e
                    ))
                })?;
            }
        }
        fs::write(hdr_path, emit_c_header(&ir)).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis header C ke '{}': {}",
                hdr_path.display(),
                e
            ))
        })?;
    }

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                BuildError::Io(format!(
                    "gagal membuat direktori '{}': {}",
                    parent.display(),
                    e
                ))
            })?;
        }
    }

    if opts.emit_c_only {
        fs::write(output_path, c_code).map_err(|e| {
            BuildError::Io(format!(
                "gagal menulis C99 ke '{}': {}",
                output_path.display(),
                e
            ))
        })?;
        return Ok(());
    }

    let seq = TMP_C_COUNTER.fetch_add(1, Ordering::Relaxed);
    let ext = match opts.gpu {
        GpuTarget::Cuda => "cu",
        GpuTarget::Metal => "mm",
        _ => "c",
    };
    let tmp_c =
        std::env::temp_dir().join(format!("mora_aot_{}_{}.{}", std::process::id(), seq, ext));
    fs::write(&tmp_c, c_code)
        .map_err(|e| BuildError::Io(format!("gagal menulis file C sementara: {}", e)))?;

    let mut cmd = match opts.gpu {
        GpuTarget::Cuda => {
            let mut c = Command::new("nvcc");
            c.arg("-O3");
            if opts.shared {
                c.arg("-Xcompiler").arg("-fPIC").arg("-shared");
            }
            c
        }
        GpuTarget::Metal => {
            let mut c = Command::new("clang++");
            c.arg("-ObjC++")
                .arg("-O3")
                .arg("-framework")
                .arg("Metal")
                .arg("-framework")
                .arg("Foundation");
            if opts.shared {
                c.arg("-shared").arg("-fPIC");
            }
            c
        }
        _ => {
            let mut c = Command::new("cc");
            c.arg("-std=c99").arg("-O3").arg("-pthread");
            if !opts.portable {
                c.arg("-march=native");
            }
            if opts.shared {
                c.arg("-shared").arg("-fPIC");
            }
            c
        }
    };
    cmd.arg("-o").arg(output_path).arg(&tmp_c);
    for link in &opts.links {
        if link.starts_with('-')
            || link.ends_with(".c")
            || link.ends_with(".o")
            || link.ends_with(".a")
            || link.ends_with(".so")
        {
            cmd.arg(link);
        } else {
            cmd.arg(format!("-l{}", link));
        }
    }
    cmd.arg("-lm");
    #[cfg(not(target_os = "windows"))]
    if matches!(opts.gpu, GpuTarget::Auto | GpuTarget::Vulkan) {
        cmd.arg("-ldl");
    }
    let status = cmd.output();

    let _ = fs::remove_file(&tmp_c);

    match status {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(BuildError::Io(format!(
            "kompilasi {} gagal (exit {:?}): {}",
            if matches!(opts.gpu, GpuTarget::Cuda) {
                "CUDA"
            } else if matches!(opts.gpu, GpuTarget::Metal) {
                "Metal"
            } else {
                "C99"
            },
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        ))),
        Err(e) => {
            let hint = match opts.gpu {
                GpuTarget::Cuda => {
                    "gagal menjalankan `nvcc` (gunakan `--emit-c --gpu=cuda` / `--emit-gpu out.cu` atau `--gpu=vulkan`)"
                }
                GpuTarget::Metal => {
                    "gagal menjalankan `clang++` Metal SDK (gunakan `--emit-c --gpu=metal` / `--emit-gpu out.metal` di macOS, atau `--gpu=vulkan`)"
                }
                _ => "gagal menjalankan compiler C (`cc`)",
            };
            Err(BuildError::Io(format!("{}: {}", hint, e)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_source;

    #[test]
    fn emit_c99_for_linear_relu_and_loop_mlp() {
        let code = r#"
fn linear_relu(x: f32[Batch, 512], w: f32[512, 256], b: f32[256]) -> f32[Batch, 256] {
    let hidden = x @ w + b
    return relu(hidden)
}

fn main() {
    let x = zeros(4, 512)
    let w = rand(512, 256)
    let b = zeros(256)
    for step in 0..5 {
        let out = linear_relu(x, w, b)
        print(out.shape)
    }
}
"#;
        let src = SourceFile::new("test.mr", code);
        let checked = check_source("test.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _stats = plan_arenas(&mut ir);
        let c = emit_c99(&ir);

        assert!(c.contains("MoraArenaPool"));
        assert!(c.contains("mora_arena_mark("));
        assert!(c.contains("mora_arena_reset("));
        assert!(c.contains("mora_tensor_promote("));
        assert!(c.contains("mora_matmul_tensor("));
        assert!(c.contains("mora_broadcast_op("));
        assert!(c.contains("mora_fn_linear_relu("));
        assert!(c.contains("int main(void)"));
        assert!(c.contains("__AVX2__"));
    }

    #[test]
    fn emit_shared_header_extern_c_and_simd_ops() {
        let code = r#"
extern fn c_helper(a: f32, b: f32) -> f32

fn dense_ops(x: f32[Batch, 8], w: f32[8, 4], b: f32[4]) -> f32[Batch, 4] {
    let wt = transpose(w)
    let _wt_check = x @ transpose(wt)
    let act = tanh(sigmoid(x @ w + b))
    return softmax(act)
}

fn calc(a: f32, b: f32) -> f32 {
    return c_helper(a, b) + mean(ones(2, 2))
}
"#;
        let src = SourceFile::new("lib.mr", code);
        let checked = check_source("lib.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let _ = plan_arenas(&mut ir);

        let c_shared = emit_c99_with_mode(&ir, true);
        assert!(!c_shared.contains("int main(void)"));
        assert!(c_shared.contains("extern float c_helper(float arg_0, float arg_1);"));
        assert!(c_shared.contains("MORA_EXPORT MoraTensor mora_dense_ops("));
        assert!(c_shared.contains("MORA_EXPORT float mora_calc("));
        assert!(c_shared.contains("MORA_EXPORT MoraTensor mora_tensor_view("));
        assert!(c_shared.contains("MORA_EXPORT void mora_free_tensor("));
        assert!(c_shared.contains("mora_tensor_transpose("));
        assert!(c_shared.contains("mora_tensor_softmax("));

        let hdr = emit_c_header(&ir);
        assert!(hdr.contains("#ifndef MORA_EXPORTS_H"));
        assert!(hdr.contains("MoraTensor mora_dense_ops("));
        assert!(hdr.contains("float mora_calc(float p_0, float p_1);"));
    }

    #[test]
    fn emit_gguf_and_transformer_and_multicore_c99() {
        let no_gguf = r#"
fn step(x: f32[4], w: f32[4], tbl: f32[2, 4], kc: f32[4, 4], vc: f32[4, 4]) -> f32[4] {
    let e = embed(tbl, 0)
    let n = rmsnorm(x + e, w, 0.00001)
    let r = rope(silu(n), 0, 10000.0)
    let kc2 = cache_write(kc, 0, r)
    let vc2 = cache_write(vc, 0, n)
    return kv_attention(r, kc2, vc2, 1)
}
fn main() {
    let a = ones(32, 32)
    let c = a @ a
    let q = ones(2, 4)
    let ca = causal_attention(q, q, q)
    print(c.shape)
    print(ca.shape)
}
"#;
        let src0 = SourceFile::new("no_gguf.mr", no_gguf);
        let chk0 = check_source("no_gguf.mr", no_gguf).unwrap();
        let mut ir0 = lower_program(&src0, &chk0).unwrap();
        let _ = plan_arenas(&mut ir0);
        let c0 = emit_c99(&ir0);
        assert!(c0.contains("pthread_create"));
        assert!(c0.contains("MORA_NUM_THREADS"));
        assert!(c0.contains("mora_tensor_rmsnorm("));
        assert!(c0.contains("mora_tensor_rope("));
        assert!(c0.contains("mora_tensor_kv_attention("));
        assert!(c0.contains("mora_tensor_causal_attention("));
        assert!(!c0.contains("mora_gguf_load("));

        let with_gguf = r#"
fn main() {
    let p = env.get_or("MORA_TEST_GGUF", "missing.gguf")
    let arch = gguf.meta(p, "general.architecture")
    let w: f32[4, 8] = gguf.load(p, "w")
    print(arch)
    print(w.shape)
}
"#;
        let src1 = SourceFile::new("with_gguf.mr", with_gguf);
        let chk1 = check_source("with_gguf.mr", with_gguf).unwrap();
        let mut ir1 = lower_program(&src1, &chk1).unwrap();
        let _ = plan_arenas(&mut ir1);
        let c1 = emit_c99(&ir1);
        assert!(c1.contains("mora_env_get_or("));
        assert!(c1.contains("mora_gguf_meta("));
        assert!(c1.contains("mora_gguf_load("));
        assert!(c1.contains("mora_assert_tensor_shape("));
        assert!(!c1.contains("mora_ag_"));
        assert!(!c0.contains("mora_ag_"));
    }

    #[test]
    fn emit_autograd_c99_for_xor_training() {
        let code = include_str!("../examples/train_xor.mr");
        let src = SourceFile::new("examples/train_xor.mr", code);
        let chk = check_source("examples/train_xor.mr", code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("mora_ag_reset("));
        assert!(c.contains("mora_ag_track("));
        assert!(c.contains("mora_ag_backward("));
        assert!(c.contains("mora_ag_grad("));
        assert!(c.contains("mora_ag_detach("));
        assert!(c.contains("mora_tensor_from_const("));
    }

    #[test]
    fn emit_sys_c99_for_str_list_for_in_and_topo_schemas() {
        let pure_num = include_str!("../examples/linear_relu.mr");
        let src_num = SourceFile::new("examples/linear_relu.mr", pure_num);
        let chk_num = check_source("examples/linear_relu.mr", pure_num).unwrap();
        let mut ir_num = lower_program(&src_num, &chk_num).unwrap();
        let _ = plan_arenas(&mut ir_num);
        let c_num = emit_c99(&ir_num);
        assert!(!c_num.contains("MoraListBuf"));
        assert!(!c_num.contains("g_mora_sys_arena"));

        let sys_code = r#"
schema Program {
    tokens: list[Token]
    meta: Meta
}
schema Meta {
    label: str
    count: i64
}
schema Token {
    kind: str
    lexeme: str
}
fn main() {
    var prog = Program { tokens: [], meta: Meta { label: "v1", count: 0 } }
    prog.tokens.push(Token { kind: "KW", lexeme: "fn" })
    prog.tokens[0].lexeme = "let"
    let parts: list[str] = str.split("a,b", ",")
    let joined: str = str.join(parts, "-")
    let ch: str = str.from_byte(str.byte_at(joined, 0))
    for tok in prog.tokens {
        print(tok)
    }
    print(ch)
}
"#;
        let src = SourceFile::new("sys_test.mr", sys_code);
        let chk = check_source("sys_test.mr", sys_code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        let pos_meta = c.find("typedef struct MoraSchema_Meta").unwrap();
        let pos_tok = c.find("typedef struct MoraSchema_Token").unwrap();
        let pos_prog = c.find("typedef struct MoraSchema_Program").unwrap();
        assert!(pos_meta < pos_prog && pos_tok < pos_prog);
        assert!(c.contains("mora_str_split("));
        assert!(c.contains("mora_str_join("));
        assert!(c.contains("mora_list_push_raw("));
        assert!(c.contains("mora_sys_free();"));
        assert!(!c.contains(" = mora_map_new("));
        assert!(!c.contains("mora_proc_run("));
        assert!(c.contains("int main(void)"));
    }

    #[test]
    fn emit_os_and_map_c99_conditional_and_clean() {
        let pure_num = include_str!("../examples/linear_relu.mr");
        let src_num = SourceFile::new("examples/linear_relu.mr", pure_num);
        let chk_num = check_source("examples/linear_relu.mr", pure_num).unwrap();
        let mut ir_num = lower_program(&src_num, &chk_num).unwrap();
        let _ = plan_arenas(&mut ir_num);
        let c_num = emit_c99(&ir_num);
        assert!(!c_num.contains("MoraMapBuf"));
        assert!(!c_num.contains("mora_proc_run"));
        assert!(c_num.contains("int main(void)"));

        let os_code = r#"
fn main() {
    var m: map[str, i64] = { "b": 2, "a": 1 }
    m["c"] = 3
    let args: list[str] = os.args()
    if fs.exists(".") {
        io.eprint("ok")
    }
    let res: ProcResult = proc.run("echo", ["hi"])
    print(m)
    print(args.len())
    print(res.status)
    if false {
        os.exit(1)
    }
}
"#;
        let src = SourceFile::new("os_map_test.mr", os_code);
        let chk = check_source("os_map_test.mr", os_code).unwrap();
        let mut ir = lower_program(&src, &chk).unwrap();
        let _ = plan_arenas(&mut ir);
        let c = emit_c99(&ir);
        assert!(c.contains("MoraMapBuf"));
        assert!(c.contains("mora_proc_run("));
        assert!(c.contains("int main(int argc, char **argv)"));
        assert!(c.contains("mora_fs_exists("));
        assert!(c.contains("mora_sys_free();"));
    }
}
