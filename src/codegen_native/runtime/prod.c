
#include <setjmp.h>
#if defined(_WIN32)
#include <bcrypt.h>
#else
#include <errno.h>
#endif

static int64_t mora_time_now_ms(void) {
#if defined(_WIN32)
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    ULARGE_INTEGER uli;
    uli.LowPart = ft.dwLowDateTime;
    uli.HighPart = ft.dwHighDateTime;
    return (int64_t)((uli.QuadPart - 116444736000000000ULL) / 10000ULL);
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_REALTIME, &ts) == 0) {
        return (int64_t)ts.tv_sec * 1000LL + (int64_t)(ts.tv_nsec / 1000000L);
    }
    return (int64_t)time(NULL) * 1000LL;
#endif
}

static const char *mora_time_now_iso(MoraArena *a) {
    int64_t ms_total = mora_time_now_ms();
    int64_t secs = ms_total / 1000LL;
    int64_t millis = ms_total % 1000LL;
    if (millis < 0) {
        millis += 1000LL;
        secs -= 1LL;
    }
    int64_t days = secs >= 0 ? (secs / 86400LL) : ((secs - 86399LL) / 86400LL);
    int64_t rem = secs - days * 86400LL;
    int64_t hour = rem / 3600LL;
    int64_t minute = (rem % 3600LL) / 60LL;
    int64_t second = rem % 60LL;

    int64_t z = days + 719468LL;
    int64_t era = (z >= 0 ? z : z - 146096LL) / 146097LL;
    uint64_t doe = (uint64_t)(z - era * 146097LL);
    uint64_t yoe = (doe - doe / 1460ULL + doe / 36524ULL - doe / 146096ULL) / 365ULL;
    int64_t y = (int64_t)yoe + era * 400LL;
    uint64_t doy = doe - (365ULL * yoe + yoe / 4ULL - yoe / 100ULL);
    uint64_t mp = (5ULL * doy + 2ULL) / 153ULL;
    uint64_t d = doy - (153ULL * mp + 2ULL) / 5ULL + 1ULL;
    uint64_t m = mp < 10ULL ? mp + 3ULL : mp - 9ULL;
    int64_t year = y + (m <= 2ULL ? 1LL : 0LL);

    char *buf = (char *)mora_arena_alloc(a, 32u);
    snprintf(
        buf,
        32u,
        "%04lld-%02u-%02uT%02lld:%02lld:%02lld.%03lldZ",
        (long long)year,
        (unsigned)m,
        (unsigned)d,
        (long long)hour,
        (long long)minute,
        (long long)second,
        (long long)millis
    );
    return buf;
}

static void mora_time_sleep_ms(int64_t ms) {
    if (ms < 0) {
        fprintf(stderr, "error[E0401]: durasi time.sleep_ms negatif: %lld\n", (long long)ms);
        exit(1);
    }
    if (ms == 0) return;
#if defined(_WIN32)
    Sleep((DWORD)ms);
#else
    struct timespec req;
    req.tv_sec = (time_t)(ms / 1000LL);
    req.tv_nsec = (long)((ms % 1000LL) * 1000000LL);
    while (nanosleep(&req, &req) != 0 && errno == EINTR) {}
#endif
}

static uint32_t mora_rotr32(uint32_t x, uint32_t n) {
    return (x >> n) | (x << (32u - n));
}

