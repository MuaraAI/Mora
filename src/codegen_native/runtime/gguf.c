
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
        size_t dv = (size_t)found_dims[d];
        if (dv != 0u && numel > SIZE_MAX / dv) {
            free(fbuf);
            fprintf(stderr, "error[E0401]: ukuran tensor GGUF '%s' overflow\n", target_name);
            exit(1);
        }
        numel *= dv;
    }
    size_t raw_bytes = 0;
    if (found_type == 0u) {
        if (numel > SIZE_MAX / 4u) { free(fbuf); fprintf(stderr, "error[E0401]: ukuran GGUF F32 overflow\n"); exit(1); }
        raw_bytes = numel * 4u;
    } else if (found_type == 1u || found_type == 30u) {
        if (numel > SIZE_MAX / 2u) { free(fbuf); fprintf(stderr, "error[E0401]: ukuran GGUF F16/BF16 overflow\n"); exit(1); }
        raw_bytes = numel * 2u;
    } else if (found_type == 8u) {
        if ((numel % 32u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q8_0 butuh kelipatan 32 elemen\n"); exit(1); }
        size_t nb = numel / 32u;
        if (nb > SIZE_MAX / 34u) { free(fbuf); fprintf(stderr, "error[E0401]: ukuran GGUF Q8_0 overflow\n"); exit(1); }
        raw_bytes = nb * 34u;
    } else if (found_type == 2u) {
        if ((numel % 32u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q4_0 butuh kelipatan 32 elemen\n"); exit(1); }
        size_t nb = numel / 32u;
        if (nb > SIZE_MAX / 18u) { free(fbuf); fprintf(stderr, "error[E0401]: ukuran GGUF Q4_0 overflow\n"); exit(1); }
        raw_bytes = nb * 18u;
    } else if (found_type == 12u) {
        if ((numel % 256u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q4_K butuh kelipatan 256 elemen\n"); exit(1); }
        size_t nb = numel / 256u;
        if (nb > SIZE_MAX / 144u) { free(fbuf); fprintf(stderr, "error[E0401]: ukuran GGUF Q4_K overflow\n"); exit(1); }
        raw_bytes = nb * 144u;
    } else if (found_type == 14u) {
        if ((numel % 256u) != 0u) { free(fbuf); fprintf(stderr, "error[E0401]: Q6_K butuh kelipatan 256 elemen\n"); exit(1); }
        size_t nb = numel / 256u;
        if (nb > SIZE_MAX / 210u) { free(fbuf); fprintf(stderr, "error[E0401]: ukuran GGUF Q6_K overflow\n"); exit(1); }
        raw_bytes = nb * 210u;
    } else {
        free(fbuf);
        fprintf(stderr, "error[E0401]: tipe GGUF %u tidak didukung\n", found_type);
        exit(1);
    }
    if (start > flen || raw_bytes > flen - start) {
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
