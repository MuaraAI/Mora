static uint64_t g_mora_rng_seq = 1;

static size_t mora_align32(size_t n) {
    return (n + 31u) & ~(size_t)31u;
}

#ifndef MORA_INITIAL_SLAB_BYTES
#define MORA_INITIAL_SLAB_BYTES (4u * 1024u)
#endif
#ifndef MORA_MAX_SLAB_BYTES
#define MORA_MAX_SLAB_BYTES (4u * 1024u * 1024u)
#endif

static void mora_arena_add_slab(MoraArena *a, size_t min_cap) {
    size_t cap = (size_t)MORA_INITIAL_SLAB_BYTES;
    for (size_t i = 0; i < a->num_slabs && cap < (size_t)MORA_MAX_SLAB_BYTES; i++) {
        cap = (cap <= (size_t)MORA_MAX_SLAB_BYTES / 4u)
            ? (cap * 4u)
            : (size_t)MORA_MAX_SLAB_BYTES;
    }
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

MORA_RT_API void *mora_arena_alloc(MoraArena *a, size_t bytes) {
    size_t size = bytes == 0 ? 32 : mora_align32(bytes);
    if (a->use_lock) mora_rt_mutex_lock(&a->lock);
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
            if (a->use_lock) mora_rt_mutex_unlock(&a->lock);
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

MORA_RT_API MoraMark mora_arena_mark(MoraArena *a) {
    if (a->use_lock) mora_rt_mutex_lock(&a->lock);
    MoraMark m;
    if (a->num_slabs == 0) {
        m.slab_idx = 0;
        m.used = 0;
    } else {
        m.slab_idx = a->cur_slab;
        m.used = a->slabs[a->cur_slab].used;
    }
    if (a->use_lock) mora_rt_mutex_unlock(&a->lock);
    return m;
}

MORA_RT_API void mora_arena_reset(MoraArena *a, MoraMark m) {
    if (a->use_lock) mora_rt_mutex_lock(&a->lock);
    if (a->num_slabs == 0 || m.slab_idx >= a->num_slabs) {
        if (a->use_lock) mora_rt_mutex_unlock(&a->lock);
        return;
    }
    size_t write_idx = m.slab_idx + 1u;
    size_t kept_spares = 0u;
    size_t max_regular_cap = (size_t)MORA_MAX_SLAB_BYTES + 31u;
    for (size_t i = m.slab_idx + 1u; i < a->num_slabs; i++) {
        MoraSlab sl = a->slabs[i];
        if (kept_spares < 2u && sl.cap <= max_regular_cap) {
            sl.used = 0u;
            a->slabs[write_idx++] = sl;
            kept_spares++;
        } else {
            free(sl.buf);
        }
    }
    a->num_slabs = write_idx;
    a->cur_slab = m.slab_idx;
    a->slabs[m.slab_idx].used = m.used;
    if (a->use_lock) mora_rt_mutex_unlock(&a->lock);
}

MORA_RT_API MoraArena *mora_pool_get(MoraArenaPool *p, size_t depth) {
    if (depth >= p->cap) {
        size_t new_cap = p->cap == 0 ? 16 : p->cap * 2;
        while (new_cap <= depth) new_cap *= 2;
        MoraArena *na = (MoraArena *)realloc(p->arenas, new_cap * sizeof(MoraArena));
        if (!na) { fprintf(stderr, "mora native OOM (arena pool)\n"); exit(1); }
        for (size_t i = p->cap; i < new_cap; i++) {
            memset(&na[i], 0, sizeof(MoraArena));
        }
        p->arenas = na;
        p->cap = new_cap;
    }
    return &p->arenas[depth];
}

MORA_RT_API void mora_pool_free(MoraArenaPool *p) {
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

static uint64_t mora_splitmix64(uint64_t *state) {
    *state += 0x9E3779B97F4A7C15ULL;
    uint64_t z = *state;
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ULL;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBULL;
    return z ^ (z >> 31);
}

MORA_RT_API MoraTensor mora_tensor_alloc(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t;
    t.rank = rank;
    size_t total = 1;
    for (size_t i = 0; i < rank; i++) {
        if (dims[i] < 0) {
            fprintf(stderr, "error[E0402]: dimensi tensor negatif: %lld\n", (long long)dims[i]);
            exit(1);
        }
        t.dims[i] = dims[i];
        size_t d = (size_t)dims[i];
        if (d != 0 && total > (SIZE_MAX / sizeof(float)) / d) {
            fprintf(stderr, "error[E0402]: ukuran tensor overflow\n");
            exit(1);
        }
        total *= d;
    }
    for (size_t i = rank; i < 8; i++) t.dims[i] = 0;
    t.len = total;
    if (total > SIZE_MAX / sizeof(float)) {
        fprintf(stderr, "error[E0402]: ukuran tensor overflow\n");
        exit(1);
    }
    t.data = (float *)mora_arena_alloc(a, total * sizeof(float));
    return t;
}

MORA_RT_API MoraTensor mora_zeros(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    if (t.len > 0) memset(t.data, 0, t.len * sizeof(float));
    return t;
}

MORA_RT_API MoraTensor mora_ones(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    float * MORA_RESTRICT po = t.data;
    for (size_t i = 0; i < t.len; i++) po[i] = 1.0f;
    return t;
}

MORA_RT_API MoraTensor mora_rand(MoraArena *a, size_t rank, const int64_t *dims) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    uint64_t seed = ((uint64_t)time(NULL)) ^ (g_mora_rng_seq++ * 0x9E3779B97F4A7C15ULL);
    for (size_t i = 0; i < t.len; i++) {
        uint64_t bits = mora_splitmix64(&seed) >> 40;
        t.data[i] = (float)bits / (float)(1U << 24);
    }
    return t;
}

MORA_RT_API MoraTensor mora_tensor_from_const(MoraArena *a, size_t rank, const int64_t *dims, size_t len, const float *src_data) {
    MoraTensor t = mora_tensor_alloc(a, rank, dims);
    if (len > 0 && src_data) memcpy(t.data, src_data, len * sizeof(float));
    return t;
}

MORA_RT_API MoraTensor mora_tensor_promote(MoraArena *caller, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(caller, src.rank, src.dims);
    if (src.len > 0) memcpy(out.data, src.data, src.len * sizeof(float));
    return out;
}

MORA_RT_API const char *mora_str_promote(MoraArena *caller, const char *src) {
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

MORA_RT_API MoraTensor mora_tensor_neg(MoraArena *a, MoraTensor src) {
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

MORA_RT_API MoraTensor mora_tensor_relu(MoraArena *a, MoraTensor src) {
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

MORA_RT_API MoraTensor mora_tensor_transpose(MoraArena *a, MoraTensor src) {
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

MORA_RT_API MoraTensor mora_tensor_reshape(MoraArena *a, MoraTensor src, size_t rank, const int64_t *dims) {
    if (rank == 0 || rank > 8) {
        fprintf(stderr, "error[E0402]: reshape rank %zu tidak didukung\n", rank);
        exit(1);
    }
    size_t prod = 1;
    for (size_t i = 0; i < rank; i++) {
        if (dims[i] <= 0) {
            fprintf(stderr, "error[E0402]: dimensi reshape harus > 0\n");
            exit(1);
        }
        prod *= (size_t)dims[i];
    }
    if (prod != src.len) {
        fprintf(stderr, "error[E0402]: reshape jumlah elemen %zu != %zu\n", src.len, prod);
        exit(1);
    }
    MoraTensor out = mora_tensor_alloc(a, rank, dims);
    memcpy(out.data, src.data, src.len * sizeof(float));
    return out;
}

MORA_RT_API MoraTensor mora_tensor_permute(MoraArena *a, MoraTensor src, size_t rank, const int64_t *axes) {
    if (rank != src.rank || rank > 8) {
        fprintf(stderr, "error[E0402]: permute rank %zu != %zu\n", rank, src.rank);
        exit(1);
    }
    int seen[8] = {0};
    int64_t out_dims[8] = {0};
    for (size_t i = 0; i < rank; i++) {
        int64_t ax = axes[i];
        if (ax < 0 || (size_t)ax >= rank || seen[ax]) {
            fprintf(stderr, "error[E0402]: sumbu permute tidak valid\n");
            exit(1);
        }
        seen[ax] = 1;
        out_dims[i] = src.dims[ax];
    }
    size_t in_strides[8] = {0};
    size_t out_strides[8] = {0};
    size_t si = 1, so = 1;
    for (size_t i = rank; i-- > 0;) {
        in_strides[i] = si;
        si *= (size_t)src.dims[i];
        out_strides[i] = so;
        so *= (size_t)out_dims[i];
    }
    MoraTensor out = mora_tensor_alloc(a, rank, out_dims);
    for (size_t oi = 0; oi < out.len; oi++) {
        size_t rem = oi;
        size_t ii = 0;
        for (size_t d = 0; d < rank; d++) {
            size_t coord = rem / out_strides[d];
            rem %= out_strides[d];
            ii += coord * in_strides[axes[d]];
        }
        out.data[oi] = src.data[ii];
    }
    return out;
}

MORA_RT_API MoraTensor mora_tensor_concat(MoraArena *a, MoraTensor ta, MoraTensor tb, int64_t axis) {
    if (ta.rank != tb.rank || axis < 0 || (size_t)axis >= ta.rank) {
        fprintf(stderr, "error[E0402]: concat rank/axis tidak cocok\n");
        exit(1);
    }
    size_t ax = (size_t)axis;
    int64_t out_dims[8] = {0};
    for (size_t d = 0; d < ta.rank; d++) {
        if (d == ax) {
            out_dims[d] = ta.dims[d] + tb.dims[d];
        } else {
            if (ta.dims[d] != tb.dims[d]) {
                fprintf(stderr, "error[E0402]: concat dimensi tidak cocok\n");
                exit(1);
            }
            out_dims[d] = ta.dims[d];
        }
    }
    size_t outer = 1, inner = 1;
    for (size_t d = 0; d < ax; d++) outer *= (size_t)ta.dims[d];
    for (size_t d = ax + 1; d < ta.rank; d++) inner *= (size_t)ta.dims[d];
    size_t ac = (size_t)ta.dims[ax] * inner;
    size_t bc = (size_t)tb.dims[ax] * inner;
    MoraTensor out = mora_tensor_alloc(a, ta.rank, out_dims);
    for (size_t o = 0; o < outer; o++) {
        memcpy(out.data + o * (ac + bc), ta.data + o * ac, ac * sizeof(float));
        memcpy(out.data + o * (ac + bc) + ac, tb.data + o * bc, bc * sizeof(float));
    }
    return out;
}

MORA_RT_API MoraTensor mora_tensor_exp(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) po[i] = expf(ps[i]);
    return out;
}

MORA_RT_API MoraTensor mora_tensor_log(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) po[i] = logf(ps[i]);
    return out;
}

MORA_RT_API MoraTensor mora_tensor_sigmoid(MoraArena *a, MoraTensor src) {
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

MORA_RT_API MoraTensor mora_tensor_tanh(MoraArena *a, MoraTensor src) {
    MoraTensor out = mora_tensor_alloc(a, src.rank, src.dims);
    const float * MORA_RESTRICT ps = src.data;
    float * MORA_RESTRICT po = out.data;
    for (size_t i = 0; i < src.len; i++) po[i] = tanhf(ps[i]);
    return out;
}

MORA_RT_API MoraTensor mora_tensor_softmax(MoraArena *a, MoraTensor src) {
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

MORA_RT_API MoraTensor mora_tensor_silu(MoraArena *a, MoraTensor src) {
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

MORA_RT_API MoraTensor mora_tensor_rmsnorm(MoraArena *a, MoraTensor x, MoraTensor weight, float eps) {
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

MORA_RT_API MoraTensor mora_tensor_embed(MoraArena *a, MoraTensor table, int64_t id) {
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

MORA_RT_API MoraTensor mora_tensor_rope(MoraArena *a, MoraTensor x, int64_t pos, float theta_base) {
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

MORA_RT_API MoraTensor mora_tensor_cache_write(MoraArena *a, MoraTensor cache, int64_t pos, MoraTensor row) {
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

MORA_RT_API MoraTensor mora_tensor_kv_attention(MoraArena *a, MoraTensor q, MoraTensor k_cache, MoraTensor v_cache, int64_t kv_len) {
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

MORA_RT_API MoraTensor mora_tensor_causal_attention(MoraArena *a, MoraTensor q, MoraTensor k, MoraTensor v) {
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

MORA_RT_API float mora_tensor_sum(MoraTensor src) {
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

MORA_RT_API float mora_tensor_mean(MoraTensor src) {
    if (src.len == 0) {
        fprintf(stderr, "error[E0401]: mean dipanggil pada tensor kosong (panjang 0)\n");
        exit(1);
    }
    return mora_tensor_sum(src) / (float)src.len;
}

MORA_RT_API float mora_tensor_mse_loss(MoraTensor pred, MoraTensor target) {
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

MORA_RT_API float mora_tensor_cross_entropy(MoraTensor logits, MoraTensor targets) {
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

MORA_RT_API int64_t mora_tensor_argmax(MoraTensor src) {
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

MORA_RT_API MoraShape mora_tensor_shape(MoraTensor src) {
    MoraShape s;
    s.len = src.rank;
    for (size_t i = 0; i < src.rank; i++) s.dims[i] = src.dims[i];
    for (size_t i = src.rank; i < 8; i++) s.dims[i] = 0;
    return s;
}

MORA_RT_API int64_t mora_shape_index(MoraShape s, int64_t idx) {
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

MORA_RT_API MoraTensor mora_scalar_op(MoraArena *a, MoraTensor t, float s, bool scalar_left, int op) {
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

MORA_RT_API void mora_compute_bcast_strides(const int64_t *dims, size_t rank, size_t max_rank, size_t *out_strides) {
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

MORA_RT_API MoraTensor mora_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op) {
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

#if defined(_WIN32)
static INIT_ONCE g_mora_cpus_once = INIT_ONCE_STATIC_INIT;
static long g_mora_online_cpus = 1;

static BOOL CALLBACK mora_init_online_cpus_win32(PINIT_ONCE once, PVOID param, PVOID *ctx) {
    (void)once; (void)param; (void)ctx;
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    if (si.dwNumberOfProcessors >= 1u) {
        g_mora_online_cpus = (long)si.dwNumberOfProcessors;
    }
    return TRUE;
}
#else
static pthread_once_t g_mora_cpus_once = PTHREAD_ONCE_INIT;
static long g_mora_online_cpus = 1;

static void mora_init_online_cpus(void) {
#ifdef _SC_NPROCESSORS_ONLN
    long cpus = sysconf(_SC_NPROCESSORS_ONLN);
    if (cpus >= 1) g_mora_online_cpus = cpus;
#endif
}
#endif

static size_t mora_num_threads(void) {
    const char *env = getenv("MORA_NUM_THREADS");
    if (env && env[0] != '\0') {
        char *end = NULL;
        long v = strtol(env, &end, 10);
        if (end != env && v >= 1) {
            return v > 32 ? 32u : (size_t)v;
        }
    }
#if defined(_WIN32)
    InitOnceExecuteOnce(&g_mora_cpus_once, mora_init_online_cpus_win32, NULL, NULL);
#else
    pthread_once(&g_mora_cpus_once, mora_init_online_cpus);
#endif
    if (g_mora_online_cpus >= 1) {
        return g_mora_online_cpus > 32 ? 32u : (size_t)g_mora_online_cpus;
    }
    return 1u;
}

#if defined(__AVX2__)
static void mora_gemm_micro_6x16_avx2(
    const float * MORA_RESTRICT pa,
    const float * MORA_RESTRICT pb,
    float * MORA_RESTRICT pc,
    size_t k,
    size_t n,
    size_t p_start,
    size_t p_end,
    size_t i0,
    size_t j0
) {
    float *c0 = pc + (i0 + 0u) * n + j0;
    float *c1 = pc + (i0 + 1u) * n + j0;
    float *c2 = pc + (i0 + 2u) * n + j0;
    float *c3 = pc + (i0 + 3u) * n + j0;
    float *c4 = pc + (i0 + 4u) * n + j0;
    float *c5 = pc + (i0 + 5u) * n + j0;

    __m256 c00 = _mm256_loadu_ps(c0), c01 = _mm256_loadu_ps(c0 + 8);
    __m256 c10 = _mm256_loadu_ps(c1), c11 = _mm256_loadu_ps(c1 + 8);
    __m256 c20 = _mm256_loadu_ps(c2), c21 = _mm256_loadu_ps(c2 + 8);
    __m256 c30 = _mm256_loadu_ps(c3), c31 = _mm256_loadu_ps(c3 + 8);
    __m256 c40 = _mm256_loadu_ps(c4), c41 = _mm256_loadu_ps(c4 + 8);
    __m256 c50 = _mm256_loadu_ps(c5), c51 = _mm256_loadu_ps(c5 + 8);

    const float *a0 = pa + (i0 + 0u) * k;
    const float *a1 = pa + (i0 + 1u) * k;
    const float *a2 = pa + (i0 + 2u) * k;
    const float *a3 = pa + (i0 + 3u) * k;
    const float *a4 = pa + (i0 + 4u) * k;
    const float *a5 = pa + (i0 + 5u) * k;

    for (size_t p = p_start; p < p_end; p++) {
        const float *bp = pb + p * n + j0;
        __m256 b0 = _mm256_loadu_ps(bp);
        __m256 b1 = _mm256_loadu_ps(bp + 8);

        __m256 va0 = _mm256_set1_ps(a0[p]);
        __m256 va1 = _mm256_set1_ps(a1[p]);
        __m256 va2 = _mm256_set1_ps(a2[p]);
        __m256 va3 = _mm256_set1_ps(a3[p]);
        __m256 va4 = _mm256_set1_ps(a4[p]);
        __m256 va5 = _mm256_set1_ps(a5[p]);

#if defined(__FMA__)
        c00 = _mm256_fmadd_ps(va0, b0, c00); c01 = _mm256_fmadd_ps(va0, b1, c01);
        c10 = _mm256_fmadd_ps(va1, b0, c10); c11 = _mm256_fmadd_ps(va1, b1, c11);
        c20 = _mm256_fmadd_ps(va2, b0, c20); c21 = _mm256_fmadd_ps(va2, b1, c21);
        c30 = _mm256_fmadd_ps(va3, b0, c30); c31 = _mm256_fmadd_ps(va3, b1, c31);
        c40 = _mm256_fmadd_ps(va4, b0, c40); c41 = _mm256_fmadd_ps(va4, b1, c41);
        c50 = _mm256_fmadd_ps(va5, b0, c50); c51 = _mm256_fmadd_ps(va5, b1, c51);
#else
        c00 = _mm256_add_ps(c00, _mm256_mul_ps(va0, b0)); c01 = _mm256_add_ps(c01, _mm256_mul_ps(va0, b1));
        c10 = _mm256_add_ps(c10, _mm256_mul_ps(va1, b0)); c11 = _mm256_add_ps(c11, _mm256_mul_ps(va1, b1));
        c20 = _mm256_add_ps(c20, _mm256_mul_ps(va2, b0)); c21 = _mm256_add_ps(c21, _mm256_mul_ps(va2, b1));
        c30 = _mm256_add_ps(c30, _mm256_mul_ps(va3, b0)); c31 = _mm256_add_ps(c31, _mm256_mul_ps(va3, b1));
        c40 = _mm256_add_ps(c40, _mm256_mul_ps(va4, b0)); c41 = _mm256_add_ps(c41, _mm256_mul_ps(va4, b1));
        c50 = _mm256_add_ps(c50, _mm256_mul_ps(va5, b0)); c51 = _mm256_add_ps(c51, _mm256_mul_ps(va5, b1));
#endif
    }

    _mm256_storeu_ps(c0, c00); _mm256_storeu_ps(c0 + 8, c01);
    _mm256_storeu_ps(c1, c10); _mm256_storeu_ps(c1 + 8, c11);
    _mm256_storeu_ps(c2, c20); _mm256_storeu_ps(c2 + 8, c21);
    _mm256_storeu_ps(c3, c30); _mm256_storeu_ps(c3 + 8, c31);
    _mm256_storeu_ps(c4, c40); _mm256_storeu_ps(c4 + 8, c41);
    _mm256_storeu_ps(c5, c50); _mm256_storeu_ps(c5 + 8, c51);
}
#endif

static void mora_matmul_2d_stripe(const MoraMatmulTask *task) {
    const float * MORA_RESTRICT pa = task->pa;
    const float * MORA_RESTRICT pb = task->pb;
    float * MORA_RESTRICT pc = task->pc;
    size_t k = task->k, n = task->n;
    const size_t BM = 48, BK = 64, BN = 64;
    for (size_t ii = task->row_start; ii < task->row_end; ii += BM) {
        size_t i_end = ii + BM < task->row_end ? ii + BM : task->row_end;
        for (size_t pp = 0; pp < k; pp += BK) {
            size_t p_end = pp + BK < k ? pp + BK : k;
            for (size_t jj = 0; jj < n; jj += BN) {
                size_t j_end = jj + BN < n ? jj + BN : n;
#if defined(__AVX2__)
                size_t i = ii;
                for (; i + 6u <= i_end; i += 6u) {
                    size_t j = jj;
                    for (; j + 16u <= j_end; j += 16u) {
                        mora_gemm_micro_6x16_avx2(pa, pb, pc, k, n, pp, p_end, i, j);
                    }
                    if (j < j_end) {
                        size_t nj_rem = j_end - j;
                        for (size_t r = 0; r < 6u; r++) {
                            float * MORA_RESTRICT row_c = pc + (i + r) * n + j;
                            for (size_t p = pp; p < p_end; p++) {
                                mora_vec_fma_scalar(row_c, pb + p * n + j, pa[(i + r) * k + p], nj_rem);
                            }
                        }
                    }
                }
                size_t nj = j_end - jj;
                for (; i < i_end; i++) {
                    float * MORA_RESTRICT row_c = pc + i * n + jj;
                    for (size_t p = pp; p < p_end; p++) {
                        mora_vec_fma_scalar(row_c, pb + p * n + jj, pa[i * k + p], nj);
                    }
                }
#else
                size_t nj = j_end - jj;
                for (size_t i = ii; i < i_end; i++) {
                    float * MORA_RESTRICT row_c = pc + i * n + jj;
                    for (size_t p = pp; p < p_end; p++) {
                        mora_vec_fma_scalar(row_c, pb + p * n + jj, pa[i * k + p], nj);
                    }
                }
#endif
            }
        }
    }
}

#if defined(_WIN32)
static unsigned __stdcall mora_matmul_worker_win32(void *arg) {
    mora_matmul_2d_stripe((const MoraMatmulTask *)arg);
    return 0u;
}
#else
static void *mora_matmul_worker(void *arg) {
    mora_matmul_2d_stripe((const MoraMatmulTask *)arg);
    return NULL;
}
#endif

MORA_RT_API MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs) {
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
#if defined(_WIN32)
        HANDLE tids[32];
        for (size_t t = 0; t + 1u < threads; t++) {
            uintptr_t h = _beginthreadex(NULL, 0u, mora_matmul_worker_win32, &tasks[t], 0u, NULL);
            if (h != 0u) {
                tids[t] = (HANDLE)h;
                spawned[t] = true;
            } else {
                tids[t] = NULL;
                mora_matmul_2d_stripe(&tasks[t]);
            }
        }
        mora_matmul_2d_stripe(&tasks[threads - 1u]);
        for (size_t t = 0; t + 1u < threads; t++) {
            if (spawned[t]) {
                WaitForSingleObject(tids[t], INFINITE);
                CloseHandle(tids[t]);
            }
        }
#else
        pthread_t tids[32];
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
#endif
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

MORA_RT_API float mora_matmul_scalar(MoraTensor lhs, MoraTensor rhs) {
    if (lhs.rank != 1 || rhs.rank != 1 || lhs.dims[0] != rhs.dims[0]) {
        fprintf(stderr, "error[E0402]: dot product mismatch\n"); exit(1);
    }
    return mora_vec_dot(lhs.data, rhs.data, lhs.len);
}

MORA_RT_API const char *mora_str_concat(MoraArena *a, const char *x, const char *y) {
    size_t lx = strlen(x), ly = strlen(y);
    char *buf = (char *)mora_arena_alloc(a, lx + ly + 1);
    memcpy(buf, x, lx);
    memcpy(buf + lx, y, ly);
    buf[lx + ly] = '\0';
    return buf;
}

MORA_RT_API const char *mora_i64_to_str(MoraArena *a, int64_t v) {
    char *buf = (char *)mora_arena_alloc(a, 32);
    snprintf(buf, 32, "%lld", (long long)v);
    return buf;
}

MORA_RT_API const char *mora_f32_to_str(MoraArena *a, float v) {
    char *buf = (char *)mora_arena_alloc(a, 32);
    snprintf(buf, 32, "%.7g", (double)v);
    return buf;
}

MORA_RT_API const char *mora_f64_to_str(MoraArena *a, double v) {
    char *buf = (char *)mora_arena_alloc(a, 48);
    snprintf(buf, 48, "%.16g", v);
    return buf;
}

MORA_RT_API const char *mora_shape_to_str(MoraArena *a, MoraShape s) {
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

MORA_RT_API void mora_print_shape(MoraShape s) {
    putchar('[');
    for (size_t i = 0; i < s.len; i++) {
        if (i > 0) printf(", ");
        printf("%lld", (long long)s.dims[i]);
    }
    puts("]");
}

MORA_RT_API void mora_print_tensor(MoraTensor t) {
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

MORA_RT_API const char *mora_env_get(MoraArena *a, const char *key) {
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

MORA_RT_API const char *mora_env_get_or(MoraArena *a, const char *key, const char *def) {
    const char *val = getenv(key);
    const char *src = val ? val : def;
    size_t n = strlen(src);
    char *buf = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(buf, src, n + 1u);
    return buf;
}

MORA_RT_API void mora_assert_tensor_shape(MoraTensor t, size_t expected_rank, const int64_t *expected_dims) {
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