static const char *mora_crypto_sha256(MoraArena *a, const char *input) {
    static const uint32_t K[64] = {
        0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u, 0x3956c25bu, 0x59f111f1u, 0x923f82a4u, 0xab1c5ed5u,
        0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u, 0x72be5d74u, 0x80deb1feu, 0x9bdc06a7u, 0xc19bf174u,
        0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu, 0x2de92c6fu, 0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau,
        0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u, 0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u,
        0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu, 0x53380d13u, 0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u,
        0xa2bfe8a1u, 0xa81a664bu, 0xc24b8b70u, 0xc76c51a3u, 0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u,
        0x19a4c116u, 0x1e376c08u, 0x2748774cu, 0x34b0bcb5u, 0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
        0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u, 0x90befffau, 0xa4506cebu, 0xbef9a3f7u, 0xc67178f2u
    };
    uint32_t state[8] = {
        0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au,
        0x510e527fu, 0x9b05688cu, 0x1f83d9abu, 0x5be0cd19u
    };
    const uint8_t *msg = (const uint8_t *)(input ? input : "");
    size_t len = strlen((const char *)msg);
    size_t padded_len = ((len + 9u + 63u) / 64u) * 64u;
    uint8_t *buf = (uint8_t *)calloc(padded_len, 1u);
    if (!buf) { fprintf(stderr, "mora native OOM (sha256)\n"); exit(1); }
    if (len > 0) memcpy(buf, msg, len);
    buf[len] = 0x80u;
    uint64_t bit_len = (uint64_t)len * 8ULL;
    for (int i = 0; i < 8; i++) {
        buf[padded_len - 8u + (size_t)i] = (uint8_t)((bit_len >> (56 - 8 * i)) & 0xffu);
    }
    for (size_t off = 0; off < padded_len; off += 64u) {
        uint32_t w[64];
        for (size_t i = 0; i < 16; i++) {
            const uint8_t *p = buf + off + i * 4u;
            w[i] = ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | (uint32_t)p[3];
        }
        for (size_t i = 16; i < 64; i++) {
            uint32_t s0 = mora_rotr32(w[i - 15], 7u) ^ mora_rotr32(w[i - 15], 18u) ^ (w[i - 15] >> 3);
            uint32_t s1 = mora_rotr32(w[i - 2], 17u) ^ mora_rotr32(w[i - 2], 19u) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }
        uint32_t ah = state[0], bh = state[1], ch = state[2], dh = state[3];
        uint32_t eh = state[4], fh = state[5], gh = state[6], hh = state[7];
        for (size_t i = 0; i < 64; i++) {
            uint32_t S1 = mora_rotr32(eh, 6u) ^ mora_rotr32(eh, 11u) ^ mora_rotr32(eh, 25u);
            uint32_t choice = (eh & fh) ^ ((~eh) & gh);
            uint32_t temp1 = hh + S1 + choice + K[i] + w[i];
            uint32_t S0 = mora_rotr32(ah, 2u) ^ mora_rotr32(ah, 13u) ^ mora_rotr32(ah, 22u);
            uint32_t maj = (ah & bh) ^ (ah & ch) ^ (bh & ch);
            uint32_t temp2 = S0 + maj;
            hh = gh; gh = fh; fh = eh; eh = dh + temp1;
            dh = ch; ch = bh; bh = ah; ah = temp1 + temp2;
        }
        state[0] += ah; state[1] += bh; state[2] += ch; state[3] += dh;
        state[4] += eh; state[5] += fh; state[6] += gh; state[7] += hh;
    }
    free(buf);
    static const char HEX[] = "0123456789abcdef";
    char *out = (char *)mora_arena_alloc(a, 65u);
    for (size_t i = 0; i < 8; i++) {
        uint32_t v = state[i];
        out[i * 8 + 0] = HEX[(v >> 28) & 0xfu];
        out[i * 8 + 1] = HEX[(v >> 24) & 0xfu];
        out[i * 8 + 2] = HEX[(v >> 20) & 0xfu];
        out[i * 8 + 3] = HEX[(v >> 16) & 0xfu];
        out[i * 8 + 4] = HEX[(v >> 12) & 0xfu];
        out[i * 8 + 5] = HEX[(v >> 8) & 0xfu];
        out[i * 8 + 6] = HEX[(v >> 4) & 0xfu];
        out[i * 8 + 7] = HEX[v & 0xfu];
    }
    out[64] = '\0';
    return out;
}

static bool mora_crypto_ct_eq(const char *sa, const char *sb) {
    const uint8_t *a = (const uint8_t *)(sa ? sa : "");
    const uint8_t *b = (const uint8_t *)(sb ? sb : "");
    size_t la = strlen((const char *)a);
    size_t lb = strlen((const char *)b);
    size_t diff = la ^ lb;
    size_t max_len = la > lb ? la : lb;
    for (size_t i = 0; i < max_len; i++) {
        uint8_t ab = i < la ? a[i] : 0u;
        uint8_t bb = i < lb ? b[i] : 0u;
        diff |= (size_t)(ab ^ bb);
    }
    return diff == 0u;
}

static void mora_fill_random_bytes(uint8_t *out, size_t n) {
#if defined(_WIN32)
    if (BCryptGenRandom(NULL, out, (ULONG)n, BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0) {
        fprintf(stderr, "error[E0401]: gagal mengambil entropy acak Win32\n");
        exit(1);
    }
#else
    FILE *fp = fopen("/dev/urandom", "rb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal membuka /dev/urandom\n");
        exit(1);
    }
    size_t read_total = 0;
    while (read_total < n) {
        size_t got = fread(out + read_total, 1u, n - read_total, fp);
        if (got == 0) {
            fclose(fp);
            fprintf(stderr, "error[E0401]: gagal membaca entropy dari /dev/urandom\n");
            exit(1);
        }
        read_total += got;
    }
    fclose(fp);
#endif
}

static const char *mora_crypto_random_hex(MoraArena *a, int64_t n_bytes) {
    if (n_bytes < 1 || n_bytes > 1024) {
        fprintf(stderr, "error[E0401]: n_bytes crypto.random_hex harus antara 1 dan 1024, ditemukan %lld\n", (long long)n_bytes);
        exit(1);
    }
    size_t nb = (size_t)n_bytes;
    uint8_t raw[1024];
    mora_fill_random_bytes(raw, nb);
    static const char HEX[] = "0123456789abcdef";
    char *out = (char *)mora_arena_alloc(a, nb * 2u + 1u);
    for (size_t i = 0; i < nb; i++) {
        out[i * 2u] = HEX[(raw[i] >> 4) & 0xfu];
        out[i * 2u + 1u] = HEX[raw[i] & 0xfu];
    }
    out[nb * 2u] = '\0';
    return out;
}

static const char *mora_crypto_uuid4(MoraArena *a) {
    uint8_t b[16];
    mora_fill_random_bytes(b, 16u);
    b[6] = (uint8_t)((b[6] & 0x0fu) | 0x40u);
    b[8] = (uint8_t)((b[8] & 0x3fu) | 0x80u);
    char *out = (char *)mora_arena_alloc(a, 40u);
    snprintf(
        out,
        40u,
        "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
        b[0], b[1], b[2], b[3],
        b[4], b[5],
        b[6], b[7],
        b[8], b[9],
        b[10], b[11], b[12], b[13], b[14], b[15]
    );
    return out;
}

static int mora_hex_val(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static char *mora_url_decode_tmp(const char *s, size_t n, size_t *out_len) {
    char *buf = (char *)malloc(n + 1u);
    if (!buf) { fprintf(stderr, "mora native OOM (url_decode)\n"); exit(1); }
    size_t j = 0;
    for (size_t i = 0; i < n; ) {
        if (s[i] == '+') {
            buf[j++] = ' ';
            i++;
        } else if (s[i] == '%' && i + 2u < n) {
            int h1 = mora_hex_val(s[i + 1u]);
            int h2 = mora_hex_val(s[i + 2u]);
            if (h1 >= 0 && h2 >= 0) {
                buf[j++] = (char)((h1 << 4) | h2);
                i += 3u;
                continue;
            }
            buf[j++] = '%';
            i++;
        } else {
            buf[j++] = s[i++];
        }
    }
    buf[j] = '\0';
    if (out_len) *out_len = j;
    return buf;
}

static const char *mora_http_query_param_raw(MoraArena *a, const char *query, const char *key, bool *found) {
    *found = false;
    const char *q = query ? query : "";
    const char *k_target = key ? key : "";
    if (q[0] == '?') q++;
    if (q[0] == '\0') return "";

    const char *p = q;
    while (*p != '\0') {
        const char *amp = strchr(p, '&');
        size_t pair_len = amp ? (size_t)(amp - p) : strlen(p);
        if (pair_len > 0) {
            const char *eq = (const char *)memchr(p, '=', pair_len);
            size_t klen = eq ? (size_t)(eq - p) : pair_len;
            size_t vlen = eq ? (pair_len - klen - 1u) : 0u;
            const char *vptr = eq ? (eq + 1) : "";
            char *dec_k = mora_url_decode_tmp(p, klen, NULL);
            bool match = strcmp(dec_k, k_target) == 0;
            free(dec_k);
            if (match) {
                size_t out_n = 0;
                char *dec_v = mora_url_decode_tmp(vptr, vlen, &out_n);
                char *res = (char *)mora_arena_alloc(a, out_n + 1u);
                memcpy(res, dec_v, out_n + 1u);
                free(dec_v);
                *found = true;
                return res;
            }
        }
        if (!amp) break;
        p = amp + 1;
    }
    return "";
}

static float mora_prod_dot(const float *a, const float *b, size_t n) {
    float acc = 0.0f;
    for (size_t i = 0; i < n; i++) acc += a[i] * b[i];
    return acc;
}

static float mora_tensor_l2_norm_scalar(MoraTensor t) {
    if (t.rank != 1) {
        fprintf(stderr, "error[E0402]: l2_norm scalar mengharapkan tensor 1D\n");
        exit(1);
    }
    return sqrtf(mora_prod_dot(t.data, t.data, t.len));
}

static MoraTensor mora_tensor_l2_norm_rows(MoraArena *a, MoraTensor t) {
    if (t.rank != 2) {
        fprintf(stderr, "error[E0402]: l2_norm rows mengharapkan tensor 2D\n");
        exit(1);
    }
    size_t rows = (size_t)t.dims[0];
    size_t cols = (size_t)t.dims[1];
    int64_t dims[1] = { t.dims[0] };
    MoraTensor out = mora_tensor_alloc(a, 1u, dims);
    for (size_t r = 0; r < rows; r++) {
        const float *row = t.data + r * cols;
        out.data[r] = sqrtf(mora_prod_dot(row, row, cols));
    }
    return out;
}

static float mora_tensor_cosine_sim_scalar(MoraTensor a_t, MoraTensor b_t) {
    if (a_t.rank != 1 || b_t.rank != 1 || a_t.dims[0] != b_t.dims[0]) {
        fprintf(stderr, "error[E0402]: dimensi cosine_sim 1D tidak cocok\n");
        exit(1);
    }
    size_t n = a_t.len;
    float dot = 0.0f, na = 0.0f, nb = 0.0f;
    for (size_t i = 0; i < n; i++) {
        float x = a_t.data[i], y = b_t.data[i];
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    float denom = sqrtf(na) * sqrtf(nb);
    return denom == 0.0f ? 0.0f : (dot / denom);
}

static MoraTensor mora_tensor_cosine_sim_2d(MoraArena *a, MoraTensor mat, MoraTensor vec) {
    if (mat.rank != 2 || vec.rank != 1 || mat.dims[1] != vec.dims[0]) {
        fprintf(stderr, "error[E0402]: dimensi cosine_sim [N,D] vs [D] tidak cocok\n");
        exit(1);
    }
    size_t rows = (size_t)mat.dims[0];
    size_t cols = (size_t)mat.dims[1];
    float nb = sqrtf(mora_prod_dot(vec.data, vec.data, cols));
    int64_t dims[1] = { mat.dims[0] };
    MoraTensor out = mora_tensor_alloc(a, 1u, dims);
    if (nb == 0.0f) {
        if (rows > 0) memset(out.data, 0, rows * sizeof(float));
        return out;
    }
    for (size_t r = 0; r < rows; r++) {
        const float *row = mat.data + r * cols;
        float dot = 0.0f, na = 0.0f;
        for (size_t c = 0; c < cols; c++) {
            float x = row[c], y = vec.data[c];
            dot += x * y;
            na += x * x;
        }
        float d = sqrtf(na) * nb;
        out.data[r] = d == 0.0f ? 0.0f : (dot / d);
    }
    return out;
}

static MoraTensor mora_tensor_cosine_sim_mat(MoraArena *a, MoraTensor mat_a, MoraTensor mat_b) {
    if (mat_a.rank != 2 || mat_b.rank != 2 || mat_a.dims[1] != mat_b.dims[1]) {
        fprintf(stderr, "error[E0402]: dimensi cosine_sim [M,D] vs [N,D] tidak cocok\n");
        exit(1);
    }
    size_t m = (size_t)mat_a.dims[0];
    size_t n = (size_t)mat_b.dims[0];
    size_t d = (size_t)mat_a.dims[1];
    int64_t dims[2] = { mat_a.dims[0], mat_b.dims[0] };
    MoraTensor out = mora_tensor_alloc(a, 2u, dims);
    float *norms_b = n > 0 ? (float *)malloc(n * sizeof(float)) : NULL;
    if (n > 0 && !norms_b) { fprintf(stderr, "mora native OOM (cosine_sim_mat)\n"); exit(1); }
    for (size_t j = 0; j < n; j++) {
        const float *brow = mat_b.data + j * d;
        norms_b[j] = sqrtf(mora_prod_dot(brow, brow, d));
    }
    for (size_t i = 0; i < m; i++) {
        const float *arow = mat_a.data + i * d;
        float na = sqrtf(mora_prod_dot(arow, arow, d));
        for (size_t j = 0; j < n; j++) {
            float denom = na * norms_b[j];
            out.data[i * n + j] = (denom == 0.0f) ? 0.0f : (mora_prod_dot(arow, mat_b.data + j * d, d) / denom);
        }
    }
    free(norms_b);
    return out;
}

typedef struct {
    int64_t idx;
    float score;
} MoraTopkPair;

static int mora_topk_cmp(const void *pa, const void *pb) {
    const MoraTopkPair *a = (const MoraTopkPair *)pa;
    const MoraTopkPair *b = (const MoraTopkPair *)pb;
    if (a->score > b->score) return -1;
    if (a->score < b->score) return 1;
    if (a->idx < b->idx) return -1;
    if (a->idx > b->idx) return 1;
    return 0;
}

static MoraList mora_tensor_topk(MoraTensor scores, int64_t k) {
    if (scores.rank != 1) {
        fprintf(stderr, "error[E0402]: topk mengharapkan tensor 1D\n");
        exit(1);
    }
    if (k < 0) {
        fprintf(stderr, "error[E0401]: k topk tidak boleh negatif: %lld\n", (long long)k);
        exit(1);
    }
    size_t n = scores.len;
    size_t take = (size_t)k < n ? (size_t)k : n;
    MoraList out = mora_list_new(sizeof(int64_t), take);
    if (take == 0) return out;
    MoraTopkPair *pairs = (MoraTopkPair *)malloc(n * sizeof(MoraTopkPair));
    if (!pairs) { fprintf(stderr, "mora native OOM (topk)\n"); exit(1); }
    for (size_t i = 0; i < n; i++) {
        pairs[i].idx = (int64_t)i;
        float s = scores.data[i];
        pairs[i].score = isnan(s) ? -INFINITY : s;
    }
    qsort(pairs, n, sizeof(MoraTopkPair), mora_topk_cmp);
    int64_t *dst = (int64_t *)out.buf->data;
    for (size_t i = 0; i < take; i++) dst[i] = pairs[i].idx;
    free(pairs);
    return out;
}

static void mora_json_write_escaped_str(MoraStrBuf *sb, const char *s) {
    mora_sb_push_bytes(sb, "\"", 1);
    if (s) {
        for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
            unsigned char c = *p;
            if (c == '"') mora_sb_push_bytes(sb, "\\\"", 2);
            else if (c == '\\') mora_sb_push_bytes(sb, "\\\\", 2);
            else if (c == '\b') mora_sb_push_bytes(sb, "\\b", 2);
            else if (c == '\f') mora_sb_push_bytes(sb, "\\f", 2);
            else if (c == '\n') mora_sb_push_bytes(sb, "\\n", 2);
            else if (c == '\r') mora_sb_push_bytes(sb, "\\r", 2);
            else if (c == '\t') mora_sb_push_bytes(sb, "\\t", 2);
            else if (c < 0x20u) {
                char esc[8];
                snprintf(esc, sizeof(esc), "\\u00%02x", (unsigned)c);
                mora_sb_push_bytes(sb, esc, 6);
            } else {
                char ch = (char)c;
                mora_sb_push_bytes(sb, &ch, 1);
            }
        }
    }
    mora_sb_push_bytes(sb, "\"", 1);
}

static void mora_json_write_f32_val(MoraStrBuf *sb, float v) {
    if (!isfinite(v)) {
        mora_sb_push_str(sb, "null");
    } else {
        char tmp[32];
        snprintf(tmp, sizeof(tmp), "%.7g", (double)v);
        mora_sb_push_str(sb, tmp);
    }
}

static void mora_json_write_tensor_rec(MoraStrBuf *sb, MoraTensor t, size_t axis, size_t offset) {
    if (t.rank == 0) {
        if (t.len > 0) mora_json_write_f32_val(sb, t.data[0]);
        else mora_sb_push_str(sb, "[]");
        return;
    }
    int64_t dim = t.dims[axis];
    size_t count = dim > 0 ? (size_t)dim : 0u;
    size_t stride = 1u;
    for (size_t k = axis + 1u; k < t.rank; k++) {
        stride *= (size_t)(t.dims[k] > 0 ? t.dims[k] : 0);
    }
    mora_sb_push_bytes(sb, "[", 1);
    for (size_t i = 0; i < count; i++) {
        if (i > 0) mora_sb_push_bytes(sb, ",", 1);
        if (axis + 1u == t.rank) {
            mora_json_write_f32_val(sb, t.data[offset + i]);
        } else {
            mora_json_write_tensor_rec(sb, t, axis + 1u, offset + i * stride);
        }
    }
    mora_sb_push_bytes(sb, "]", 1);
}

static void mora_json_write_tensor(MoraStrBuf *sb, MoraTensor t) {
    mora_json_write_tensor_rec(sb, t, 0u, 0u);
}

typedef struct {
    const char *p;
} MoraJsonCur;

static void mora_json_ws(MoraJsonCur *c) {
    while (*c->p == ' ' || *c->p == '\t' || *c->p == '\n' || *c->p == '\r') c->p++;
}

static jmp_buf g_mora_json_jmp;
static bool g_mora_json_catch = false;
static const char *g_mora_json_err_msg = NULL;

static void mora_json_fail(const char *msg) {
    if (g_mora_json_catch) {
        g_mora_json_err_msg = msg ? msg : "json parse error";
        longjmp(g_mora_json_jmp, 1);
    }
    fprintf(stderr, "error[E0403]: %s\n", msg);
    exit(1);
}

static bool mora_json_peek_null(MoraJsonCur *c) {
    mora_json_ws(c);
    if (strncmp(c->p, "null", 4) == 0 && (c->p[4] == '\0' || strchr(",]} \t\n\r", c->p[4]) != NULL)) {
        c->p += 4;
        return true;
    }
    return false;
}

static const char *mora_json_parse_str(MoraJsonCur *c, MoraArena *a) {
    mora_json_ws(c);
    if (*c->p != '"') mora_json_fail("json: mengharapkan string");
    c->p++;
    MoraStrBuf sb;
    mora_sb_init(&sb);
    while (*c->p != '\0' && *c->p != '"') {
        unsigned char ch = (unsigned char)*c->p++;
        if (ch < 0x20u) {
            free(sb.buf);
            mora_json_fail("json: control char tidak valid di string");
        }
        if (ch == '\\') {
            char esc = *c->p++;
            if (esc == '\0') { free(sb.buf); mora_json_fail("json: string escape terpotong"); }
            switch (esc) {
                case '"': mora_sb_push_bytes(&sb, "\"", 1); break;
                case '\\': mora_sb_push_bytes(&sb, "\\", 1); break;
                case '/': mora_sb_push_bytes(&sb, "/", 1); break;
                case 'b': mora_sb_push_bytes(&sb, "\b", 1); break;
                case 'f': mora_sb_push_bytes(&sb, "\f", 1); break;
                case 'n': mora_sb_push_bytes(&sb, "\n", 1); break;
                case 'r': mora_sb_push_bytes(&sb, "\r", 1); break;
                case 't': mora_sb_push_bytes(&sb, "\t", 1); break;
                case 'u': {
                    uint32_t cp = 0;
                    for (int i = 0; i < 4; i++) {
                        int hv = mora_hex_val(*c->p);
                        if (hv < 0) { free(sb.buf); mora_json_fail("json: unicode escape tidak valid"); }
                        cp = (cp << 4) | (uint32_t)hv;
                        c->p++;
                    }
                    if (cp >= 0xD800u && cp <= 0xDBFFu && c->p[0] == '\\' && c->p[1] == 'u') {
                        c->p += 2;
                        uint32_t low = 0;
                        for (int i = 0; i < 4; i++) {
                            int hv = mora_hex_val(*c->p);
                            if (hv < 0) { free(sb.buf); mora_json_fail("json: unicode surrogate escape tidak valid"); }
                            low = (low << 4) | (uint32_t)hv;
                            c->p++;
                        }
                        if (low < 0xDC00u || low > 0xDFFFu) {
                            free(sb.buf);
                            mora_json_fail("json: surrogate pair unicode tidak valid");
                        }
                        cp = 0x10000u + (((cp - 0xD800u) << 10) | (low - 0xDC00u));
                    } else if (cp >= 0xD800u && cp <= 0xDFFFu) {
                        free(sb.buf);
                        mora_json_fail("json: unpaired unicode surrogate");
                    }
                    if (cp < 0x80u) {
                        char b = (char)cp;
                        mora_sb_push_bytes(&sb, &b, 1);
                    } else if (cp < 0x800u) {
                        char bs[2] = { (char)(0xc0u | (cp >> 6)), (char)(0x80u | (cp & 0x3fu)) };
                        mora_sb_push_bytes(&sb, bs, 2);
                    } else if (cp < 0x10000u) {
                        char bs[3] = { (char)(0xe0u | (cp >> 12)), (char)(0x80u | ((cp >> 6) & 0x3fu)), (char)(0x80u | (cp & 0x3fu)) };
                        mora_sb_push_bytes(&sb, bs, 3);
                    } else {
                        char bs[4] = {
                            (char)(0xf0u | (cp >> 18)),
                            (char)(0x80u | ((cp >> 12) & 0x3fu)),
                            (char)(0x80u | ((cp >> 6) & 0x3fu)),
                            (char)(0x80u | (cp & 0x3fu))
                        };
                        mora_sb_push_bytes(&sb, bs, 4);
                    }
                    break;
                }
                default:
                    free(sb.buf);
                    mora_json_fail("json: escape tidak dikenal");
            }
        } else {
            char b = (char)ch;
            mora_sb_push_bytes(&sb, &b, 1);
        }
    }
    if (*c->p != '"') {
        free(sb.buf);
        mora_json_fail("json: string tidak ditutup");
    }
    c->p++;
    return mora_sb_finish(a, &sb);
}

static int64_t mora_json_parse_i64(MoraJsonCur *c) {
    mora_json_ws(c);
    char *end = NULL;
    long long v = strtoll(c->p, &end, 10);
    if (end == c->p) mora_json_fail("json: mengharapkan integer i64");
    c->p = end;
    return (int64_t)v;
}

static float mora_json_parse_f32(MoraJsonCur *c) {
    mora_json_ws(c);
    char *end = NULL;
    double v = strtod(c->p, &end);
    if (end == c->p) mora_json_fail("json: mengharapkan angka f32");
    c->p = end;
    return (float)v;
}

static bool mora_json_parse_bool(MoraJsonCur *c) {
    mora_json_ws(c);
    if (strncmp(c->p, "true", 4) == 0 && (c->p[4] == '\0' || strchr(",]} \t\n\r", c->p[4]) != NULL)) {
        c->p += 4;
        return true;
    }
    if (strncmp(c->p, "false", 5) == 0 && (c->p[5] == '\0' || strchr(",]} \t\n\r", c->p[5]) != NULL)) {
        c->p += 5;
        return false;
    }
    mora_json_fail("json: mengharapkan bool");
    return false;
}

static void mora_json_skip_value(MoraJsonCur *c) {
    mora_json_ws(c);
    char ch = *c->p;
    if (ch == '"') {
        c->p++;
        while (*c->p && *c->p != '"') {
            if (*c->p == '\\' && c->p[1]) c->p += 2;
            else c->p++;
        }
        if (*c->p != '"') mora_json_fail("json: string tidak ditutup");
        c->p++;
    } else if (ch == '{') {
        c->p++;
        mora_json_ws(c);
        if (*c->p == '}') { c->p++; return; }
        for (;;) {
            mora_json_ws(c);
            if (*c->p != '"') mora_json_fail("json: mengharapkan kunci objek");
            mora_json_skip_value(c);
            mora_json_ws(c);
            if (*c->p != ':') mora_json_fail("json: mengharapkan ':'");
            c->p++;
            mora_json_skip_value(c);
            mora_json_ws(c);
            if (*c->p == ',') { c->p++; continue; }
            if (*c->p == '}') { c->p++; return; }
            mora_json_fail("json: objek tidak ditutup");
        }
    } else if (ch == '[') {
        c->p++;
        mora_json_ws(c);
        if (*c->p == ']') { c->p++; return; }
        for (;;) {
            mora_json_skip_value(c);
            mora_json_ws(c);
            if (*c->p == ',') { c->p++; continue; }
            if (*c->p == ']') { c->p++; return; }
            mora_json_fail("json: array tidak ditutup");
        }
    } else if (strncmp(c->p, "true", 4) == 0) {
        c->p += 4;
    } else if (strncmp(c->p, "false", 5) == 0) {
        c->p += 5;
    } else if (strncmp(c->p, "null", 4) == 0) {
        c->p += 4;
    } else {
        char *end = NULL;
        (void)strtod(c->p, &end);
        if (end == c->p) mora_json_fail("json: token tidak valid");
        c->p = end;
    }
}

static MoraTensor mora_json_parse_tensor_1d(MoraJsonCur *c, MoraArena *a, int64_t expected_len) {
    mora_json_ws(c);
    if (*c->p != '[') mora_json_fail("json: tensor 1D mengharapkan array '['");
    c->p++;
    mora_json_ws(c);
    size_t cap = expected_len > 0 ? (size_t)expected_len : 16u;
    size_t len = 0;
    float *tmp = (float *)malloc(cap * sizeof(float));
    if (!tmp) { fprintf(stderr, "mora native OOM (json tensor)\n"); exit(1); }
    if (*c->p != ']') {
        for (;;) {
            float v = mora_json_parse_f32(c);
            if (len >= cap) {
                cap *= 2u;
                float *nt = (float *)realloc(tmp, cap * sizeof(float));
                if (!nt) { free(tmp); fprintf(stderr, "mora native OOM (json tensor grow)\n"); exit(1); }
                tmp = nt;
            }
            tmp[len++] = v;
            mora_json_ws(c);
            if (*c->p == ',') { c->p++; continue; }
            if (*c->p == ']') break;
            free(tmp);
            mora_json_fail("json: array tensor tidak ditutup");
        }
    }
    c->p++;
    if (expected_len >= 0 && (int64_t)len != expected_len) {
        free(tmp);
        fprintf(stderr, "error[E0402]: dimensi tensor json.parse tidak cocok (diharapkan %lld, ditemukan %zu)\n",
                (long long)expected_len, len);
        exit(1);
    }
    int64_t dims[1] = { (int64_t)len };
    MoraTensor out = mora_tensor_alloc(a, 1u, dims);
    if (len > 0) memcpy(out.data, tmp, len * sizeof(float));
    free(tmp);
    return out;
}

static MoraTensor mora_json_parse_tensor_2d(MoraJsonCur *c, MoraArena *a, int64_t exp_rows, int64_t exp_cols) {
    mora_json_ws(c);
    if (*c->p != '[') mora_json_fail("json: tensor 2D mengharapkan array luar '['");
    c->p++;
    mora_json_ws(c);
    size_t rows = 0;
    int64_t cols = exp_cols;
    size_t float_cap = 64u;
    size_t float_len = 0;
    float *flat = (float *)malloc(float_cap * sizeof(float));
    if (!flat) { fprintf(stderr, "mora native OOM (json tensor 2d)\n"); exit(1); }
    if (*c->p != ']') {
        for (;;) {
            mora_json_ws(c);
            if (*c->p != '[') { free(flat); mora_json_fail("json: baris tensor 2D mengharapkan '['"); }
            c->p++;
            mora_json_ws(c);
            size_t row_len = 0;
            if (*c->p != ']') {
                for (;;) {
                    float v = mora_json_parse_f32(c);
                    if (float_len >= float_cap) {
                        float_cap *= 2u;
                        float *nf = (float *)realloc(flat, float_cap * sizeof(float));
                        if (!nf) { free(flat); fprintf(stderr, "mora native OOM (json tensor 2d grow)\n"); exit(1); }
                        flat = nf;
                    }
                    flat[float_len++] = v;
                    row_len++;
                    mora_json_ws(c);
                    if (*c->p == ',') { c->p++; continue; }
                    if (*c->p == ']') break;
                    free(flat);
                    mora_json_fail("json: baris tensor 2D tidak ditutup");
                }
            }
            c->p++;
            if (cols < 0) cols = (int64_t)row_len;
            else if ((int64_t)row_len != cols) {
                free(flat);
                fprintf(stderr, "error[E0402]: dimensi kolom tensor 2D json.parse tidak cocok (diharapkan %lld, ditemukan %zu)\n",
                        (long long)cols, row_len);
                exit(1);
            }
            rows++;
            mora_json_ws(c);
            if (*c->p == ',') { c->p++; continue; }
            if (*c->p == ']') break;
            free(flat);
            mora_json_fail("json: array luar tensor 2D tidak ditutup");
        }
    }
    c->p++;
    if (cols < 0) cols = 0;
    if (exp_rows >= 0 && (int64_t)rows != exp_rows) {
        free(flat);
        fprintf(stderr, "error[E0402]: dimensi baris tensor 2D json.parse tidak cocok (diharapkan %lld, ditemukan %zu)\n",
                (long long)exp_rows, rows);
        exit(1);
    }
    int64_t dims[2] = { (int64_t)rows, cols };
    MoraTensor out = mora_tensor_alloc(a, 2u, dims);
    if (float_len > 0) memcpy(out.data, flat, float_len * sizeof(float));
    free(flat);
    return out;
}

static const char *mora_json_parse_raw_slice(MoraJsonCur *c, MoraArena *a) {
    mora_json_ws(c);
    const char *start = c->p;
    mora_json_skip_value(c);
    size_t len = (size_t)(c->p - start);
    char *copy = (char *)mora_arena_alloc(a, len + 1u);
    if (len > 0) memcpy(copy, start, len);
    copy[len] = '\0';
    return copy;
}
