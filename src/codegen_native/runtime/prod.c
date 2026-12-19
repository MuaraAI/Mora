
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

static void mora_sha256_raw(const uint8_t *msg, size_t len, uint8_t out[32]) {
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
    size_t padded_len = ((len + 9u + 63u) / 64u) * 64u;
    uint8_t *buf = (uint8_t *)calloc(padded_len, 1u);
    if (!buf) { fprintf(stderr, "mora native OOM (sha256)\n"); exit(1); }
    if (len > 0 && msg) memcpy(buf, msg, len);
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
    for (size_t i = 0; i < 8; i++) {
        uint32_t v = state[i];
        out[i * 4u + 0u] = (uint8_t)((v >> 24) & 0xffu);
        out[i * 4u + 1u] = (uint8_t)((v >> 16) & 0xffu);
        out[i * 4u + 2u] = (uint8_t)((v >> 8) & 0xffu);
        out[i * 4u + 3u] = (uint8_t)(v & 0xffu);
    }
}

static const char *mora_hex_encode(MoraArena *a, const uint8_t *raw, size_t n) {
    static const char HEX[] = "0123456789abcdef";
    char *out = (char *)mora_arena_alloc(a, n * 2u + 1u);
    for (size_t i = 0; i < n; i++) {
        out[i * 2u] = HEX[(raw[i] >> 4) & 0xfu];
        out[i * 2u + 1u] = HEX[raw[i] & 0xfu];
    }
    out[n * 2u] = '\0';
    return out;
}

static const char *mora_crypto_sha256(MoraArena *a, const char *input) {
    const uint8_t *msg = (const uint8_t *)(input ? input : "");
    uint8_t digest[32];
    mora_sha256_raw(msg, strlen((const char *)msg), digest);
    return mora_hex_encode(a, digest, 32u);
}

static uint64_t mora_rotl64(uint64_t x, unsigned n) {
    return n == 0u ? x : ((x << n) | (x >> (64u - n)));
}

static void mora_keccak_f1600(uint64_t s[25]) {
    static const uint64_t rc[24] = {
        0x0000000000000001ULL, 0x0000000000008082ULL, 0x800000000000808aULL, 0x8000000080008000ULL,
        0x000000000000808bULL, 0x0000000080000001ULL, 0x8000000080008081ULL, 0x8000000000008009ULL,
        0x000000000000008aULL, 0x0000000000000088ULL, 0x0000000080008009ULL, 0x000000008000000aULL,
        0x000000008000808bULL, 0x800000000000008bULL, 0x8000000000008089ULL, 0x8000000000008003ULL,
        0x8000000000008002ULL, 0x8000000000000080ULL, 0x000000000000800aULL, 0x800000008000000aULL,
        0x8000000080008081ULL, 0x8000000000008080ULL, 0x0000000080000001ULL, 0x8000000080008008ULL,
    };
    static const unsigned rho[25] = {
        0u, 1u, 62u, 28u, 27u, 36u, 44u, 6u, 55u, 20u,
        3u, 10u, 43u, 25u, 39u, 41u, 45u, 15u, 21u, 8u,
        18u, 2u, 61u, 56u, 14u,
    };
    static const size_t pi[25] = {
        0u, 6u, 12u, 18u, 24u, 3u, 9u, 10u, 16u, 22u,
        1u, 7u, 13u, 19u, 20u, 4u, 5u, 11u, 17u, 23u,
        2u, 8u, 14u, 15u, 21u,
    };
    for (int r = 0; r < 24; r++) {
        uint64_t c[5], d[5], b[25];
        for (int x = 0; x < 5; x++) c[x] = s[x] ^ s[x + 5] ^ s[x + 10] ^ s[x + 15] ^ s[x + 20];
        for (int x = 0; x < 5; x++) d[x] = c[(x + 4) % 5] ^ mora_rotl64(c[(x + 1) % 5], 1u);
        for (int i = 0; i < 25; i++) s[i] ^= d[i % 5];
        for (int i = 0; i < 25; i++) b[i] = mora_rotl64(s[pi[i]], rho[pi[i]]);
        for (int y = 0; y < 5; y++) {
            int off = y * 5;
            for (int x = 0; x < 5; x++) {
                s[off + x] = b[off + x] ^ ((~b[off + (x + 1) % 5]) & b[off + (x + 2) % 5]);
            }
        }
        s[0] ^= rc[r];
    }
}

static const char *mora_crypto_keccak256(MoraArena *a, MoraBytes data) {
    const uint8_t *ptr = (data.len > 0u && data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    size_t len = data.len;
    uint64_t state[25];
    memset(state, 0, sizeof(state));
    size_t off = 0u;
    while (off + 136u <= len) {
        for (size_t i = 0u; i < 17u; i++) {
            uint64_t w = 0ULL;
            for (size_t k = 0u; k < 8u; k++) w |= ((uint64_t)ptr[off + i * 8u + k]) << (k * 8u);
            state[i] ^= w;
        }
        mora_keccak_f1600(state);
        off += 136u;
    }
    uint8_t block[136];
    memset(block, 0, sizeof(block));
    size_t rem = len - off;
    if (rem > 0u) memcpy(block, ptr + off, rem);
    block[rem] = 0x01u;
    block[135] |= 0x80u;
    for (size_t i = 0u; i < 17u; i++) {
        uint64_t w = 0ULL;
        for (size_t k = 0u; k < 8u; k++) w |= ((uint64_t)block[i * 8u + k]) << (k * 8u);
        state[i] ^= w;
    }
    mora_keccak_f1600(state);
    uint8_t digest[32];
    for (size_t i = 0u; i < 4u; i++) {
        for (size_t k = 0u; k < 8u; k++) digest[i * 8u + k] = (uint8_t)((state[i] >> (k * 8u)) & 0xffu);
    }
    return mora_hex_encode(a, digest, 32u);
}

static uint32_t mora_rotl32(uint32_t x, uint32_t n) {
    return (x << n) | (x >> (32u - n));
}

static void mora_sha1_raw(const uint8_t *msg, size_t len, uint8_t out[20]) {
    uint32_t h0 = 0x67452301u;
    uint32_t h1 = 0xEFCDAB89u;
    uint32_t h2 = 0x98BADCFEu;
    uint32_t h3 = 0x10325476u;
    uint32_t h4 = 0xC3D2E1F0u;
    size_t padded_len = ((len + 9u + 63u) / 64u) * 64u;
    uint8_t *buf = (uint8_t *)calloc(padded_len, 1u);
    if (!buf) { fprintf(stderr, "mora native OOM (sha1)\n"); exit(1); }
    if (len > 0 && msg) memcpy(buf, msg, len);
    buf[len] = 0x80u;
    uint64_t bit_len = (uint64_t)len * 8ULL;
    for (int i = 0; i < 8; i++) {
        buf[padded_len - 8u + (size_t)i] = (uint8_t)((bit_len >> (56 - 8 * i)) & 0xffu);
    }
    for (size_t off = 0; off < padded_len; off += 64u) {
        uint32_t w[80];
        for (size_t i = 0; i < 16; i++) {
            const uint8_t *p = buf + off + i * 4u;
            w[i] = ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | (uint32_t)p[3];
        }
        for (size_t i = 16; i < 80; i++) {
            w[i] = mora_rotl32(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1u);
        }
        uint32_t a = h0, b = h1, c = h2, d = h3, e = h4;
        for (size_t i = 0; i < 80; i++) {
            uint32_t f, k;
            if (i < 20) {
                f = (b & c) | ((~b) & d);
                k = 0x5A827999u;
            } else if (i < 40) {
                f = b ^ c ^ d;
                k = 0x6ED9EBA1u;
            } else if (i < 60) {
                f = (b & c) | (b & d) | (c & d);
                k = 0x8F1BBCDCu;
            } else {
                f = b ^ c ^ d;
                k = 0xCA62C1D6u;
            }
            uint32_t temp = mora_rotl32(a, 5u) + f + e + k + w[i];
            e = d; d = c; c = mora_rotl32(b, 30u); b = a; a = temp;
        }
        h0 += a; h1 += b; h2 += c; h3 += d; h4 += e;
    }
    free(buf);
    uint32_t hs[5] = {h0, h1, h2, h3, h4};
    for (size_t i = 0; i < 5; i++) {
        out[i * 4u + 0u] = (uint8_t)((hs[i] >> 24) & 0xffu);
        out[i * 4u + 1u] = (uint8_t)((hs[i] >> 16) & 0xffu);
        out[i * 4u + 2u] = (uint8_t)((hs[i] >> 8) & 0xffu);
        out[i * 4u + 3u] = (uint8_t)(hs[i] & 0xffu);
    }
}

static const char *mora_crypto_sha1(MoraArena *a, const char *input) {
    const uint8_t *msg = (const uint8_t *)(input ? input : "");
    uint8_t digest[20];
    mora_sha1_raw(msg, strlen((const char *)msg), digest);
    return mora_hex_encode(a, digest, 20u);
}

static void mora_hmac_sha256_raw(const uint8_t *key, size_t klen, const uint8_t *msg, size_t mlen, uint8_t out[32]) {
    uint8_t k0[64];
    memset(k0, 0, sizeof(k0));
    if (klen > 64u) {
        mora_sha256_raw(key, klen, k0);
    } else if (klen > 0u && key) {
        memcpy(k0, key, klen);
    }
    uint8_t *inner = (uint8_t *)malloc(64u + mlen);
    if (!inner) { fprintf(stderr, "mora native OOM (hmac inner)\n"); exit(1); }
    for (size_t i = 0; i < 64u; i++) {
        inner[i] = k0[i] ^ 0x36u;
    }
    if (mlen > 0u && msg) memcpy(inner + 64u, msg, mlen);
    uint8_t ihash[32];
    mora_sha256_raw(inner, 64u + mlen, ihash);
    free(inner);

    uint8_t outer[96];
    for (size_t i = 0; i < 64u; i++) {
        outer[i] = k0[i] ^ 0x5cu;
    }
    memcpy(outer + 64u, ihash, 32u);
    mora_sha256_raw(outer, 96u, out);
}

static const char *mora_crypto_hmac_sha256(MoraArena *a, const char *key, const char *msg) {
    const uint8_t *kp = (const uint8_t *)(key ? key : "");
    const uint8_t *mp = (const uint8_t *)(msg ? msg : "");
    uint8_t mac[32];
    mora_hmac_sha256_raw(kp, strlen((const char *)kp), mp, strlen((const char *)mp), mac);
    return mora_hex_encode(a, mac, 32u);
}

static const char *mora_b64url_encode_raw(MoraArena *a, const uint8_t *p, size_t len) {
    static const char URL[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    size_t max_len = ((len + 2u) / 3u) * 4u;
    char *out = (char *)mora_arena_alloc(a, max_len + 1u);
    size_t oi = 0u, i = 0u;
    while (i + 3u <= len) {
        uint32_t n = ((uint32_t)p[i] << 16) | ((uint32_t)p[i + 1u] << 8) | (uint32_t)p[i + 2u];
        out[oi++] = URL[(n >> 18) & 63u];
        out[oi++] = URL[(n >> 12) & 63u];
        out[oi++] = URL[(n >> 6) & 63u];
        out[oi++] = URL[n & 63u];
        i += 3u;
    }
    size_t rem = len - i;
    if (rem == 1u) {
        uint32_t n = (uint32_t)p[i] << 16;
        out[oi++] = URL[(n >> 18) & 63u];
        out[oi++] = URL[(n >> 12) & 63u];
    } else if (rem == 2u) {
        uint32_t n = ((uint32_t)p[i] << 16) | ((uint32_t)p[i + 1u] << 8);
        out[oi++] = URL[(n >> 18) & 63u];
        out[oi++] = URL[(n >> 12) & 63u];
        out[oi++] = URL[(n >> 6) & 63u];
    }
    out[oi] = '\0';
    return out;
}

static bool mora_b64url_decode_raw(const char *s, size_t len, uint8_t **out_buf, size_t *out_len) {
    if (len == 0u) {
        *out_buf = NULL;
        *out_len = 0u;
        return true;
    }
    size_t rem = len % 4u;
    if (rem == 1u) return false;
    uint8_t *vals = (uint8_t *)malloc(len);
    if (!vals) return false;
    for (size_t i = 0u; i < len; i++) {
        unsigned char c = (unsigned char)s[i];
        int v = -1;
        if (c >= 'A' && c <= 'Z') v = (int)(c - 'A');
        else if (c >= 'a' && c <= 'z') v = (int)(c - 'a' + 26);
        else if (c >= '0' && c <= '9') v = (int)(c - '0' + 52);
        else if (c == '-') v = 62;
        else if (c == '_') v = 63;
        if (v < 0) { free(vals); return false; }
        vals[i] = (uint8_t)v;
    }
    size_t mlen = (len / 4u) * 3u + (rem == 2u ? 1u : (rem == 3u ? 2u : 0u));
    uint8_t *buf = (uint8_t *)malloc(mlen > 0u ? mlen : 1u);
    if (!buf) { free(vals); return false; }
    size_t oi = 0u, i = 0u;
    while (i + 4u <= len) {
        uint32_t n = ((uint32_t)vals[i] << 18) | ((uint32_t)vals[i + 1u] << 12) | ((uint32_t)vals[i + 2u] << 6) | (uint32_t)vals[i + 3u];
        buf[oi++] = (uint8_t)((n >> 16) & 255u);
        buf[oi++] = (uint8_t)((n >> 8) & 255u);
        buf[oi++] = (uint8_t)(n & 255u);
        i += 4u;
    }
    if (rem == 2u) {
        uint32_t n = ((uint32_t)vals[i] << 18) | ((uint32_t)vals[i + 1u] << 12);
        buf[oi++] = (uint8_t)((n >> 16) & 255u);
    } else if (rem == 3u) {
        uint32_t n = ((uint32_t)vals[i] << 18) | ((uint32_t)vals[i + 1u] << 12) | ((uint32_t)vals[i + 2u] << 6);
        buf[oi++] = (uint8_t)((n >> 16) & 255u);
        buf[oi++] = (uint8_t)((n >> 8) & 255u);
    }
    free(vals);
    *out_buf = buf;
    *out_len = oi;
    return true;
}

static const char *mora_crypto_jwt_sign(MoraArena *a, const char *payload_json, const char *secret) {
    static const char HDR[] = "{\"alg\":\"HS256\",\"typ\":\"JWT\"}";
    const char *p = payload_json ? payload_json : "";
    const char *sec = secret ? secret : "";
    const char *h_b64 = mora_b64url_encode_raw(a, (const uint8_t *)HDR, sizeof(HDR) - 1u);
    const char *p_b64 = mora_b64url_encode_raw(a, (const uint8_t *)p, strlen(p));
    size_t hl = strlen(h_b64), pl = strlen(p_b64);
    size_t si_len = hl + 1u + pl;
    char *si = (char *)malloc(si_len + 1u);
    if (!si) { fprintf(stderr, "mora native OOM (jwt sign)\n"); exit(1); }
    memcpy(si, h_b64, hl);
    si[hl] = '.';
    memcpy(si + hl + 1u, p_b64, pl);
    si[si_len] = '\0';
    uint8_t mac[32];
    mora_hmac_sha256_raw((const uint8_t *)sec, strlen(sec), (const uint8_t *)si, si_len, mac);
    const char *s_b64 = mora_b64url_encode_raw(a, mac, 32u);
    size_t sl = strlen(s_b64);
    char *out = (char *)mora_arena_alloc(a, si_len + 1u + sl + 1u);
    memcpy(out, si, si_len);
    out[si_len] = '.';
    memcpy(out + si_len + 1u, s_b64, sl);
    out[si_len + 1u + sl] = '\0';
    free(si);
    return out;
}

static bool mora_jwt_header_is_hs256(const uint8_t *hdr, size_t hlen) {
    const uint8_t *p = hdr;
    const uint8_t *end = hdr + hlen;
    while (p + 5 <= end) {
        if (memcmp(p, "\"alg\"", 5) == 0) {
            const uint8_t *q = p + 5;
            while (q < end && (*q == ' ' || *q == '\t' || *q == '\r' || *q == '\n')) q++;
            if (q < end && *q == ':') {
                q++;
                while (q < end && (*q == ' ' || *q == '\t' || *q == '\r' || *q == '\n')) q++;
                if (q + 7 <= end && memcmp(q, "\"HS256\"", 7) == 0) {
                    return true;
                }
                return false;
            }
        }
        p++;
    }
    return false;
}

static bool mora_crypto_ct_eq(const char *sa, const char *sb);

static const char *mora_crypto_jwt_verify_raw(MoraArena *a, const char *token, const char *secret, bool *out_ok) {
    *out_ok = false;
    if (!token) return "";
    const char *dot1 = strchr(token, '.');
    if (!dot1) return "";
    const char *dot2 = strchr(dot1 + 1, '.');
    if (!dot2 || strchr(dot2 + 1, '.') != NULL) return "";

    size_t h_b64_len = (size_t)(dot1 - token);
    size_t p_b64_len = (size_t)(dot2 - (dot1 + 1));
    size_t s_b64_len = strlen(dot2 + 1);
    if (h_b64_len == 0u || s_b64_len == 0u) return "";

    uint8_t *hdr_raw = NULL;
    size_t hdr_len = 0u;
    if (!mora_b64url_decode_raw(token, h_b64_len, &hdr_raw, &hdr_len)) return "";
    bool alg_ok = mora_jwt_header_is_hs256(hdr_raw, hdr_len);
    free(hdr_raw);
    if (!alg_ok) return "";

    const char *sec = secret ? secret : "";
    size_t si_len = h_b64_len + 1u + p_b64_len;
    uint8_t mac[32];
    mora_hmac_sha256_raw((const uint8_t *)sec, strlen(sec), (const uint8_t *)token, si_len, mac);
    const char *expected_sig = mora_b64url_encode_raw(a, mac, 32u);
    if (!mora_crypto_ct_eq(dot2 + 1, expected_sig)) return "";

    uint8_t *pay_raw = NULL;
    size_t pay_len = 0u;
    if (!mora_b64url_decode_raw(dot1 + 1, p_b64_len, &pay_raw, &pay_len)) return "";
    if (pay_len > 0u && !mora_bytes_valid_utf8(pay_raw, pay_len)) {
        free(pay_raw);
        return "";
    }
    char *out = (char *)mora_arena_alloc(a, pay_len + 1u);
    if (pay_len > 0u && pay_raw) memcpy(out, pay_raw, pay_len);
    out[pay_len] = '\0';
    free(pay_raw);
    *out_ok = true;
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

#if defined(_MSC_VER)
#define MORA_TLS __declspec(thread)
#else
#define MORA_TLS _Thread_local
#endif
// Per thread: http.serve runs one event loop per worker, each with its own catch state.
static MORA_TLS jmp_buf g_mora_json_jmp;
static MORA_TLS bool g_mora_json_catch = false;
static MORA_TLS const char *g_mora_json_err_msg = NULL;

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

#define MORA_RE_MAX_GROUPS 16
#define MORA_RE_MAX_SLOTS (MORA_RE_MAX_GROUPS * 2)
#define MORA_RE_MAX_QUANT 256

typedef enum {
    MORA_RE_MATCH = 0,
    MORA_RE_BYTE,
    MORA_RE_SPLIT,
    MORA_RE_JMP,
    MORA_RE_SAVE,
    MORA_RE_ASSERT_START,
    MORA_RE_ASSERT_END
} MoraReOp;

typedef struct {
    MoraReOp op;
    uint32_t bm[8];
    size_t out1;
    size_t out2;
    size_t slot;
} MoraReInst;

typedef struct {
    MoraReInst *insts;
    size_t len;
    size_t cap;
    size_t num_groups;
} MoraReProg;

typedef struct {
    const char *p;
    size_t pos;
    size_t len;
    size_t next_group;
    MoraReProg *prog;
} MoraReParser;

static void mora_bm_zero(uint32_t bm[8]) {
    memset(bm, 0, sizeof(uint32_t) * 8u);
}

static void mora_bm_set(uint32_t bm[8], uint8_t b) {
    bm[b >> 5] |= (1u << (b & 31u));
}

static bool mora_bm_has(const uint32_t bm[8], uint8_t b) {
    return (bm[b >> 5] & (1u << (b & 31u))) != 0u;
}

static void mora_bm_set_digit(uint32_t bm[8], bool neg) {
    for (int c = 0; c < 256; c++) {
        bool is_d = (c >= '0' && c <= '9');
        if (is_d ^ neg) mora_bm_set(bm, (uint8_t)c);
    }
}

static void mora_bm_set_word(uint32_t bm[8], bool neg) {
    for (int c = 0; c < 256; c++) {
        bool is_w = (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_';
        if (is_w ^ neg) mora_bm_set(bm, (uint8_t)c);
    }
}

static void mora_bm_set_space(uint32_t bm[8], bool neg) {
    for (int c = 0; c < 256; c++) {
        bool is_s = (c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == 0x0b || c == 0x0c);
        if (is_s ^ neg) mora_bm_set(bm, (uint8_t)c);
    }
}

static size_t mora_re_emit(MoraReProg *p, MoraReOp op) {
    if (p->len >= p->cap) {
        size_t ncap = p->cap == 0u ? 32u : p->cap * 2u;
        MoraReInst *ni = (MoraReInst *)realloc(p->insts, ncap * sizeof(MoraReInst));
        if (!ni) { fprintf(stderr, "mora native OOM (regex)\n"); exit(1); }
        p->insts = ni;
        p->cap = ncap;
    }
    size_t idx = p->len++;
    memset(&p->insts[idx], 0, sizeof(MoraReInst));
    p->insts[idx].op = op;
    p->insts[idx].out1 = (size_t)-1;
    p->insts[idx].out2 = (size_t)-1;
    return idx;
}

static void mora_re_patch(MoraReProg *p, size_t idx, size_t target) {
    MoraReInst *in = &p->insts[idx];
    if (in->op == MORA_RE_SPLIT) {
        if (in->out1 == (size_t)-1) in->out1 = target;
        if (in->out2 == (size_t)-1) in->out2 = target;
    } else if (in->op != MORA_RE_MATCH) {
        in->out1 = target;
    }
}

static void mora_re_fail(const char *msg) {
    fprintf(stderr, "error[E0401]: regex: %s\n", msg);
    exit(1);
}

typedef struct {
    size_t entry;
    size_t exit_jmp;
} MoraReFrag;

static MoraReFrag mora_re_clone_frag(MoraReProg *p, const char *pat, size_t start_pos, size_t end_pos);

static bool mora_re_parse_escape_bm(MoraReParser *ps, uint32_t bm[8], int *single_ch) {
    ps->pos++;
    if (ps->pos >= ps->len) mora_re_fail("escape '\\' di akhir pola regex");
    uint8_t c = (uint8_t)ps->p[ps->pos++];
    *single_ch = -1;
    if (c == 'd') { mora_bm_set_digit(bm, false); return false; }
    if (c == 'D') { mora_bm_set_digit(bm, true); return true; }
    if (c == 'w') { mora_bm_set_word(bm, false); return false; }
    if (c == 'W') { mora_bm_set_word(bm, true); return true; }
    if (c == 's') { mora_bm_set_space(bm, false); return false; }
    if (c == 'S') { mora_bm_set_space(bm, true); return true; }
    uint8_t lit = c;
    if (c == 'n') lit = '\n';
    else if (c == 'r') lit = '\r';
    else if (c == 't') lit = '\t';
    mora_bm_set(bm, lit);
    *single_ch = (int)lit;
    return false;
}

static uint8_t mora_re_parse_class_single(MoraReParser *ps) {
    if (ps->pos >= ps->len) mora_re_fail("rentang '[' tidak lengkap");
    if (ps->p[ps->pos] == '\\') {
        uint32_t tmp[8];
        mora_bm_zero(tmp);
        int ch = -1;
        mora_re_parse_escape_bm(ps, tmp, &ch);
        if (ch < 0) mora_re_fail("ujung rentang '[' tidak valid");
        return (uint8_t)ch;
    }
    return (uint8_t)ps->p[ps->pos++];
}

static MoraReFrag mora_re_parse_alt(MoraReParser *ps);

static MoraReFrag mora_re_parse_atom(MoraReParser *ps, size_t *atom_start, size_t *atom_end) {
    if (ps->pos >= ps->len) mora_re_fail("pola regex berakhir tak terduga");
    *atom_start = ps->pos;
    char ch = ps->p[ps->pos];
    if (ch == '^') {
        ps->pos++;
        *atom_end = ps->pos;
        size_t a = mora_re_emit(ps->prog, MORA_RE_ASSERT_START);
        size_t j = mora_re_emit(ps->prog, MORA_RE_JMP);
        mora_re_patch(ps->prog, a, j);
        MoraReFrag f = {a, j};
        return f;
    }
    if (ch == '$') {
        ps->pos++;
        *atom_end = ps->pos;
        size_t a = mora_re_emit(ps->prog, MORA_RE_ASSERT_END);
        size_t j = mora_re_emit(ps->prog, MORA_RE_JMP);
        mora_re_patch(ps->prog, a, j);
        MoraReFrag f = {a, j};
        return f;
    }
    if (ch == '.') {
        ps->pos++;
        *atom_end = ps->pos;
        size_t b = mora_re_emit(ps->prog, MORA_RE_BYTE);
        for (int i = 0; i < 256; i++) {
            if (i != '\n') mora_bm_set(ps->prog->insts[b].bm, (uint8_t)i);
        }
        size_t j = mora_re_emit(ps->prog, MORA_RE_JMP);
        mora_re_patch(ps->prog, b, j);
        MoraReFrag f = {b, j};
        return f;
    }
    if (ch == '(') {
        ps->pos++;
        bool non_cap = (ps->pos + 1 < ps->len && ps->p[ps->pos] == '?' && ps->p[ps->pos + 1] == ':');
        if (non_cap) {
            ps->pos += 2;
            MoraReFrag inner = mora_re_parse_alt(ps);
            if (ps->pos >= ps->len || ps->p[ps->pos] != ')') mora_re_fail("tanda ')' penutup tidak ditemukan");
            ps->pos++;
            *atom_end = ps->pos;
            return inner;
        }
        size_t gid = ps->next_group;
        if (gid >= MORA_RE_MAX_GROUPS) mora_re_fail("jumlah capturing group melebihi batas");
        ps->next_group++;
        size_t s_open = mora_re_emit(ps->prog, MORA_RE_SAVE);
        ps->prog->insts[s_open].slot = gid * 2u;
        MoraReFrag inner = mora_re_parse_alt(ps);
        if (ps->pos >= ps->len || ps->p[ps->pos] != ')') mora_re_fail("tanda ')' penutup tidak ditemukan");
        ps->pos++;
        *atom_end = ps->pos;
        size_t s_close = mora_re_emit(ps->prog, MORA_RE_SAVE);
        ps->prog->insts[s_close].slot = gid * 2u + 1u;
        mora_re_patch(ps->prog, s_open, inner.entry);
        mora_re_patch(ps->prog, inner.exit_jmp, s_close);
        MoraReFrag f = {s_open, s_close};
        return f;
    }
    if (ch == '[') {
        ps->pos++;
        bool neg = false;
        if (ps->pos < ps->len && ps->p[ps->pos] == '^') {
            neg = true;
            ps->pos++;
        }
        uint32_t bm[8];
        mora_bm_zero(bm);
        bool first = true;
        bool closed = false;
        while (ps->pos < ps->len) {
            uint8_t cur = (uint8_t)ps->p[ps->pos];
            if (cur == ']' && !first) {
                ps->pos++;
                closed = true;
                break;
            }
            first = false;
            if (cur == '\\') {
                uint32_t tbm[8];
                mora_bm_zero(tbm);
                int sch = -1;
                if (mora_re_parse_escape_bm(ps, tbm, &sch)) mora_re_fail("escape negasi di dalam [...] tidak didukung");
                if (sch >= 0 && ps->pos + 1 < ps->len && ps->p[ps->pos] == '-' && ps->p[ps->pos + 1] != ']') {
                    ps->pos++;
                    uint8_t hi = mora_re_parse_class_single(ps);
                    if ((uint8_t)sch > hi) mora_re_fail("rentang kelas karakter terbalik");
                    for (int c = sch; c <= (int)hi; c++) mora_bm_set(bm, (uint8_t)c);
                } else {
                    for (int i = 0; i < 8; i++) bm[i] |= tbm[i];
                }
            } else {
                ps->pos++;
                if (ps->pos + 1 < ps->len && ps->p[ps->pos] == '-' && ps->p[ps->pos + 1] != ']') {
                    ps->pos++;
                    uint8_t hi = mora_re_parse_class_single(ps);
                    if (cur > hi) mora_re_fail("rentang kelas karakter terbalik");
                    for (int c = (int)cur; c <= (int)hi; c++) mora_bm_set(bm, (uint8_t)c);
                } else {
                    mora_bm_set(bm, cur);
                }
            }
        }
        if (!closed) mora_re_fail("kelas karakter '[' tidak ditutup ']'");
        if (neg) {
            for (int i = 0; i < 8; i++) bm[i] = ~bm[i];
        }
        *atom_end = ps->pos;
        size_t b = mora_re_emit(ps->prog, MORA_RE_BYTE);
        memcpy(ps->prog->insts[b].bm, bm, sizeof(bm));
        size_t j = mora_re_emit(ps->prog, MORA_RE_JMP);
        mora_re_patch(ps->prog, b, j);
        MoraReFrag f = {b, j};
        return f;
    }
    if (ch == '\\') {
        uint32_t bm[8];
        mora_bm_zero(bm);
        int sch = -1;
        mora_re_parse_escape_bm(ps, bm, &sch);
        *atom_end = ps->pos;
        size_t b = mora_re_emit(ps->prog, MORA_RE_BYTE);
        memcpy(ps->prog->insts[b].bm, bm, sizeof(bm));
        size_t j = mora_re_emit(ps->prog, MORA_RE_JMP);
        mora_re_patch(ps->prog, b, j);
        MoraReFrag f = {b, j};
        return f;
    }
    if (ch == '*' || ch == '+' || ch == '?' || ch == '{') {
        mora_re_fail("kuantifier tanpa atom sebelumnya");
    }
    ps->pos++;
    *atom_end = ps->pos;
    size_t b = mora_re_emit(ps->prog, MORA_RE_BYTE);
    mora_bm_set(ps->prog->insts[b].bm, (uint8_t)ch);
    size_t j = mora_re_emit(ps->prog, MORA_RE_JMP);
    mora_re_patch(ps->prog, b, j);
    MoraReFrag f = {b, j};
    return f;
}

static size_t mora_re_parse_uint(MoraReParser *ps, bool *ok) {
    size_t st = ps->pos, val = 0u;
    while (ps->pos < ps->len && ps->p[ps->pos] >= '0' && ps->p[ps->pos] <= '9') {
        val = val * 10u + (size_t)(ps->p[ps->pos] - '0');
        ps->pos++;
    }
    *ok = (ps->pos > st);
    return val;
}

static MoraReFrag mora_re_parse_quant(MoraReParser *ps) {
    size_t a_start = 0u, a_end = 0u;
    MoraReFrag cur = mora_re_parse_atom(ps, &a_start, &a_end);
    while (ps->pos < ps->len) {
        char q = ps->p[ps->pos];
        size_t min_n = 0u, max_n = 0u;
        bool has_max = true;
        if (q == '*') {
            ps->pos++;
            min_n = 0u;
            has_max = false;
        } else if (q == '+') {
            ps->pos++;
            min_n = 1u;
            has_max = false;
        } else if (q == '?') {
            ps->pos++;
            min_n = 0u;
            max_n = 1u;
        } else if (q == '{') {
            size_t save = ps->pos;
            ps->pos++;
            bool ok1 = false;
            min_n = mora_re_parse_uint(ps, &ok1);
            if (!ok1 || min_n > MORA_RE_MAX_QUANT) mora_re_fail("kuantifier {n,m} tidak valid");
            if (ps->pos < ps->len && ps->p[ps->pos] == ',') {
                ps->pos++;
                if (ps->pos < ps->len && ps->p[ps->pos] == '}') {
                    ps->pos++;
                    has_max = false;
                } else {
                    bool ok2 = false;
                    max_n = mora_re_parse_uint(ps, &ok2);
                    if (!ok2 || max_n > MORA_RE_MAX_QUANT || max_n < min_n || ps->pos >= ps->len || ps->p[ps->pos] != '}') {
                        mora_re_fail("rentang {n,m} tidak valid");
                    }
                    ps->pos++;
                }
            } else if (ps->pos < ps->len && ps->p[ps->pos] == '}') {
                ps->pos++;
                max_n = min_n;
            } else {
                ps->pos = save;
                break;
            }
        } else {
            break;
        }
        bool greedy = true;
        if (ps->pos < ps->len && ps->p[ps->pos] == '?') {
            ps->pos++;
            greedy = false;
        }
        size_t head = mora_re_emit(ps->prog, MORA_RE_JMP);
        size_t tail = head;
        // Drop the initially emitted atom from `cur`? Simpler: reuse `cur` for rep 0 if min >= 1 or wrap it directly!
        if (min_n == 0u && !has_max) {
            size_t out_j = mora_re_emit(ps->prog, MORA_RE_JMP);
            size_t sp = mora_re_emit(ps->prog, MORA_RE_SPLIT);
            ps->prog->insts[sp].out1 = greedy ? cur.entry : out_j;
            ps->prog->insts[sp].out2 = greedy ? out_j : cur.entry;
            mora_re_patch(ps->prog, head, sp);
            mora_re_patch(ps->prog, cur.exit_jmp, sp);
            cur.entry = head;
            cur.exit_jmp = out_j;
        } else if (min_n == 1u && !has_max) {
            size_t out_j = mora_re_emit(ps->prog, MORA_RE_JMP);
            size_t sp = mora_re_emit(ps->prog, MORA_RE_SPLIT);
            ps->prog->insts[sp].out1 = greedy ? cur.entry : out_j;
            ps->prog->insts[sp].out2 = greedy ? out_j : cur.entry;
            mora_re_patch(ps->prog, head, cur.entry);
            mora_re_patch(ps->prog, cur.exit_jmp, sp);
            cur.entry = head;
            cur.exit_jmp = out_j;
        } else if (min_n == 0u && has_max && max_n == 1u) {
            size_t out_j = mora_re_emit(ps->prog, MORA_RE_JMP);
            size_t sp = mora_re_emit(ps->prog, MORA_RE_SPLIT);
            ps->prog->insts[sp].out1 = greedy ? cur.entry : out_j;
            ps->prog->insts[sp].out2 = greedy ? out_j : cur.entry;
            mora_re_patch(ps->prog, head, sp);
            mora_re_patch(ps->prog, cur.exit_jmp, out_j);
            cur.entry = head;
            cur.exit_jmp = out_j;
        } else {
            // General {min, max} using clean sub-slice re-compilation on `ps->p[a_start..a_end]`
            // First emit `min_n` mandatory copies (reusing `cur` for first if min_n >= 1)
            size_t used_first = 0u;
            if (min_n >= 1u) {
                mora_re_patch(ps->prog, tail, cur.entry);
                tail = cur.exit_jmp;
                used_first = 1u;
            }
            for (size_t r = used_first; r < min_n; r++) {
                MoraReFrag cp = mora_re_clone_frag(ps->prog, ps->p, a_start, a_end);
                mora_re_patch(ps->prog, tail, cp.entry);
                tail = cp.exit_jmp;
            }
            if (!has_max) {
                size_t out_j = mora_re_emit(ps->prog, MORA_RE_JMP);
                MoraReFrag cp = mora_re_clone_frag(ps->prog, ps->p, a_start, a_end);
                size_t sp = mora_re_emit(ps->prog, MORA_RE_SPLIT);
                ps->prog->insts[sp].out1 = greedy ? cp.entry : out_j;
                ps->prog->insts[sp].out2 = greedy ? out_j : cp.entry;
                mora_re_patch(ps->prog, tail, sp);
                mora_re_patch(ps->prog, cp.exit_jmp, sp);
                tail = out_j;
            } else {
                size_t opt_c = max_n - min_n;
                for (size_t r = 0u; r < opt_c; r++) {
                    MoraReFrag cp = (r == 0u && used_first == 0u) ? cur : mora_re_clone_frag(ps->prog, ps->p, a_start, a_end);
                    size_t out_j = mora_re_emit(ps->prog, MORA_RE_JMP);
                    size_t sp = mora_re_emit(ps->prog, MORA_RE_SPLIT);
                    ps->prog->insts[sp].out1 = greedy ? cp.entry : out_j;
                    ps->prog->insts[sp].out2 = greedy ? out_j : cp.entry;
                    mora_re_patch(ps->prog, tail, sp);
                    mora_re_patch(ps->prog, cp.exit_jmp, out_j);
                    tail = out_j;
                }
                if (min_n == 0u && opt_c == 0u) {
                    // {0}
                    tail = head;
                }
            }
            cur.entry = head;
            cur.exit_jmp = tail;
        }
    }
    return cur;
}

static MoraReFrag mora_re_clone_frag(MoraReProg *prog, const char *pat, size_t start_pos, size_t end_pos) {
    MoraReParser sub;
    sub.p = pat;
    sub.pos = start_pos;
    sub.len = end_pos;
    sub.next_group = MORA_RE_MAX_GROUPS; // non-capturing for extra {n,m} unrolls
    sub.prog = prog;
    // Wait: if inner has '(' group, don't fail on gid >= MAX_GROUPS; preserve non-capturing
    size_t s0 = start_pos, s1 = end_pos;
    return mora_re_parse_atom(&sub, &s0, &s1);
}

static MoraReFrag mora_re_parse_concat(MoraReParser *ps) {
    size_t head = mora_re_emit(ps->prog, MORA_RE_JMP);
    size_t tail = head;
    while (ps->pos < ps->len) {
        char ch = ps->p[ps->pos];
        if (ch == ')' || ch == '|') break;
        MoraReFrag item = mora_re_parse_quant(ps);
        mora_re_patch(ps->prog, tail, item.entry);
        tail = item.exit_jmp;
    }
    MoraReFrag f = {head, tail};
    return f;
}

static MoraReFrag mora_re_parse_alt(MoraReParser *ps) {
    MoraReFrag first = mora_re_parse_concat(ps);
    if (ps->pos >= ps->len || ps->p[ps->pos] != '|') {
        return first;
    }
    size_t out_j = mora_re_emit(ps->prog, MORA_RE_JMP);
    mora_re_patch(ps->prog, first.exit_jmp, out_j);
    size_t cur_entry = first.entry;
    while (ps->pos < ps->len && ps->p[ps->pos] == '|') {
        ps->pos++;
        MoraReFrag br = mora_re_parse_concat(ps);
        mora_re_patch(ps->prog, br.exit_jmp, out_j);
        size_t sp = mora_re_emit(ps->prog, MORA_RE_SPLIT);
        ps->prog->insts[sp].out1 = cur_entry;
        ps->prog->insts[sp].out2 = br.entry;
        cur_entry = sp;
    }
    MoraReFrag f = {cur_entry, out_j};
    return f;
}

static MoraReProg mora_re_compile(const char *pattern) {
    const char *p = pattern ? pattern : "";
    MoraReProg prog;
    prog.insts = NULL;
    prog.len = 0u;
    prog.cap = 0u;
    prog.num_groups = 1u;
    MoraReParser ps;
    ps.p = p;
    ps.pos = 0u;
    ps.len = strlen(p);
    ps.next_group = 1u;
    ps.prog = &prog;

    size_t s0 = mora_re_emit(&prog, MORA_RE_SAVE);
    prog.insts[s0].slot = 0u;
    MoraReFrag body = mora_re_parse_alt(&ps);
    if (ps.pos < ps.len) mora_re_fail("tanda ')' penutup tanpa pembuka");
    size_t s1 = mora_re_emit(&prog, MORA_RE_SAVE);
    prog.insts[s1].slot = 1u;
    size_t m = mora_re_emit(&prog, MORA_RE_MATCH);
    mora_re_patch(&prog, s0, body.entry);
    mora_re_patch(&prog, body.exit_jmp, s1);
    mora_re_patch(&prog, s1, m);
    prog.num_groups = ps.next_group;
    return prog;
}

typedef struct {
    size_t pc;
    int64_t slots[MORA_RE_MAX_SLOTS];
} MoraReThread;

static void mora_re_add_thread(
    const MoraReProg *prog,
    MoraReThread *list,
    size_t *list_len,
    uint8_t *vis,
    size_t pc,
    const int64_t slots[MORA_RE_MAX_SLOTS],
    size_t pos,
    size_t text_len
) {
    if (vis[pc]) return;
    vis[pc] = 1u;
    const MoraReInst *in = &prog->insts[pc];
    if (in->op == MORA_RE_JMP) {
        mora_re_add_thread(prog, list, list_len, vis, in->out1, slots, pos, text_len);
    } else if (in->op == MORA_RE_SPLIT) {
        mora_re_add_thread(prog, list, list_len, vis, in->out1, slots, pos, text_len);
        mora_re_add_thread(prog, list, list_len, vis, in->out2, slots, pos, text_len);
    } else if (in->op == MORA_RE_SAVE) {
        int64_t ns[MORA_RE_MAX_SLOTS];
        memcpy(ns, slots, sizeof(ns));
        if (in->slot < MORA_RE_MAX_SLOTS) ns[in->slot] = (int64_t)pos;
        mora_re_add_thread(prog, list, list_len, vis, in->out1, ns, pos, text_len);
    } else if (in->op == MORA_RE_ASSERT_START) {
        if (pos == 0u) mora_re_add_thread(prog, list, list_len, vis, in->out1, slots, pos, text_len);
    } else if (in->op == MORA_RE_ASSERT_END) {
        if (pos == text_len) mora_re_add_thread(prog, list, list_len, vis, in->out1, slots, pos, text_len);
    } else {
        size_t idx = (*list_len)++;
        list[idx].pc = pc;
        memcpy(list[idx].slots, slots, sizeof(int64_t) * MORA_RE_MAX_SLOTS);
    }
}

static bool mora_re_search_from(
    const MoraReProg *prog,
    const uint8_t *text,
    size_t n,
    size_t start_pos,
    int64_t out_slots[MORA_RE_MAX_SLOTS]
) {
    MoraReThread *cur = (MoraReThread *)malloc(prog->len * sizeof(MoraReThread));
    MoraReThread *next = (MoraReThread *)malloc(prog->len * sizeof(MoraReThread));
    uint8_t *vis = (uint8_t *)malloc(prog->len);
    if (!cur || !next || !vis) { fprintf(stderr, "mora native OOM (regex vm)\n"); exit(1); }

    bool found_any = false;
    for (size_t start = start_pos; start <= n; start++) {
        if (n > 0u && start < n && ((text[start] & 0xC0u) == 0x80u)) continue;
        size_t cur_len = 0u;
        memset(vis, 0, prog->len);
        int64_t init_slots[MORA_RE_MAX_SLOTS];
        for (size_t k = 0u; k < MORA_RE_MAX_SLOTS; k++) init_slots[k] = -1;
        mora_re_add_thread(prog, cur, &cur_len, vis, 0u, init_slots, start, n);

        bool has_best = false;
        int64_t best[MORA_RE_MAX_SLOTS];
        size_t pos = start;
        for (;;) {
            size_t next_len = 0u;
            memset(vis, 0, prog->len);
            for (size_t ti = 0u; ti < cur_len; ti++) {
                size_t pc = cur[ti].pc;
                const MoraReInst *in = &prog->insts[pc];
                if (in->op == MORA_RE_MATCH) {
                    has_best = true;
                    memcpy(best, cur[ti].slots, sizeof(best));
                    break;
                }
                if (in->op == MORA_RE_BYTE && pos < n && mora_bm_has(in->bm, text[pos])) {
                    mora_re_add_thread(prog, next, &next_len, vis, in->out1, cur[ti].slots, pos + 1u, n);
                }
            }
            if (pos >= n || next_len == 0u) {
                if (has_best) {
                    memcpy(out_slots, best, sizeof(best));
                    found_any = true;
                }
                break;
            }
            MoraReThread *tmp = cur; cur = next; next = tmp;
            cur_len = next_len;
            pos++;
        }
        if (found_any) break;
    }

    free(cur);
    free(next);
    free(vis);
    return found_any;
}

static bool mora_regex_is_match(const char *pat, const char *text) {
    MoraReProg prog = mora_re_compile(pat);
    const char *t = text ? text : "";
    int64_t slots[MORA_RE_MAX_SLOTS];
    bool ok = mora_re_search_from(&prog, (const uint8_t *)t, strlen(t), 0u, slots);
    free(prog.insts);
    return ok;
}

static const char *mora_regex_find_raw(MoraArena *a, const char *pat, const char *text, bool *out_found) {
    *out_found = false;
    MoraReProg prog = mora_re_compile(pat);
    const char *t = text ? text : "";
    int64_t slots[MORA_RE_MAX_SLOTS];
    if (!mora_re_search_from(&prog, (const uint8_t *)t, strlen(t), 0u, slots) || slots[0] < 0 || slots[1] < slots[0]) {
        free(prog.insts);
        return "";
    }
    free(prog.insts);
    size_t len = (size_t)(slots[1] - slots[0]);
    char *out = (char *)mora_arena_alloc(a, len + 1u);
    if (len > 0u) memcpy(out, t + slots[0], len);
    out[len] = '\0';
    *out_found = true;
    return out;
}

static MoraList mora_regex_find_all(MoraArena *a, const char *pat, const char *text) {
    MoraReProg prog = mora_re_compile(pat);
    const char *t = text ? text : "";
    size_t n = strlen(t);
    MoraList out = mora_list_new(sizeof(const char *), 0u);
    size_t pos = 0u;
    int64_t slots[MORA_RE_MAX_SLOTS];
    while (pos <= n) {
        if (!mora_re_search_from(&prog, (const uint8_t *)t, n, pos, slots) || slots[0] < 0 || slots[1] < slots[0]) {
            break;
        }
        size_t s = (size_t)slots[0], e = (size_t)slots[1];
        size_t slen = e - s;
        char *seg = (char *)mora_arena_alloc(a, slen + 1u);
        if (slen > 0u) memcpy(seg, t + s, slen);
        seg[slen] = '\0';
        mora_list_push_raw(&out, &seg, sizeof(const char *), NULL);
        pos = (e > pos) ? e : (pos + 1u);
    }
    free(prog.insts);
    return out;
}

static const char *mora_regex_replace(MoraArena *a, const char *pat, const char *text, const char *repl) {
    MoraReProg prog = mora_re_compile(pat);
    const char *t = text ? text : "";
    const char *r = repl ? repl : "";
    size_t n = strlen(t), rlen = strlen(r);
    MoraStrBuf sb;
    mora_sb_init(&sb);
    size_t last = 0u, pos = 0u;
    int64_t slots[MORA_RE_MAX_SLOTS];
    while (pos <= n) {
        if (!mora_re_search_from(&prog, (const uint8_t *)t, n, pos, slots) || slots[0] < 0 || slots[1] < slots[0]) {
            break;
        }
        size_t s = (size_t)slots[0], e = (size_t)slots[1];
        if (s > last) mora_sb_push_bytes(&sb, t + last, s - last);
        size_t ri = 0u;
        while (ri < rlen) {
            if (r[ri] == '$' && ri + 1u < rlen) {
                if (r[ri + 1u] == '$') {
                    mora_sb_push_bytes(&sb, "$", 1u);
                    ri += 2u;
                    continue;
                }
                if (r[ri + 1u] >= '0' && r[ri + 1u] <= '9') {
                    size_t g = (size_t)(r[ri + 1u] - '0');
                    if (g < prog.num_groups && slots[g * 2u] >= 0 && slots[g * 2u + 1u] >= slots[g * 2u]) {
                        size_t gs = (size_t)slots[g * 2u], ge = (size_t)slots[g * 2u + 1u];
                        if (ge > gs) mora_sb_push_bytes(&sb, t + gs, ge - gs);
                    }
                    ri += 2u;
                    continue;
                }
            }
            mora_sb_push_bytes(&sb, &r[ri], 1u);
            ri++;
        }
        last = e;
        if (e > pos) {
            pos = e;
        } else {
            if (e < n) mora_sb_push_bytes(&sb, t + e, 1u);
            last = (e + 1u <= n) ? (e + 1u) : n;
            pos = e + 1u;
        }
    }
    if (last < n) mora_sb_push_bytes(&sb, t + last, n - last);
    free(prog.insts);
    return mora_sb_finish(a, &sb);
}

static MoraList mora_regex_captures_raw(MoraArena *a, const char *pat, const char *text, bool *out_found) {
    *out_found = false;
    MoraReProg prog = mora_re_compile(pat);
    const char *t = text ? text : "";
    int64_t slots[MORA_RE_MAX_SLOTS];
    if (!mora_re_search_from(&prog, (const uint8_t *)t, strlen(t), 0u, slots)) {
        free(prog.insts);
        return mora_list_new(sizeof(const char *), 0u);
    }
    MoraList out = mora_list_new(sizeof(const char *), prog.num_groups);
    const char **arr = (const char **)out.buf->data;
    for (size_t g = 0u; g < prog.num_groups; g++) {
        if (slots[g * 2u] >= 0 && slots[g * 2u + 1u] >= slots[g * 2u]) {
            size_t gs = (size_t)slots[g * 2u], ge = (size_t)slots[g * 2u + 1u];
            char *seg = (char *)mora_arena_alloc(a, ge - gs + 1u);
            if (ge > gs) memcpy(seg, t + gs, ge - gs);
            seg[ge - gs] = '\0';
            arr[g] = seg;
        } else {
            arr[g] = "";
        }
    }
    free(prog.insts);
    *out_found = true;
    return out;
}

/* ==== Pure-C99 FIPS 197 AES-128/256 + NIST SP 800-38D GCM ==== */

static const uint8_t MORA_AES_SBOX[256] = {
    0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76,
    0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0,
    0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15,
    0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75,
    0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84,
    0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf,
    0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8,
    0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2,
    0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73,
    0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb,
    0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79,
    0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08,
    0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a,
    0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e,
    0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf,
    0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16
};

static const uint8_t MORA_AES_RCON[11] = {
    0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36
};

typedef struct {
    uint8_t rk[240];
    size_t nr;
} MoraAesKey;

static bool mora_aes_init(MoraAesKey *ctx, const uint8_t *key, size_t key_len) {
    size_t nk = 0u;
    if (key_len == 16u) { nk = 4u; ctx->nr = 10u; }
    else if (key_len == 32u) { nk = 8u; ctx->nr = 14u; }
    else return false;
    memcpy(ctx->rk, key, key_len);
    size_t total_words = 4u * (ctx->nr + 1u);
    for (size_t i = nk; i < total_words; i++) {
        uint8_t t[4] = {
            ctx->rk[(i - 1u) * 4u + 0u],
            ctx->rk[(i - 1u) * 4u + 1u],
            ctx->rk[(i - 1u) * 4u + 2u],
            ctx->rk[(i - 1u) * 4u + 3u]
        };
        if ((i % nk) == 0u) {
            uint8_t n0 = (uint8_t)(MORA_AES_SBOX[t[1]] ^ MORA_AES_RCON[i / nk]);
            uint8_t n1 = MORA_AES_SBOX[t[2]];
            uint8_t n2 = MORA_AES_SBOX[t[3]];
            uint8_t n3 = MORA_AES_SBOX[t[0]];
            t[0] = n0; t[1] = n1; t[2] = n2; t[3] = n3;
        } else if (nk > 6u && (i % nk) == 4u) {
            t[0] = MORA_AES_SBOX[t[0]];
            t[1] = MORA_AES_SBOX[t[1]];
            t[2] = MORA_AES_SBOX[t[2]];
            t[3] = MORA_AES_SBOX[t[3]];
        }
        size_t prev = (i - nk) * 4u;
        size_t cur = i * 4u;
        for (size_t j = 0u; j < 4u; j++) ctx->rk[cur + j] = (uint8_t)(ctx->rk[prev + j] ^ t[j]);
    }
    return true;
}

static uint8_t mora_aes_xtime(uint8_t x) {
    return (uint8_t)((x << 1) ^ (((x >> 7) & 1u) * 0x1bu));
}

static void mora_aes_encrypt_block(const MoraAesKey *ctx, const uint8_t in[16], uint8_t out[16]) {
    uint8_t s[16];
    for (size_t i = 0u; i < 16u; i++) s[i] = (uint8_t)(in[i] ^ ctx->rk[i]);
    for (size_t round = 1u; round <= ctx->nr; round++) {
        for (size_t i = 0u; i < 16u; i++) s[i] = MORA_AES_SBOX[s[i]];
        uint8_t t1 = s[1]; s[1] = s[5]; s[5] = s[9]; s[9] = s[13]; s[13] = t1;
        uint8_t t2 = s[2]; s[2] = s[10]; s[10] = t2;
        uint8_t t6 = s[6]; s[6] = s[14]; s[14] = t6;
        uint8_t t3 = s[15]; s[15] = s[11]; s[11] = s[7]; s[7] = s[3]; s[3] = t3;
        if (round < ctx->nr) {
            for (size_t c = 0u; c < 4u; c++) {
                size_t i = c * 4u;
                uint8_t a0 = s[i], a1 = s[i + 1u], a2 = s[i + 2u], a3 = s[i + 3u];
                uint8_t tt = (uint8_t)(a0 ^ a1 ^ a2 ^ a3);
                s[i + 0u] = (uint8_t)(a0 ^ tt ^ mora_aes_xtime((uint8_t)(a0 ^ a1)));
                s[i + 1u] = (uint8_t)(a1 ^ tt ^ mora_aes_xtime((uint8_t)(a1 ^ a2)));
                s[i + 2u] = (uint8_t)(a2 ^ tt ^ mora_aes_xtime((uint8_t)(a2 ^ a3)));
                s[i + 3u] = (uint8_t)(a3 ^ tt ^ mora_aes_xtime((uint8_t)(a3 ^ a0)));
            }
        }
        size_t rk_off = round * 16u;
        for (size_t i = 0u; i < 16u; i++) s[i] = (uint8_t)(s[i] ^ ctx->rk[rk_off + i]);
    }
    memcpy(out, s, 16u);
}

static const uint8_t MORA_AES_INV_SBOX[256] = {
    0x52,0x09,0x6a,0xd5,0x30,0x36,0xa5,0x38,0xbf,0x40,0xa3,0x9e,0x81,0xf3,0xd7,0xfb,
    0x7c,0xe3,0x39,0x82,0x9b,0x2f,0xff,0x87,0x34,0x8e,0x43,0x44,0xc4,0xde,0xe9,0xcb,
    0x54,0x7b,0x94,0x32,0xa6,0xc2,0x23,0x3d,0xee,0x4c,0x95,0x0b,0x42,0xfa,0xc3,0x4e,
    0x08,0x2e,0xa1,0x66,0x28,0xd9,0x24,0xb2,0x76,0x5b,0xa2,0x49,0x6d,0x8b,0xd1,0x25,
    0x72,0xf8,0xf6,0x64,0x86,0x68,0x98,0x16,0xd4,0xa4,0x5c,0xcc,0x5d,0x65,0xb6,0x92,
    0x6c,0x70,0x48,0x50,0xfd,0xed,0xb9,0xda,0x5e,0x15,0x46,0x57,0xa7,0x8d,0x9d,0x84,
    0x90,0xd8,0xab,0x00,0x8c,0xbc,0xd3,0x0a,0xf7,0xe4,0x58,0x05,0xb8,0xb3,0x45,0x06,
    0xd0,0x2c,0x1e,0x8f,0xca,0x3f,0x0f,0x02,0xc1,0xaf,0xbd,0x03,0x01,0x13,0x8a,0x6b,
    0x3a,0x91,0x11,0x41,0x4f,0x67,0xdc,0xea,0x97,0xf2,0xcf,0xce,0xf0,0xb4,0xe6,0x73,
    0x96,0xac,0x74,0x22,0xe7,0xad,0x35,0x85,0xe2,0xf9,0x37,0xe8,0x1c,0x75,0xdf,0x6e,
    0x47,0xf1,0x1a,0x71,0x1d,0x29,0xc5,0x89,0x6f,0xb7,0x62,0x0e,0xaa,0x18,0xbe,0x1b,
    0xfc,0x56,0x3e,0x4b,0xc6,0xd2,0x79,0x20,0x9a,0xdb,0xc0,0xfe,0x78,0xcd,0x5a,0xf4,
    0x1f,0xdd,0xa8,0x33,0x88,0x07,0xc7,0x31,0xb1,0x12,0x10,0x59,0x27,0x80,0xec,0x5f,
    0x60,0x51,0x7f,0xa9,0x19,0xb5,0x4a,0x0d,0x2d,0xe5,0x7a,0x9f,0x93,0xc9,0x9c,0xef,
    0xa0,0xe0,0x3b,0x4d,0xae,0x2a,0xf5,0xb0,0xc8,0xeb,0xbb,0x3c,0x83,0x53,0x99,0x61,
    0x17,0x2b,0x04,0x7e,0xba,0x77,0xd6,0x26,0xe1,0x69,0x14,0x63,0x55,0x21,0x0c,0x7d
};

static uint8_t mora_aes_gmul(uint8_t a, uint8_t b) {
    uint8_t p = 0u;
    for (int i = 0; i < 8; i++) {
        if ((b & 1u) != 0u) p ^= a;
        uint8_t hi = (uint8_t)(a & 0x80u);
        a <<= 1;
        if (hi != 0u) a ^= 0x1bu;
        b >>= 1;
    }
    return p;
}

static void mora_aes_decrypt_block(const MoraAesKey *ctx, const uint8_t in[16], uint8_t out[16]) {
    uint8_t s[16];
    size_t nr_off = ctx->nr * 16u;
    for (size_t i = 0u; i < 16u; i++) s[i] = (uint8_t)(in[i] ^ ctx->rk[nr_off + i]);
    for (size_t round = ctx->nr; round-- > 0u;) {
        uint8_t t1 = s[13]; s[13] = s[9]; s[9] = s[5]; s[5] = s[1]; s[1] = t1;
        uint8_t t2 = s[2]; s[2] = s[10]; s[10] = t2;
        uint8_t t6 = s[6]; s[6] = s[14]; s[14] = t6;
        uint8_t t3 = s[3]; s[3] = s[7]; s[7] = s[11]; s[11] = s[15]; s[15] = t3;
        for (size_t i = 0u; i < 16u; i++) s[i] = MORA_AES_INV_SBOX[s[i]];
        size_t rk_off = round * 16u;
        for (size_t i = 0u; i < 16u; i++) s[i] = (uint8_t)(s[i] ^ ctx->rk[rk_off + i]);
        if (round > 0u) {
            for (size_t c = 0u; c < 4u; c++) {
                size_t i = c * 4u;
                uint8_t a0 = s[i], a1 = s[i + 1u], a2 = s[i + 2u], a3 = s[i + 3u];
                s[i + 0u] = (uint8_t)(mora_aes_gmul(0x0eu, a0) ^ mora_aes_gmul(0x0bu, a1) ^ mora_aes_gmul(0x0du, a2) ^ mora_aes_gmul(0x09u, a3));
                s[i + 1u] = (uint8_t)(mora_aes_gmul(0x09u, a0) ^ mora_aes_gmul(0x0eu, a1) ^ mora_aes_gmul(0x0bu, a2) ^ mora_aes_gmul(0x0du, a3));
                s[i + 2u] = (uint8_t)(mora_aes_gmul(0x0du, a0) ^ mora_aes_gmul(0x09u, a1) ^ mora_aes_gmul(0x0eu, a2) ^ mora_aes_gmul(0x0bu, a3));
                s[i + 3u] = (uint8_t)(mora_aes_gmul(0x0bu, a0) ^ mora_aes_gmul(0x0du, a1) ^ mora_aes_gmul(0x09u, a2) ^ mora_aes_gmul(0x0eu, a3));
            }
        }
    }
    memcpy(out, s, 16u);
}

static uint64_t mora_gcm_load_be64(const uint8_t *p) {
    return ((uint64_t)p[0] << 56) | ((uint64_t)p[1] << 48) | ((uint64_t)p[2] << 40) | ((uint64_t)p[3] << 32)
         | ((uint64_t)p[4] << 24) | ((uint64_t)p[5] << 16) | ((uint64_t)p[6] << 8)  | ((uint64_t)p[7]);
}

static void mora_gcm_store_be64(uint8_t *p, uint64_t v) {
    p[0] = (uint8_t)(v >> 56); p[1] = (uint8_t)(v >> 48); p[2] = (uint8_t)(v >> 40); p[3] = (uint8_t)(v >> 32);
    p[4] = (uint8_t)(v >> 24); p[5] = (uint8_t)(v >> 16); p[6] = (uint8_t)(v >> 8);  p[7] = (uint8_t)v;
}

static void mora_gcm_gf_mul(uint64_t xhi, uint64_t xlo, uint64_t yhi, uint64_t ylo, uint64_t *zhi, uint64_t *zlo) {
    uint64_t rh = 0u, rl = 0u;
    uint64_t vh = yhi, vl = ylo;
    for (int i = 0; i < 128; i++) {
        uint64_t bit = (i < 64) ? ((xhi >> (63 - i)) & 1ULL) : ((xlo >> (127 - i)) & 1ULL);
        if (bit) { rh ^= vh; rl ^= vl; }
        uint64_t lsb = vl & 1ULL;
        vl = (vl >> 1) | ((vh & 1ULL) << 63);
        vh >>= 1;
        if (lsb) vh ^= 0xe100000000000000ULL;
    }
    *zhi = rh;
    *zlo = rl;
}

static void mora_gcm_ghash(
    uint64_t h_hi, uint64_t h_lo,
    const uint8_t *aad, size_t aad_len,
    const uint8_t *ct, size_t ct_len,
    uint8_t out_s[16]
) {
    uint64_t yhi = 0u, ylo = 0u;
    for (size_t off = 0u; off < aad_len; off += 16u) {
        uint8_t blk[16] = {0};
        size_t chunk = (aad_len - off < 16u) ? (aad_len - off) : 16u;
        memcpy(blk, aad + off, chunk);
        mora_gcm_gf_mul(yhi ^ mora_gcm_load_be64(blk), ylo ^ mora_gcm_load_be64(blk + 8u), h_hi, h_lo, &yhi, &ylo);
    }
    for (size_t off = 0u; off < ct_len; off += 16u) {
        uint8_t blk[16] = {0};
        size_t chunk = (ct_len - off < 16u) ? (ct_len - off) : 16u;
        memcpy(blk, ct + off, chunk);
        mora_gcm_gf_mul(yhi ^ mora_gcm_load_be64(blk), ylo ^ mora_gcm_load_be64(blk + 8u), h_hi, h_lo, &yhi, &ylo);
    }
    uint8_t len_blk[16];
    mora_gcm_store_be64(len_blk, (uint64_t)aad_len * 8ULL);
    mora_gcm_store_be64(len_blk + 8u, (uint64_t)ct_len * 8ULL);
    mora_gcm_gf_mul(yhi ^ mora_gcm_load_be64(len_blk), ylo ^ mora_gcm_load_be64(len_blk + 8u), h_hi, h_lo, &yhi, &ylo);
    mora_gcm_store_be64(out_s, yhi);
    mora_gcm_store_be64(out_s + 8u, ylo);
}

static void mora_gcm_inc32(uint8_t cb[16]) {
    uint32_t n = ((uint32_t)cb[12] << 24) | ((uint32_t)cb[13] << 16) | ((uint32_t)cb[14] << 8) | (uint32_t)cb[15];
    n += 1u;
    cb[12] = (uint8_t)(n >> 24); cb[13] = (uint8_t)(n >> 16); cb[14] = (uint8_t)(n >> 8); cb[15] = (uint8_t)n;
}

static void mora_gcm_gctr(const MoraAesKey *aes, const uint8_t icb[16], const uint8_t *in, size_t len, uint8_t *out) {
    uint8_t cb[16];
    memcpy(cb, icb, 16u);
    for (size_t off = 0u; off < len; off += 16u) {
        uint8_t ks[16];
        mora_aes_encrypt_block(aes, cb, ks);
        size_t chunk = (len - off < 16u) ? (len - off) : 16u;
        for (size_t i = 0u; i < chunk; i++) out[off + i] = (uint8_t)(in[off + i] ^ ks[i]);
        mora_gcm_inc32(cb);
    }
}

static MoraBytes mora_crypto_aes_gcm_encrypt(MoraBytes key, MoraBytes nonce, MoraBytes pt, MoraBytes aad) {
    const uint8_t *kptr = (key.buf && key.len > 0u) ? (key.buf->data + key.off) : NULL;
    const uint8_t *nptr = (nonce.buf && nonce.len > 0u) ? (nonce.buf->data + nonce.off) : NULL;
    const uint8_t *pptr = (pt.buf && pt.len > 0u) ? (pt.buf->data + pt.off) : NULL;
    const uint8_t *aptr = (aad.buf && aad.len > 0u) ? (aad.buf->data + aad.off) : NULL;

    MoraAesKey aes;
    if (!kptr || !mora_aes_init(&aes, kptr, key.len)) {
        fprintf(stderr, "mora native crypto.aes_gcm_encrypt: key harus 16 atau 32 byte\n");
        exit(1);
    }
    if (!nptr || nonce.len != 12u) {
        fprintf(stderr, "mora native crypto.aes_gcm_encrypt: nonce harus 12 byte\n");
        exit(1);
    }

    uint8_t zero[16] = {0}, hblk[16], j0[16] = {0}, ctr0[16], s[16], ej0[16];
    mora_aes_encrypt_block(&aes, zero, hblk);
    uint64_t h_hi = mora_gcm_load_be64(hblk);
    uint64_t h_lo = mora_gcm_load_be64(hblk + 8u);
    memcpy(j0, nptr, 12u);
    j0[15] = 1u;
    memcpy(ctr0, j0, 16u);
    mora_gcm_inc32(ctr0);

    size_t out_len = pt.len + 16u;
    uint8_t *buf = (uint8_t *)malloc(out_len);
    if (!buf) { fprintf(stderr, "mora native OOM (aes_gcm_encrypt)\n"); exit(1); }
    if (pt.len > 0u && pptr) mora_gcm_gctr(&aes, ctr0, pptr, pt.len, buf);

    mora_gcm_ghash(h_hi, h_lo, aptr, aad.len, buf, pt.len, s);
    mora_aes_encrypt_block(&aes, j0, ej0);
    for (size_t i = 0u; i < 16u; i++) buf[pt.len + i] = (uint8_t)(s[i] ^ ej0[i]);

    MoraBytes res = mora_bytes_from_raw(buf, out_len);
    free(buf);
    return res;
}

static MoraBytes mora_crypto_aes_gcm_decrypt_raw(MoraBytes key, MoraBytes nonce, MoraBytes ct_tag, MoraBytes aad, bool *out_ok) {
    *out_ok = false;
    MoraBytes empty = {0};
    const uint8_t *kptr = (key.buf && key.len > 0u) ? (key.buf->data + key.off) : NULL;
    const uint8_t *nptr = (nonce.buf && nonce.len > 0u) ? (nonce.buf->data + nonce.off) : NULL;
    const uint8_t *cptr = (ct_tag.buf && ct_tag.len > 0u) ? (ct_tag.buf->data + ct_tag.off) : NULL;
    const uint8_t *aptr = (aad.buf && aad.len > 0u) ? (aad.buf->data + aad.off) : NULL;

    MoraAesKey aes;
    if (!kptr || !mora_aes_init(&aes, kptr, key.len)) return empty;
    if (!nptr || nonce.len != 12u || !cptr || ct_tag.len < 16u) return empty;

    size_t ct_len = ct_tag.len - 16u;
    const uint8_t *tag = cptr + ct_len;

    uint8_t zero[16] = {0}, hblk[16], j0[16] = {0}, s[16], ej0[16];
    mora_aes_encrypt_block(&aes, zero, hblk);
    uint64_t h_hi = mora_gcm_load_be64(hblk);
    uint64_t h_lo = mora_gcm_load_be64(hblk + 8u);
    memcpy(j0, nptr, 12u);
    j0[15] = 1u;

    mora_gcm_ghash(h_hi, h_lo, aptr, aad.len, cptr, ct_len, s);
    mora_aes_encrypt_block(&aes, j0, ej0);
    uint8_t diff = 0u;
    for (size_t i = 0u; i < 16u; i++) diff |= (uint8_t)((s[i] ^ ej0[i]) ^ tag[i]);
    if (diff != 0u) return empty;

    uint8_t ctr0[16];
    memcpy(ctr0, j0, 16u);
    mora_gcm_inc32(ctr0);

    uint8_t *pt_buf = (ct_len > 0u) ? (uint8_t *)malloc(ct_len) : NULL;
    if (ct_len > 0u && !pt_buf) { fprintf(stderr, "mora native OOM (aes_gcm_decrypt)\n"); exit(1); }
    if (ct_len > 0u) mora_gcm_gctr(&aes, ctr0, cptr, ct_len, pt_buf);

    MoraBytes res = mora_bytes_from_raw(pt_buf, ct_len);
    free(pt_buf);
    *out_ok = true;
    return res;
}

/* ==== RFC 5869 HKDF-SHA256, RFC 8018 PBKDF2-HMAC-SHA256, RFC 7914 scrypt ==== */

static MoraBytes mora_crypto_hkdf_sha256(
    MoraBytes ikm,
    MoraBytes salt,
    MoraBytes info,
    int64_t out_len_i
) {
    if (out_len_i < 0 || out_len_i > 8160) {
        fprintf(stderr, "error[E0401]: panjang output 'crypto.hkdf_sha256' harus 0..=8160, ditemukan %lld\n", (long long)out_len_i);
        exit(1);
    }
    size_t out_len = (size_t)out_len_i;
    uint8_t zero_salt[32];
    memset(zero_salt, 0, sizeof(zero_salt));
    const uint8_t *sptr = (salt.len > 0u && salt.buf && salt.buf->data) ? (salt.buf->data + salt.off) : zero_salt;
    size_t slen = salt.len > 0u ? salt.len : 32u;
    const uint8_t *ikm_ptr = (ikm.len > 0u && ikm.buf && ikm.buf->data) ? (ikm.buf->data + ikm.off) : (const uint8_t *)"";
    const uint8_t *info_ptr = (info.len > 0u && info.buf && info.buf->data) ? (info.buf->data + info.off) : (const uint8_t *)"";

    uint8_t prk[32];
    mora_hmac_sha256_raw(sptr, slen, ikm_ptr, ikm.len, prk);
    if (out_len == 0u) {
        return mora_bytes_from_raw(NULL, 0u);
    }
    uint8_t *okm = (uint8_t *)malloc(out_len);
    uint8_t *msg = (uint8_t *)malloc(32u + info.len + 1u);
    if (!okm || !msg) { fprintf(stderr, "mora native OOM (hkdf)\n"); exit(1); }

    uint8_t t[32];
    size_t t_len = 0u;
    size_t pos = 0u;
    uint8_t counter = 1u;
    while (pos < out_len) {
        if (t_len > 0u) memcpy(msg, t, t_len);
        if (info.len > 0u) memcpy(msg + t_len, info_ptr, info.len);
        msg[t_len + info.len] = counter++;
        mora_hmac_sha256_raw(prk, 32u, msg, t_len + info.len + 1u, t);
        t_len = 32u;
        size_t take = (out_len - pos < 32u) ? (out_len - pos) : 32u;
        memcpy(okm + pos, t, take);
        pos += take;
    }
    MoraBytes res = mora_bytes_from_raw(okm, out_len);
    free(msg);
    free(okm);
    return res;
}

static void mora_pbkdf2_sha256_raw(
    const uint8_t *pw,
    size_t pw_len,
    const uint8_t *salt,
    size_t salt_len,
    uint32_t iters,
    uint8_t *out,
    size_t out_len
) {
    if (out_len == 0u) return;
    size_t blocks = (out_len + 31u) / 32u;
    uint8_t *sb = (uint8_t *)malloc(salt_len + 4u);
    if (!sb) { fprintf(stderr, "mora native OOM (pbkdf2)\n"); exit(1); }
    if (salt_len > 0u && salt) memcpy(sb, salt, salt_len);

    size_t pos = 0u;
    for (size_t blk = 1u; blk <= blocks; blk++) {
        uint32_t be = (uint32_t)blk;
        sb[salt_len] = (uint8_t)(be >> 24);
        sb[salt_len + 1u] = (uint8_t)(be >> 16);
        sb[salt_len + 2u] = (uint8_t)(be >> 8);
        sb[salt_len + 3u] = (uint8_t)be;

        uint8_t u[32];
        uint8_t t[32];
        mora_hmac_sha256_raw(pw, pw_len, sb, salt_len + 4u, u);
        memcpy(t, u, 32u);
        for (uint32_t it = 1u; it < iters; it++) {
            mora_hmac_sha256_raw(pw, pw_len, u, 32u, u);
            for (size_t k = 0u; k < 32u; k++) t[k] ^= u[k];
        }
        size_t take = (out_len - pos < 32u) ? (out_len - pos) : 32u;
        memcpy(out + pos, t, take);
        pos += take;
    }
    free(sb);
}

static MoraBytes mora_crypto_pbkdf2_sha256(
    MoraBytes password,
    MoraBytes salt,
    int64_t iterations,
    int64_t out_len_i
) {
    if (iterations <= 0 || iterations > 0xFFFFFFFFLL || out_len_i < 0) {
        fprintf(stderr, "error[E0401]: parameter 'crypto.pbkdf2_sha256' tidak valid\n");
        exit(1);
    }
    size_t out_len = (size_t)out_len_i;
    if (out_len == 0u) return mora_bytes_from_raw(NULL, 0u);
    const uint8_t *pw = (password.len > 0u && password.buf && password.buf->data) ? (password.buf->data + password.off) : (const uint8_t *)"";
    const uint8_t *sl = (salt.len > 0u && salt.buf && salt.buf->data) ? (salt.buf->data + salt.off) : (const uint8_t *)"";
    uint8_t *dk = (uint8_t *)malloc(out_len);
    if (!dk) { fprintf(stderr, "mora native OOM (pbkdf2 out)\n"); exit(1); }
    mora_pbkdf2_sha256_raw(pw, password.len, sl, salt.len, (uint32_t)iterations, dk, out_len);
    MoraBytes res = mora_bytes_from_raw(dk, out_len);
    free(dk);
    return res;
}
static uint32_t mora_salsa_rotl32(uint32_t v, int s) {
    return (v << s) | (v >> (32 - s));
}

static void mora_salsa20_8_core(uint32_t b[16]) {
    uint32_t x[16];
    memcpy(x, b, sizeof(x));
    for (int i = 0; i < 4; i++) {
        #define MORA_SQR(a, b2, c, d) \
            x[b2] ^= mora_salsa_rotl32(x[a] + x[d], 7); \
            x[c]  ^= mora_salsa_rotl32(x[b2] + x[a], 9); \
            x[d]  ^= mora_salsa_rotl32(x[c] + x[b2], 13); \
            x[a]  ^= mora_salsa_rotl32(x[d] + x[c], 18);
        MORA_SQR(0, 4, 8, 12);
        MORA_SQR(5, 9, 13, 1);
        MORA_SQR(10, 14, 2, 6);
        MORA_SQR(15, 3, 7, 11);
        MORA_SQR(0, 1, 2, 3);
        MORA_SQR(5, 6, 7, 4);
        MORA_SQR(10, 11, 8, 9);
        MORA_SQR(15, 12, 13, 14);
        #undef MORA_SQR
    }
    for (int i = 0; i < 16; i++) b[i] += x[i];
}

static void mora_scrypt_block_mix(const uint32_t *b, uint32_t *y, size_t r) {
    uint32_t x[16];
    memcpy(x, b + (2u * r - 1u) * 16u, sizeof(x));
    for (size_t i = 0u; i < 2u * r; i++) {
        const uint32_t *src = b + i * 16u;
        for (size_t k = 0u; k < 16u; k++) x[k] ^= src[k];
        mora_salsa20_8_core(x);
        size_t dst_idx = (i % 2u == 0u) ? ((i / 2u) * 16u) : ((r + i / 2u) * 16u);
        memcpy(y + dst_idx, x, sizeof(x));
    }
}

static void mora_scrypt_ro_mix(uint32_t *b, size_t n, size_t r) {
    size_t words = 32u * r;
    uint32_t *v = (uint32_t *)malloc(n * words * sizeof(uint32_t));
    uint32_t *x = (uint32_t *)malloc(words * sizeof(uint32_t));
    uint32_t *y = (uint32_t *)malloc(words * sizeof(uint32_t));
    if (!v || !x || !y) { fprintf(stderr, "mora native OOM (scrypt romix)\n"); exit(1); }
    memcpy(x, b, words * sizeof(uint32_t));
    for (size_t i = 0u; i < n; i++) {
        memcpy(v + i * words, x, words * sizeof(uint32_t));
        mora_scrypt_block_mix(x, y, r);
        memcpy(x, y, words * sizeof(uint32_t));
    }
    size_t mask = n - 1u;
    size_t int_word = (2u * r - 1u) * 16u;
    for (size_t i = 0u; i < n; i++) {
        size_t j = (size_t)x[int_word] & mask;
        const uint32_t *vj = v + j * words;
        for (size_t k = 0u; k < words; k++) x[k] ^= vj[k];
        mora_scrypt_block_mix(x, y, r);
        memcpy(x, y, words * sizeof(uint32_t));
    }
    memcpy(b, x, words * sizeof(uint32_t));
    free(y);
    free(x);
    free(v);
}

static MoraBytes mora_crypto_scrypt(
    MoraBytes password,
    MoraBytes salt,
    int64_t n_i,
    int64_t r_i,
    int64_t p_i,
    int64_t out_len_i
) {
    if (n_i < 2 || (n_i & (n_i - 1)) != 0 || r_i <= 0 || p_i <= 0 || out_len_i < 0) {
        fprintf(stderr, "error[E0401]: parameter 'crypto.scrypt' tidak valid\n");
        exit(1);
    }
    size_t n = (size_t)n_i;
    size_t r = (size_t)r_i;
    size_t p = (size_t)p_i;
    size_t out_len = (size_t)out_len_i;
    if ((uint64_t)128u * (uint64_t)r * (uint64_t)n > 256ULL * 1024ULL * 1024ULL) {
        fprintf(stderr, "error[E0401]: kebutuhan memori 'crypto.scrypt' melebihi 256 MiB\n");
        exit(1);
    }
    const uint8_t *pw = (password.len > 0u && password.buf && password.buf->data) ? (password.buf->data + password.off) : (const uint8_t *)"";
    const uint8_t *sl = (salt.len > 0u && salt.buf && salt.buf->data) ? (salt.buf->data + salt.off) : (const uint8_t *)"";
    size_t b_len = p * 128u * r;
    uint8_t *raw_b = (uint8_t *)malloc(b_len);
    uint32_t *words = (uint32_t *)malloc((b_len / 4u) * sizeof(uint32_t));
    if (!raw_b || !words) { fprintf(stderr, "mora native OOM (scrypt b)\n"); exit(1); }

    mora_pbkdf2_sha256_raw(pw, password.len, sl, salt.len, 1u, raw_b, b_len);
    for (size_t i = 0u; i < b_len / 4u; i++) {
        size_t o = i * 4u;
        words[i] = (uint32_t)raw_b[o] | ((uint32_t)raw_b[o + 1u] << 8) |
                   ((uint32_t)raw_b[o + 2u] << 16) | ((uint32_t)raw_b[o + 3u] << 24);
    }
    size_t block_words = 32u * r;
    for (size_t i = 0u; i < p; i++) {
        mora_scrypt_ro_mix(words + i * block_words, n, r);
    }
    for (size_t i = 0u; i < b_len / 4u; i++) {
        size_t o = i * 4u;
        uint32_t w = words[i];
        raw_b[o] = (uint8_t)(w & 0xFFu);
        raw_b[o + 1u] = (uint8_t)((w >> 8) & 0xFFu);
        raw_b[o + 2u] = (uint8_t)((w >> 16) & 0xFFu);
        raw_b[o + 3u] = (uint8_t)((w >> 24) & 0xFFu);
    }
    free(words);

    if (out_len == 0u) {
        free(raw_b);
        return mora_bytes_from_raw(NULL, 0u);
    }
    uint8_t *dk = (uint8_t *)malloc(out_len);
    if (!dk) { fprintf(stderr, "mora native OOM (scrypt out)\n"); exit(1); }
    mora_pbkdf2_sha256_raw(pw, password.len, raw_b, b_len, 1u, dk, out_len);
    free(raw_b);
    MoraBytes res = mora_bytes_from_raw(dk, out_len);
    free(dk);
    return res;
}

/* ==== RFC 9106 Argon2id + RFC 7693 BLAKE2b ==== */
static const uint64_t MORA_BLAKE2B_IV[8] = {
    0x6a09e667f3bcc908ULL, 0xbb67ae8584caa73bULL, 0x3c6ef372fe94f82bULL, 0xa54ff53a5f1d36f1ULL,
    0x510e527fade682d1ULL, 0x9b05688c2b3e6c1fULL, 0x1f83d9abfb41bd6bULL, 0x5be0cd19137e2179ULL
};

static const uint8_t MORA_BLAKE2B_SIGMA[10][16] = {
    {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15},
    {14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3},
    {11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4},
    {7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8},
    {9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13},
    {2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9},
    {12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11},
    {13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10},
    {6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5},
    {10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0}
};

static uint64_t mora_rotr64(uint64_t x, unsigned n) {
    return (x >> n) | (x << (64u - n));
}

static uint64_t mora_load_le64(const uint8_t *p) {
    return ((uint64_t)p[0]) |
           ((uint64_t)p[1] << 8) |
           ((uint64_t)p[2] << 16) |
           ((uint64_t)p[3] << 24) |
           ((uint64_t)p[4] << 32) |
           ((uint64_t)p[5] << 40) |
           ((uint64_t)p[6] << 48) |
           ((uint64_t)p[7] << 56);
}

static void mora_store_le64(uint8_t *p, uint64_t v) {
    p[0] = (uint8_t)(v & 0xffu);
    p[1] = (uint8_t)((v >> 8) & 0xffu);
    p[2] = (uint8_t)((v >> 16) & 0xffu);
    p[3] = (uint8_t)((v >> 24) & 0xffu);
    p[4] = (uint8_t)((v >> 32) & 0xffu);
    p[5] = (uint8_t)((v >> 40) & 0xffu);
    p[6] = (uint8_t)((v >> 48) & 0xffu);
    p[7] = (uint8_t)((v >> 56) & 0xffu);
}

static void mora_store_le32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xffu);
    p[1] = (uint8_t)((v >> 8) & 0xffu);
    p[2] = (uint8_t)((v >> 16) & 0xffu);
    p[3] = (uint8_t)((v >> 24) & 0xffu);
}

static void mora_blake2b_g(uint64_t v[16], size_t a, size_t b, size_t c, size_t d, uint64_t x, uint64_t y) {
    v[a] = v[a] + v[b] + x;
    v[d] = mora_rotr64(v[d] ^ v[a], 32u);
    v[c] = v[c] + v[d];
    v[b] = mora_rotr64(v[b] ^ v[c], 24u);
    v[a] = v[a] + v[b] + y;
    v[d] = mora_rotr64(v[d] ^ v[a], 16u);
    v[c] = v[c] + v[d];
    v[b] = mora_rotr64(v[b] ^ v[c], 63u);
}

static void mora_blake2b_compress(uint64_t h[8], const uint8_t block[128], uint64_t t_lo, uint64_t t_hi, bool last) {
    uint64_t m[16];
    for (size_t i = 0u; i < 16u; i++) m[i] = mora_load_le64(block + i * 8u);
    uint64_t v[16];
    for (size_t i = 0u; i < 8u; i++) {
        v[i] = h[i];
        v[i + 8u] = MORA_BLAKE2B_IV[i];
    }
    v[12] ^= t_lo;
    v[13] ^= t_hi;
    if (last) v[14] = ~v[14];
    for (size_t r = 0u; r < 12u; r++) {
        const uint8_t *s = MORA_BLAKE2B_SIGMA[r % 10u];
        mora_blake2b_g(v, 0u, 4u, 8u, 12u, m[s[0]], m[s[1]]);
        mora_blake2b_g(v, 1u, 5u, 9u, 13u, m[s[2]], m[s[3]]);
        mora_blake2b_g(v, 2u, 6u, 10u, 14u, m[s[4]], m[s[5]]);
        mora_blake2b_g(v, 3u, 7u, 11u, 15u, m[s[6]], m[s[7]]);
        mora_blake2b_g(v, 0u, 5u, 10u, 15u, m[s[8]], m[s[9]]);
        mora_blake2b_g(v, 1u, 6u, 11u, 12u, m[s[10]], m[s[11]]);
        mora_blake2b_g(v, 2u, 7u, 8u, 13u, m[s[12]], m[s[13]]);
        mora_blake2b_g(v, 3u, 4u, 9u, 14u, m[s[14]], m[s[15]]);
    }
    for (size_t i = 0u; i < 8u; i++) h[i] ^= v[i] ^ v[i + 8u];
}

static void mora_blake2b_run(const uint8_t *data, size_t len, uint64_t h[8], uint8_t *out, size_t out_len) {
    size_t off = 0u;
    uint64_t t_lo = 0ULL;
    while (len - off > 128u) {
        t_lo += 128ULL;
        mora_blake2b_compress(h, data + off, t_lo, 0ULL, false);
        off += 128u;
    }
    uint8_t last_blk[128];
    memset(last_blk, 0, sizeof(last_blk));
    size_t rem = len - off;
    if (rem > 0u) memcpy(last_blk, data + off, rem);
    t_lo += (uint64_t)rem;
    mora_blake2b_compress(h, last_blk, t_lo, 0ULL, true);
    uint8_t full[64];
    for (size_t i = 0u; i < 8u; i++) mora_store_le64(full + i * 8u, h[i]);
    memcpy(out, full, out_len);
}

static void mora_blake2b(const uint8_t *data, size_t len, uint8_t *out, size_t out_len) {
    uint64_t h[8];
    for (size_t i = 0u; i < 8u; i++) h[i] = MORA_BLAKE2B_IV[i];
    h[0] ^= 0x01010000ULL ^ (uint64_t)out_len;
    mora_blake2b_run(data, len, h, out, out_len);
}

static uint64_t mora_load_le64_bytes(const uint8_t *p) {
    uint64_t v = 0ULL;
    for (size_t i = 0u; i < 8u; i++) v |= (uint64_t)p[i] << (8u * i);
    return v;
}

static MoraBytes mora_crypto_sha256_bytes(MoraBytes data) {
    const uint8_t *dptr = (data.len > 0u && data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    uint8_t out[32];
    mora_sha256_raw(dptr, data.len, out);
    return mora_bytes_from_raw(out, 32u);
}

static MoraBytes mora_crypto_hmac_sha256_bytes(MoraBytes key, MoraBytes data) {
    const uint8_t *kptr = (key.len > 0u && key.buf && key.buf->data) ? (key.buf->data + key.off) : (const uint8_t *)"";
    const uint8_t *dptr = (data.len > 0u && data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    uint8_t out[32];
    mora_hmac_sha256_raw(kptr, key.len, dptr, data.len, out);
    return mora_bytes_from_raw(out, 32u);
}

static MoraBytes mora_crypto_blake2b(MoraBytes data, MoraBytes key, MoraBytes person, int64_t out_len_i) {
    if (out_len_i < 1 || out_len_i > 64 || key.len > 64u || person.len > 16u) {
        fprintf(stderr, "error[E0401]: argumen 'crypto.blake2b' tidak valid (digest_size 1..=64, key <= 64, person <= 16)\n");
        exit(1);
    }
    size_t out_len = (size_t)out_len_i;
    const uint8_t *dptr = (data.len > 0u && data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    const uint8_t *kptr = (key.len > 0u && key.buf && key.buf->data) ? (key.buf->data + key.off) : (const uint8_t *)"";
    uint8_t p16[16];
    memset(p16, 0, sizeof(p16));
    if (person.len > 0u && person.buf && person.buf->data) memcpy(p16, person.buf->data + person.off, person.len);
    uint64_t h[8];
    for (size_t i = 0u; i < 8u; i++) h[i] = MORA_BLAKE2B_IV[i];
    h[0] ^= 0x01010000ULL ^ ((uint64_t)key.len << 8) ^ (uint64_t)out_len;
    h[6] ^= mora_load_le64_bytes(p16);
    h[7] ^= mora_load_le64_bytes(p16 + 8);
    size_t mlen = (key.len > 0u ? 128u : 0u) + data.len;
    uint8_t *msg = (uint8_t *)calloc(mlen > 0u ? mlen : 1u, 1u);
    if (!msg) { fprintf(stderr, "mora native OOM (blake2b)\n"); exit(1); }
    if (key.len > 0u) memcpy(msg, kptr, key.len);
    if (data.len > 0u) memcpy(msg + (key.len > 0u ? 128u : 0u), dptr, data.len);
    uint8_t out[64];
    mora_blake2b_run(msg, mlen, h, out, out_len);
    free(msg);
    return mora_bytes_from_raw(out, out_len);
}

static void mora_argon2_h_prime(const uint8_t *in, size_t in_len, uint8_t *out, size_t out_len) {
    uint8_t *buf = (uint8_t *)malloc(4u + in_len);
    if (!buf) { fprintf(stderr, "mora native OOM (argon2 h')\n"); exit(1); }
    mora_store_le32(buf, (uint32_t)out_len);
    if (in_len > 0u) memcpy(buf + 4u, in, in_len);
    if (out_len <= 64u) {
        mora_blake2b(buf, 4u + in_len, out, out_len);
        free(buf);
        return;
    }
    size_t r = ((out_len + 31u) / 32u) - 2u;
    uint8_t vi[64];
    mora_blake2b(buf, 4u + in_len, vi, 64u);
    free(buf);
    memcpy(out, vi, 32u);
    size_t pos = 32u;
    for (size_t i = 2u; i <= r; i++) {
        uint8_t next[64];
        mora_blake2b(vi, 64u, next, 64u);
        memcpy(vi, next, 64u);
        memcpy(out + pos, vi, 32u);
        pos += 32u;
    }
    size_t tail = out_len - 32u * r;
    mora_blake2b(vi, 64u, out + pos, tail);
}

static uint64_t mora_a2_f(uint64_t x, uint64_t y) {
    uint64_t x_lo = x & 0xffffffffULL;
    uint64_t y_lo = y & 0xffffffffULL;
    return x + y + 2ULL * (x_lo * y_lo);
}

static void mora_a2_gb(uint64_t *v, size_t a, size_t b, size_t c, size_t d) {
    v[a] = mora_a2_f(v[a], v[b]);
    v[d] = mora_rotr64(v[d] ^ v[a], 32u);
    v[c] = mora_a2_f(v[c], v[d]);
    v[b] = mora_rotr64(v[b] ^ v[c], 24u);
    v[a] = mora_a2_f(v[a], v[b]);
    v[d] = mora_rotr64(v[d] ^ v[a], 16u);
    v[c] = mora_a2_f(v[c], v[d]);
    v[b] = mora_rotr64(v[b] ^ v[c], 63u);
}

static void mora_a2_p(uint64_t v[16]) {
    mora_a2_gb(v, 0u, 4u, 8u, 12u);
    mora_a2_gb(v, 1u, 5u, 9u, 13u);
    mora_a2_gb(v, 2u, 6u, 10u, 14u);
    mora_a2_gb(v, 3u, 7u, 11u, 15u);
    mora_a2_gb(v, 0u, 5u, 10u, 15u);
    mora_a2_gb(v, 1u, 6u, 11u, 12u);
    mora_a2_gb(v, 2u, 7u, 8u, 13u);
    mora_a2_gb(v, 3u, 4u, 9u, 14u);
}

static void mora_a2_g(const uint64_t x[128], const uint64_t y[128], uint64_t out[128]) {
    uint64_t r[128];
    uint64_t z[128];
    for (size_t i = 0u; i < 128u; i++) {
        r[i] = x[i] ^ y[i];
        z[i] = r[i];
    }
    for (size_t row = 0u; row < 8u; row++) {
        mora_a2_p(z + row * 16u);
    }
    for (size_t col = 0u; col < 8u; col++) {
        uint64_t tmp[16];
        for (size_t row = 0u; row < 8u; row++) {
            tmp[row * 2u] = z[row * 16u + col * 2u];
            tmp[row * 2u + 1u] = z[row * 16u + col * 2u + 1u];
        }
        mora_a2_p(tmp);
        for (size_t row = 0u; row < 8u; row++) {
            z[row * 16u + col * 2u] = tmp[row * 2u];
            z[row * 16u + col * 2u + 1u] = tmp[row * 2u + 1u];
        }
    }
    for (size_t i = 0u; i < 128u; i++) out[i] = z[i] ^ r[i];
}

static MoraBytes mora_crypto_argon2id(
    MoraBytes password,
    MoraBytes salt,
    int64_t mem_kib_i,
    int64_t iters_i,
    int64_t par_i,
    int64_t out_len_i
) {
    if (par_i <= 0 || iters_i <= 0 || mem_kib_i < 8 * par_i || mem_kib_i > 262144 || out_len_i < 4 || out_len_i > 1024) {
        fprintf(stderr, "error[E0401]: parameter 'crypto.argon2id' tidak valid\n");
        exit(1);
    }
    size_t mem_kib = (size_t)mem_kib_i;
    size_t iters = (size_t)iters_i;
    size_t par = (size_t)par_i;
    size_t out_len = (size_t)out_len_i;
    const uint8_t *pw = (password.len > 0u && password.buf && password.buf->data) ? (password.buf->data + password.off) : (const uint8_t *)"";
    const uint8_t *sp = (salt.len > 0u && salt.buf && salt.buf->data) ? (salt.buf->data + salt.off) : (const uint8_t *)"";

    size_t m_prime = 4u * par * (mem_kib / (4u * par));
    size_t q = m_prime / par;
    size_t seg_len = q / 4u;

    size_t h0_in_len = 40u + password.len + salt.len;
    uint8_t *h0_in = (uint8_t *)malloc(h0_in_len);
    if (!h0_in) { fprintf(stderr, "mora native OOM (argon2 h0)\n"); exit(1); }
    mora_store_le32(h0_in + 0u, (uint32_t)par);
    mora_store_le32(h0_in + 4u, (uint32_t)out_len);
    mora_store_le32(h0_in + 8u, (uint32_t)mem_kib);
    mora_store_le32(h0_in + 12u, (uint32_t)iters);
    mora_store_le32(h0_in + 16u, 0x13u);
    mora_store_le32(h0_in + 20u, 2u);
    mora_store_le32(h0_in + 24u, (uint32_t)password.len);
    if (password.len > 0u) memcpy(h0_in + 28u, pw, password.len);
    size_t pos = 28u + password.len;
    mora_store_le32(h0_in + pos, (uint32_t)salt.len);
    pos += 4u;
    if (salt.len > 0u) memcpy(h0_in + pos, sp, salt.len);
    pos += salt.len;
    mora_store_le32(h0_in + pos, 0u);
    mora_store_le32(h0_in + pos + 4u, 0u);

    uint8_t h0[64];
    mora_blake2b(h0_in, h0_in_len, h0, 64u);
    free(h0_in);

    uint64_t *blocks = (uint64_t *)calloc(m_prime * 128u, sizeof(uint64_t));
    if (!blocks) { fprintf(stderr, "mora native OOM (argon2 mem)\n"); exit(1); }

    for (size_t lane = 0u; lane < par; lane++) {
        for (uint32_t idx = 0u; idx < 2u; idx++) {
            uint8_t seed[72];
            memcpy(seed, h0, 64u);
            mora_store_le32(seed + 64u, idx);
            mora_store_le32(seed + 68u, (uint32_t)lane);
            uint8_t b_raw[1024];
            mora_argon2_h_prime(seed, 72u, b_raw, 1024u);
            uint64_t *dst_b = blocks + (lane * q + idx) * 128u;
            for (size_t w = 0u; w < 128u; w++) dst_b[w] = mora_load_le64(b_raw + w * 8u);
        }
    }

    uint64_t zero_blk[128];
    memset(zero_blk, 0, sizeof(zero_blk));
    for (size_t pass = 0u; pass < iters; pass++) {
        for (size_t slice = 0u; slice < 4u; slice++) {
            bool data_indep = (pass == 0u && slice < 2u);
            for (size_t lane = 0u; lane < par; lane++) {
                uint64_t addr_ctr = 0ULL;
                uint64_t addr_blk[128];
                memset(addr_blk, 0, sizeof(addr_blk));
                size_t start_idx = (pass == 0u && slice == 0u) ? 2u : 0u;
                for (size_t index = start_idx; index < seg_len; index++) {
                    size_t cur_col = slice * seg_len + index;
                    size_t prev_col = (cur_col == 0u) ? (q - 1u) : (cur_col - 1u);
                    uint64_t j1, j2;
                    if (data_indep) {
                        size_t slot = index % 128u;
                        if (slot == 0u || (pass == 0u && slice == 0u && index == 2u)) {
                            addr_ctr++;
                            uint64_t inp[128];
                            memset(inp, 0, sizeof(inp));
                            inp[0] = (uint64_t)pass;
                            inp[1] = (uint64_t)lane;
                            inp[2] = (uint64_t)slice;
                            inp[3] = (uint64_t)m_prime;
                            inp[4] = (uint64_t)iters;
                            inp[5] = 2ULL;
                            inp[6] = addr_ctr;
                            uint64_t t1[128];
                            mora_a2_g(zero_blk, inp, t1);
                            mora_a2_g(zero_blk, t1, addr_blk);
                        }
                        uint64_t w = addr_blk[slot];
                        j1 = w & 0xffffffffULL;
                        j2 = w >> 32;
                    } else {
                        uint64_t w = blocks[(lane * q + prev_col) * 128u];
                        j1 = w & 0xffffffffULL;
                        j2 = w >> 32;
                    }
                    size_t ref_lane = (pass == 0u && slice == 0u) ? lane : ((size_t)j2 % par);
                    size_t w_area;
                    if (pass == 0u) {
                        if (slice == 0u) w_area = index - 1u;
                        else if (ref_lane == lane) w_area = slice * seg_len + index - 1u;
                        else w_area = slice * seg_len - (index == 0u ? 1u : 0u);
                    } else {
                        if (ref_lane == lane) w_area = q - seg_len + index - 1u;
                        else w_area = q - seg_len - (index == 0u ? 1u : 0u);
                    }
                    uint64_t x = (j1 * j1) >> 32;
                    uint64_t y = ((uint64_t)w_area * x) >> 32;
                    size_t zz = w_area - 1u - (size_t)y;
                    size_t start_pos = (pass == 0u || slice == 3u) ? 0u : ((slice + 1u) * seg_len);
                    size_t ref_col = (start_pos + zz) % q;

                    uint64_t next_blk[128];
                    mora_a2_g(
                        blocks + (lane * q + prev_col) * 128u,
                        blocks + (ref_lane * q + ref_col) * 128u,
                        next_blk
                    );
                    uint64_t *dst_b = blocks + (lane * q + cur_col) * 128u;
                    if (pass == 0u) memcpy(dst_b, next_blk, sizeof(next_blk));
                    else for (size_t k = 0u; k < 128u; k++) dst_b[k] ^= next_blk[k];
                }
            }
        }
    }

    uint64_t acc[128];
    memcpy(acc, blocks + (q - 1u) * 128u, sizeof(acc));
    for (size_t lane = 1u; lane < par; lane++) {
        const uint64_t *last_b = blocks + (lane * q + (q - 1u)) * 128u;
        for (size_t k = 0u; k < 128u; k++) acc[k] ^= last_b[k];
    }
    free(blocks);

    uint8_t final_bytes[1024];
    for (size_t w = 0u; w < 128u; w++) mora_store_le64(final_bytes + w * 8u, acc[w]);
    uint8_t out_buf[1024];
    mora_argon2_h_prime(final_bytes, 1024u, out_buf, out_len);
    return mora_bytes_from_raw(out_buf, out_len);
}

/* ==== NIST P-256 (secp256r1) ECDSA (RFC 6979) & ECDH ==== */
typedef struct {
    uint64_t l[4];
} MoraU256;

static const MoraU256 MORA_P256_P = {{0xffffffffffffffffULL, 0x00000000ffffffffULL, 0x0000000000000000ULL, 0xffffffff00000001ULL}};
static const MoraU256 MORA_P256_N = {{0xf3b9cac2fc632551ULL, 0xbce6faada7179e84ULL, 0xffffffffffffffffULL, 0xffffffff00000000ULL}};
static const MoraU256 MORA_P256_B = {{0x3bce3c3e27d2604bULL, 0x651d06b0cc53b0f6ULL, 0xb3ebbd55769886bcULL, 0x5ac635d8aa3a93e7ULL}};
static const MoraU256 MORA_P256_GX = {{0xf4a13945d898c296ULL, 0x77037d812deb33a0ULL, 0xf8bce6e563a440f2ULL, 0x6b17d1f2e12c4247ULL}};
static const MoraU256 MORA_P256_GY = {{0xcbb6406837bf51f5ULL, 0x2bce33576b315eceULL, 0x8ee7eb4a7c0f9e16ULL, 0x4fe342e2fe1a7f9bULL}};
static const MoraU256 MORA_U256_ZERO = {{0ULL, 0ULL, 0ULL, 0ULL}};
static const MoraU256 MORA_U256_ONE = {{1ULL, 0ULL, 0ULL, 0ULL}};
static const MoraU256 MORA_U256_THREE = {{3ULL, 0ULL, 0ULL, 0ULL}};

static bool mora_u256_is_zero(const MoraU256 *a) {
    return (a->l[0] | a->l[1] | a->l[2] | a->l[3]) == 0ULL;
}

static int mora_u256_cmp(const MoraU256 *a, const MoraU256 *b) {
    for (int i = 3; i >= 0; i--) {
        if (a->l[i] < b->l[i]) return -1;
        if (a->l[i] > b->l[i]) return 1;
    }
    return 0;
}

static bool mora_u256_bit(const MoraU256 *a, int idx) {
    return ((a->l[idx / 64] >> (idx % 64)) & 1ULL) != 0ULL;
}

static MoraU256 mora_u256_add_raw(const MoraU256 *a, const MoraU256 *b, bool *carry_out) {
    MoraU256 out;
    uint64_t carry = 0ULL;
    for (size_t i = 0u; i < 4u; i++) {
        uint64_t s1 = a->l[i] + b->l[i];
        uint64_t c1 = (s1 < a->l[i]) ? 1ULL : 0ULL;
        uint64_t s2 = s1 + carry;
        uint64_t c2 = (s2 < s1) ? 1ULL : 0ULL;
        out.l[i] = s2;
        carry = c1 | c2;
    }
    if (carry_out) *carry_out = (carry != 0ULL);
    return out;
}

static MoraU256 mora_u256_sub_raw(const MoraU256 *a, const MoraU256 *b) {
    MoraU256 out;
    uint64_t borrow = 0ULL;
    for (size_t i = 0u; i < 4u; i++) {
        uint64_t d1 = a->l[i] - b->l[i];
        uint64_t b1 = (a->l[i] < b->l[i]) ? 1ULL : 0ULL;
        uint64_t d2 = d1 - borrow;
        uint64_t b2 = (d1 < borrow) ? 1ULL : 0ULL;
        out.l[i] = d2;
        borrow = b1 | b2;
    }
    return out;
}

static MoraU256 mora_u256_add_mod(const MoraU256 *a, const MoraU256 *b, const MoraU256 *m) {
    bool c = false;
    MoraU256 s = mora_u256_add_raw(a, b, &c);
    if (c || mora_u256_cmp(&s, m) >= 0) return mora_u256_sub_raw(&s, m);
    return s;
}

static MoraU256 mora_u256_sub_mod(const MoraU256 *a, const MoraU256 *b, const MoraU256 *m) {
    if (mora_u256_cmp(a, b) >= 0) return mora_u256_sub_raw(a, b);
    MoraU256 diff = mora_u256_sub_raw(b, a);
    return mora_u256_sub_raw(m, &diff);
}

static MoraU256 mora_u256_mul_mod(const MoraU256 *a, const MoraU256 *b, const MoraU256 *m) {
    MoraU256 acc = MORA_U256_ZERO;
    for (int i = 255; i >= 0; i--) {
        acc = mora_u256_add_mod(&acc, &acc, m);
        if (mora_u256_bit(b, i)) acc = mora_u256_add_mod(&acc, a, m);
    }
    return acc;
}

static MoraU256 mora_u256_inv_mod(const MoraU256 *a, const MoraU256 *m) {
    MoraU256 two = {{2ULL, 0ULL, 0ULL, 0ULL}};
    MoraU256 exp = mora_u256_sub_raw(m, &two);
    MoraU256 acc = MORA_U256_ONE;
    for (int i = 255; i >= 0; i--) {
        acc = mora_u256_mul_mod(&acc, &acc, m);
        if (mora_u256_bit(&exp, i)) acc = mora_u256_mul_mod(&acc, a, m);
    }
    return acc;
}

static MoraU256 mora_u256_from_be(const uint8_t b[32]) {
    MoraU256 out;
    for (size_t i = 0u; i < 4u; i++) {
        size_t off = (3u - i) * 8u;
        out.l[i] = ((uint64_t)b[off] << 56) | ((uint64_t)b[off + 1u] << 48) |
                   ((uint64_t)b[off + 2u] << 40) | ((uint64_t)b[off + 3u] << 32) |
                   ((uint64_t)b[off + 4u] << 24) | ((uint64_t)b[off + 5u] << 16) |
                   ((uint64_t)b[off + 6u] << 8) | ((uint64_t)b[off + 7u]);
    }
    return out;
}

static void mora_u256_to_be(const MoraU256 *a, uint8_t out[32]) {
    for (size_t i = 0u; i < 4u; i++) {
        size_t off = (3u - i) * 8u;
        uint64_t v = a->l[i];
        out[off] = (uint8_t)((v >> 56) & 0xffu);
        out[off + 1u] = (uint8_t)((v >> 48) & 0xffu);
        out[off + 2u] = (uint8_t)((v >> 40) & 0xffu);
        out[off + 3u] = (uint8_t)((v >> 32) & 0xffu);
        out[off + 4u] = (uint8_t)((v >> 24) & 0xffu);
        out[off + 5u] = (uint8_t)((v >> 16) & 0xffu);
        out[off + 6u] = (uint8_t)((v >> 8) & 0xffu);
        out[off + 7u] = (uint8_t)(v & 0xffu);
    }
}

static MoraU256 mora_u256_reduce_n(const MoraU256 *x) {
    if (mora_u256_cmp(x, &MORA_P256_N) >= 0) return mora_u256_sub_raw(x, &MORA_P256_N);
    return *x;
}

typedef struct {
    MoraU256 x;
    MoraU256 y;
    MoraU256 z;
} MoraP256Jac;

static MoraP256Jac mora_p256_double(const MoraP256Jac *p) {
    if (mora_u256_is_zero(&p->z) || mora_u256_is_zero(&p->y)) {
        MoraP256Jac inf = {MORA_U256_ONE, MORA_U256_ONE, MORA_U256_ZERO};
        return inf;
    }
    MoraU256 delta = mora_u256_mul_mod(&p->z, &p->z, &MORA_P256_P);
    MoraU256 gamma = mora_u256_mul_mod(&p->y, &p->y, &MORA_P256_P);
    MoraU256 beta = mora_u256_mul_mod(&p->x, &gamma, &MORA_P256_P);

    MoraU256 xmd = mora_u256_sub_mod(&p->x, &delta, &MORA_P256_P);
    MoraU256 xpd = mora_u256_add_mod(&p->x, &delta, &MORA_P256_P);
    MoraU256 prod = mora_u256_mul_mod(&xmd, &xpd, &MORA_P256_P);
    MoraU256 alpha = mora_u256_mul_mod(&MORA_U256_THREE, &prod, &MORA_P256_P);

    MoraU256 beta2 = mora_u256_add_mod(&beta, &beta, &MORA_P256_P);
    MoraU256 beta4 = mora_u256_add_mod(&beta2, &beta2, &MORA_P256_P);
    MoraU256 beta8 = mora_u256_add_mod(&beta4, &beta4, &MORA_P256_P);

    MoraU256 alpha2 = mora_u256_mul_mod(&alpha, &alpha, &MORA_P256_P);
    MoraU256 x3 = mora_u256_sub_mod(&alpha2, &beta8, &MORA_P256_P);

    MoraU256 ypz = mora_u256_add_mod(&p->y, &p->z, &MORA_P256_P);
    MoraU256 yz2 = mora_u256_mul_mod(&ypz, &ypz, &MORA_P256_P);
    MoraU256 z3 = mora_u256_sub_mod(&yz2, &gamma, &MORA_P256_P);
    z3 = mora_u256_sub_mod(&z3, &delta, &MORA_P256_P);

    MoraU256 g2 = mora_u256_mul_mod(&gamma, &gamma, &MORA_P256_P);
    MoraU256 g2_2 = mora_u256_add_mod(&g2, &g2, &MORA_P256_P);
    MoraU256 g4 = mora_u256_add_mod(&g2_2, &g2_2, &MORA_P256_P);
    MoraU256 g8 = mora_u256_add_mod(&g4, &g4, &MORA_P256_P);
    MoraU256 b4mx3 = mora_u256_sub_mod(&beta4, &x3, &MORA_P256_P);
    MoraU256 ab = mora_u256_mul_mod(&alpha, &b4mx3, &MORA_P256_P);
    MoraU256 y3 = mora_u256_sub_mod(&ab, &g8, &MORA_P256_P);

    MoraP256Jac out = {x3, y3, z3};
    return out;
}

static MoraP256Jac mora_p256_add(const MoraP256Jac *p, const MoraP256Jac *q) {
    if (mora_u256_is_zero(&p->z)) return *q;
    if (mora_u256_is_zero(&q->z)) return *p;
    MoraU256 z1z1 = mora_u256_mul_mod(&p->z, &p->z, &MORA_P256_P);
    MoraU256 z2z2 = mora_u256_mul_mod(&q->z, &q->z, &MORA_P256_P);
    MoraU256 u1 = mora_u256_mul_mod(&p->x, &z2z2, &MORA_P256_P);
    MoraU256 u2 = mora_u256_mul_mod(&q->x, &z1z1, &MORA_P256_P);
    MoraU256 qzz = mora_u256_mul_mod(&q->z, &z2z2, &MORA_P256_P);
    MoraU256 pzz = mora_u256_mul_mod(&p->z, &z1z1, &MORA_P256_P);
    MoraU256 s1 = mora_u256_mul_mod(&p->y, &qzz, &MORA_P256_P);
    MoraU256 s2 = mora_u256_mul_mod(&q->y, &pzz, &MORA_P256_P);

    MoraU256 h = mora_u256_sub_mod(&u2, &u1, &MORA_P256_P);
    MoraU256 r = mora_u256_sub_mod(&s2, &s1, &MORA_P256_P);
    if (mora_u256_is_zero(&h)) {
        if (mora_u256_is_zero(&r)) return mora_p256_double(p);
        MoraP256Jac inf = {MORA_U256_ONE, MORA_U256_ONE, MORA_U256_ZERO};
        return inf;
    }
    MoraU256 hh = mora_u256_mul_mod(&h, &h, &MORA_P256_P);
    MoraU256 hhh = mora_u256_mul_mod(&h, &hh, &MORA_P256_P);
    MoraU256 v = mora_u256_mul_mod(&u1, &hh, &MORA_P256_P);
    MoraU256 v2 = mora_u256_add_mod(&v, &v, &MORA_P256_P);
    MoraU256 r2 = mora_u256_mul_mod(&r, &r, &MORA_P256_P);
    MoraU256 x3 = mora_u256_sub_mod(&r2, &hhh, &MORA_P256_P);
    x3 = mora_u256_sub_mod(&x3, &v2, &MORA_P256_P);

    MoraU256 vmx3 = mora_u256_sub_mod(&v, &x3, &MORA_P256_P);
    MoraU256 rvx = mora_u256_mul_mod(&r, &vmx3, &MORA_P256_P);
    MoraU256 sh = mora_u256_mul_mod(&s1, &hhh, &MORA_P256_P);
    MoraU256 y3 = mora_u256_sub_mod(&rvx, &sh, &MORA_P256_P);
    MoraU256 z1z2 = mora_u256_mul_mod(&p->z, &q->z, &MORA_P256_P);
    MoraU256 z3 = mora_u256_mul_mod(&z1z2, &h, &MORA_P256_P);
    MoraP256Jac out = {x3, y3, z3};
    return out;
}

static MoraP256Jac mora_p256_mul(const MoraU256 *k, const MoraP256Jac *base) {
    MoraP256Jac r = {MORA_U256_ONE, MORA_U256_ONE, MORA_U256_ZERO};
    for (int i = 255; i >= 0; i--) {
        r = mora_p256_double(&r);
        if (mora_u256_bit(k, i)) r = mora_p256_add(&r, base);
    }
    return r;
}

static bool mora_p256_to_affine(const MoraP256Jac *p, MoraU256 *ox, MoraU256 *oy) {
    if (mora_u256_is_zero(&p->z)) return false;
    MoraU256 zi = mora_u256_inv_mod(&p->z, &MORA_P256_P);
    MoraU256 z2 = mora_u256_mul_mod(&zi, &zi, &MORA_P256_P);
    MoraU256 z3 = mora_u256_mul_mod(&z2, &zi, &MORA_P256_P);
    *ox = mora_u256_mul_mod(&p->x, &z2, &MORA_P256_P);
    *oy = mora_u256_mul_mod(&p->y, &z3, &MORA_P256_P);
    return true;
}

static int mora_p256_hex_nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static void mora_p256_decode_hex(const char *hex, uint8_t *out, size_t nbytes, const char *label) {
    if (!hex || strlen(hex) != nbytes * 2u) {
        fprintf(stderr, "error[E0401]: panjang hex %s P-256 tidak valid\n", label);
        exit(1);
    }
    for (size_t i = 0u; i < nbytes; i++) {
        int hi = mora_p256_hex_nibble(hex[i * 2u]);
        int lo = mora_p256_hex_nibble(hex[i * 2u + 1u]);
        if (hi < 0 || lo < 0) {
            fprintf(stderr, "error[E0401]: karakter hex %s P-256 tidak valid\n", label);
            exit(1);
        }
        out[i] = (uint8_t)((hi << 4) | lo);
    }
}

static MoraU256 mora_p256_parse_priv(const char *priv_hex) {
    uint8_t raw[32];
    mora_p256_decode_hex(priv_hex, raw, 32u, "private key");
    MoraU256 d = mora_u256_from_be(raw);
    if (mora_u256_is_zero(&d) || mora_u256_cmp(&d, &MORA_P256_N) >= 0) {
        fprintf(stderr, "error[E0401]: private key P-256 di luar rentang [1, n-1]\n");
        exit(1);
    }
    return d;
}

static MoraP256Jac mora_p256_parse_pub(const char *pub_hex) {
    uint8_t raw[65];
    mora_p256_decode_hex(pub_hex, raw, 65u, "public key");
    if (raw[0] != 0x04u) {
        fprintf(stderr, "error[E0401]: public key P-256 harus uncompressed 0x04\n");
        exit(1);
    }
    MoraU256 x = mora_u256_from_be(raw + 1u);
    MoraU256 y = mora_u256_from_be(raw + 33u);
    if (mora_u256_cmp(&x, &MORA_P256_P) >= 0 || mora_u256_cmp(&y, &MORA_P256_P) >= 0) {
        fprintf(stderr, "error[E0401]: koordinat public key P-256 >= p\n");
        exit(1);
    }
    MoraU256 lhs = mora_u256_mul_mod(&y, &y, &MORA_P256_P);
    MoraU256 x2 = mora_u256_mul_mod(&x, &x, &MORA_P256_P);
    MoraU256 x3 = mora_u256_mul_mod(&x2, &x, &MORA_P256_P);
    MoraU256 ax = mora_u256_mul_mod(&MORA_U256_THREE, &x, &MORA_P256_P);
    MoraU256 x3ax = mora_u256_sub_mod(&x3, &ax, &MORA_P256_P);
    MoraU256 rhs = mora_u256_add_mod(&x3ax, &MORA_P256_B, &MORA_P256_P);
    if (mora_u256_cmp(&lhs, &rhs) != 0) {
        fprintf(stderr, "error[E0401]: public key P-256 tidak berada di kurva\n");
        exit(1);
    }
    MoraP256Jac pt = {x, y, MORA_U256_ONE};
    return pt;
}

static const char *mora_p256_encode_hex_arena(MoraArena *a, const uint8_t *b, size_t n) {
    static const char HEX[] = "0123456789abcdef";
    char *out = (char *)mora_arena_alloc(a, n * 2u + 1u);
    for (size_t i = 0u; i < n; i++) {
        out[i * 2u] = HEX[(b[i] >> 4) & 0xfu];
        out[i * 2u + 1u] = HEX[b[i] & 0xfu];
    }
    out[n * 2u] = '\0';
    return out;
}

static MoraMap mora_crypto_p256_keypair(MoraArena *a) {
    uint8_t raw[32];
    MoraU256 d;
    for (;;) {
        mora_fill_random_bytes(raw, 32u);
        d = mora_u256_from_be(raw);
        if (!mora_u256_is_zero(&d) && mora_u256_cmp(&d, &MORA_P256_N) < 0) break;
    }
    MoraP256Jac g = {MORA_P256_GX, MORA_P256_GY, MORA_U256_ONE};
    MoraP256Jac pub_pt = mora_p256_mul(&d, &g);
    MoraU256 px, py;
    if (!mora_p256_to_affine(&pub_pt, &px, &py)) {
        fprintf(stderr, "error[E0401]: titik publik P-256 tak hingga\n");
        exit(1);
    }
    uint8_t priv_b[32], pub_b[65];
    mora_u256_to_be(&d, priv_b);
    pub_b[0] = 0x04u;
    mora_u256_to_be(&px, pub_b + 1u);
    mora_u256_to_be(&py, pub_b + 33u);

    const char *priv_hex = mora_p256_encode_hex_arena(a, priv_b, 32u);
    const char *pub_hex = mora_p256_encode_hex_arena(a, pub_b, 65u);
    MoraMap m = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    const char *k1 = "private";
    const char *k2 = "public";
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k1, &priv_hex, NULL);
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k2, &pub_hex, NULL);
    return m;
}

static MoraBytes mora_crypto_p256_sign(const char *priv_hex, MoraBytes msg) {
    MoraU256 d = mora_p256_parse_priv(priv_hex);
    uint8_t d_bytes[32];
    mora_u256_to_be(&d, d_bytes);
    const uint8_t *mptr = (msg.len > 0u && msg.buf && msg.buf->data) ? (msg.buf->data + msg.off) : (const uint8_t *)"";
    uint8_t h1[32];
    mora_sha256_raw(mptr, msg.len, h1);
    MoraU256 h1_raw = mora_u256_from_be(h1);
    MoraU256 z = mora_u256_reduce_n(&h1_raw);
    uint8_t h1_mod[32];
    mora_u256_to_be(&z, h1_mod);

    uint8_t v[32], k[32];
    memset(v, 0x01, 32u);
    memset(k, 0x00, 32u);
    uint8_t buf[97];
    memcpy(buf, v, 32u); buf[32] = 0x00u; memcpy(buf + 33u, d_bytes, 32u); memcpy(buf + 65u, h1_mod, 32u);
    mora_hmac_sha256_raw(k, 32u, buf, 97u, k);
    mora_hmac_sha256_raw(k, 32u, v, 32u, v);
    memcpy(buf, v, 32u); buf[32] = 0x01u; memcpy(buf + 33u, d_bytes, 32u); memcpy(buf + 65u, h1_mod, 32u);
    mora_hmac_sha256_raw(k, 32u, buf, 97u, k);
    mora_hmac_sha256_raw(k, 32u, v, 32u, v);

    MoraP256Jac g = {MORA_P256_GX, MORA_P256_GY, MORA_U256_ONE};
    uint8_t sig[64];
    for (;;) {
        mora_hmac_sha256_raw(k, 32u, v, 32u, v);
        MoraU256 cand = mora_u256_from_be(v);
        if (!mora_u256_is_zero(&cand) && mora_u256_cmp(&cand, &MORA_P256_N) < 0) {
            MoraP256Jac rp = mora_p256_mul(&cand, &g);
            MoraU256 rx, ry;
            if (mora_p256_to_affine(&rp, &rx, &ry)) {
                MoraU256 r = mora_u256_reduce_n(&rx);
                if (!mora_u256_is_zero(&r)) {
                    MoraU256 k_inv = mora_u256_inv_mod(&cand, &MORA_P256_N);
                    MoraU256 rd = mora_u256_mul_mod(&r, &d, &MORA_P256_N);
                    MoraU256 zprd = mora_u256_add_mod(&z, &rd, &MORA_P256_N);
                    MoraU256 s = mora_u256_mul_mod(&k_inv, &zprd, &MORA_P256_N);
                    if (!mora_u256_is_zero(&s)) {
                        mora_u256_to_be(&r, sig);
                        mora_u256_to_be(&s, sig + 32u);
                        break;
                    }
                }
            }
        }
        memcpy(buf, v, 32u); buf[32] = 0x00u;
        mora_hmac_sha256_raw(k, 32u, buf, 33u, k);
        mora_hmac_sha256_raw(k, 32u, v, 32u, v);
    }
    return mora_bytes_from_raw(sig, 64u);
}

static bool mora_crypto_p256_verify(const char *pub_hex, MoraBytes msg, MoraBytes sig) {
    if (sig.len != 64u || !sig.buf || !sig.buf->data) return false;
    MoraP256Jac q = mora_p256_parse_pub(pub_hex);
    const uint8_t *sp = sig.buf->data + sig.off;
    MoraU256 r = mora_u256_from_be(sp);
    MoraU256 s = mora_u256_from_be(sp + 32u);
    if (mora_u256_is_zero(&r) || mora_u256_cmp(&r, &MORA_P256_N) >= 0 ||
        mora_u256_is_zero(&s) || mora_u256_cmp(&s, &MORA_P256_N) >= 0) {
        return false;
    }
    const uint8_t *mptr = (msg.len > 0u && msg.buf && msg.buf->data) ? (msg.buf->data + msg.off) : (const uint8_t *)"";
    uint8_t h1[32];
    mora_sha256_raw(mptr, msg.len, h1);
    MoraU256 h1_raw = mora_u256_from_be(h1);
    MoraU256 z = mora_u256_reduce_n(&h1_raw);
    MoraU256 w = mora_u256_inv_mod(&s, &MORA_P256_N);
    MoraU256 u1 = mora_u256_mul_mod(&z, &w, &MORA_P256_N);
    MoraU256 u2 = mora_u256_mul_mod(&r, &w, &MORA_P256_N);

    MoraP256Jac g = {MORA_P256_GX, MORA_P256_GY, MORA_U256_ONE};
    MoraP256Jac p1 = mora_p256_mul(&u1, &g);
    MoraP256Jac p2 = mora_p256_mul(&u2, &q);
    MoraP256Jac sum = mora_p256_add(&p1, &p2);
    MoraU256 vx, vy;
    if (!mora_p256_to_affine(&sum, &vx, &vy)) return false;
    MoraU256 v = mora_u256_reduce_n(&vx);
    return mora_u256_cmp(&v, &r) == 0;
}

static bool mora_crypto_p256_pub_valid(const char *pub_hex) {
    if (!pub_hex || strlen(pub_hex) != 130u) return false;
    uint8_t raw[65];
    for (size_t i = 0u; i < 65u; i++) {
        int hi = mora_p256_hex_nibble(pub_hex[i * 2u]);
        int lo = mora_p256_hex_nibble(pub_hex[i * 2u + 1u]);
        if (hi < 0 || lo < 0) return false;
        raw[i] = (uint8_t)((hi << 4) | lo);
    }
    if (raw[0] != 0x04u) return false;
    MoraU256 x = mora_u256_from_be(raw + 1u);
    MoraU256 y = mora_u256_from_be(raw + 33u);
    if (mora_u256_cmp(&x, &MORA_P256_P) >= 0 || mora_u256_cmp(&y, &MORA_P256_P) >= 0) return false;
    MoraU256 lhs = mora_u256_mul_mod(&y, &y, &MORA_P256_P);
    MoraU256 x2 = mora_u256_mul_mod(&x, &x, &MORA_P256_P);
    MoraU256 x3 = mora_u256_mul_mod(&x2, &x, &MORA_P256_P);
    MoraU256 ax = mora_u256_mul_mod(&MORA_U256_THREE, &x, &MORA_P256_P);
    MoraU256 x3ax = mora_u256_sub_mod(&x3, &ax, &MORA_P256_P);
    MoraU256 rhs = mora_u256_add_mod(&x3ax, &MORA_P256_B, &MORA_P256_P);
    return mora_u256_cmp(&lhs, &rhs) == 0;
}

static MoraBytes mora_crypto_p256_ecdh(const char *priv_hex, const char *peer_pub_hex) {
    MoraU256 d = mora_p256_parse_priv(priv_hex);
    MoraP256Jac peer = mora_p256_parse_pub(peer_pub_hex);
    MoraP256Jac shared = mora_p256_mul(&d, &peer);
    MoraU256 sx, sy;
    if (!mora_p256_to_affine(&shared, &sx, &sy)) {
        fprintf(stderr, "error[E0401]: titik ECDH P-256 tak hingga\n");
        exit(1);
    }
    uint8_t out[32];
    mora_u256_to_be(&sx, out);
    return mora_bytes_from_raw(out, 32u);
}

typedef int64_t MoraXFe[16];

static void mora_xfe_carry(MoraXFe o) {
    for (int i = 0; i < 16; i++) {
        o[i] += ((int64_t)1 << 16);
        int64_t c = o[i] >> 16;
        if (i < 15) o[i + 1] += c - 1;
        else o[0] += 38 * (c - 1);
        o[i] -= c << 16;
    }
}

static void mora_xfe_cswap(MoraXFe p, MoraXFe q, int64_t b) {
    int64_t c = ~(b - 1);
    for (int i = 0; i < 16; i++) {
        int64_t t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

static void mora_xfe_add(MoraXFe o, const MoraXFe a, const MoraXFe b) {
    for (int i = 0; i < 16; i++) o[i] = a[i] + b[i];
}

static void mora_xfe_sub(MoraXFe o, const MoraXFe a, const MoraXFe b) {
    for (int i = 0; i < 16; i++) o[i] = a[i] - b[i];
}

static void mora_xfe_mul(MoraXFe o, const MoraXFe a, const MoraXFe b) {
    int64_t t[31];
    for (int i = 0; i < 31; i++) t[i] = 0;
    for (int i = 0; i < 16; i++) {
        for (int j = 0; j < 16; j++) t[i + j] += a[i] * b[j];
    }
    for (int i = 0; i < 15; i++) t[i] += 38 * t[i + 16];
    for (int i = 0; i < 16; i++) o[i] = t[i];
    mora_xfe_carry(o);
    mora_xfe_carry(o);
}

static void mora_xfe_sq(MoraXFe o, const MoraXFe a) {
    mora_xfe_mul(o, a, a);
}

static void mora_xfe_inv(MoraXFe o, const MoraXFe i_in) {
    MoraXFe c;
    for (int k = 0; k < 16; k++) c[k] = i_in[k];
    for (int a = 253; a >= 0; a--) {
        mora_xfe_sq(c, c);
        if (a != 2 && a != 4) mora_xfe_mul(c, c, i_in);
    }
    for (int k = 0; k < 16; k++) o[k] = c[k];
}

static void mora_x25519_scalarmult(uint8_t out[32], const uint8_t k_in[32], const uint8_t u_in[32]) {
    uint8_t z[32];
    memcpy(z, k_in, 32u);
    z[0] &= 248u;
    z[31] &= 127u;
    z[31] |= 64u;

    MoraXFe x, a, b, c, d, e, f, t, e2;
    for (int i = 0; i < 16; i++) {
        x[i] = (int64_t)u_in[2 * i] + ((int64_t)u_in[2 * i + 1] << 8);
        a[i] = 0; c[i] = 0; d[i] = 0; f[i] = 0;
    }
    x[15] &= 0x7fff;
    a[0] = 1; d[0] = 1;
    f[0] = 0xdb41; f[1] = 1;
    for (int i = 0; i < 16; i++) b[i] = x[i];

    for (int i = 254; i >= 0; i--) {
        int64_t r = (z[i >> 3] >> (i & 7)) & 1;
        mora_xfe_cswap(a, b, r);
        mora_xfe_cswap(c, d, r);
        mora_xfe_add(e, a, c);
        mora_xfe_sub(a, a, c);
        mora_xfe_add(c, b, d);
        mora_xfe_sub(b, b, d);
        mora_xfe_sq(d, e);
        mora_xfe_sq(t, a);
        mora_xfe_mul(a, c, a);
        mora_xfe_mul(c, b, e);
        mora_xfe_add(e2, a, c);
        mora_xfe_sub(a, a, c);
        mora_xfe_sq(b, a);
        mora_xfe_sub(c, d, t);
        mora_xfe_mul(a, c, f);
        mora_xfe_add(a, a, d);
        mora_xfe_mul(c, c, a);
        mora_xfe_mul(a, d, t);
        mora_xfe_mul(d, b, x);
        mora_xfe_sq(b, e2);
        mora_xfe_cswap(a, b, r);
        mora_xfe_cswap(c, d, r);
    }
    MoraXFe inv_c, res;
    mora_xfe_inv(inv_c, c);
    mora_xfe_mul(res, a, inv_c);
    mora_xfe_carry(res);
    mora_xfe_carry(res);
    mora_xfe_carry(res);
    MoraXFe m;
    for (int j = 0; j < 2; j++) {
        m[0] = res[0] - 0xffed;
        for (int i = 1; i < 15; i++) {
            m[i] = res[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = res[15] - 0x7fff - ((m[14] >> 16) & 1);
        int64_t br = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        mora_xfe_cswap(res, m, 1 - br);
    }
    for (int i = 0; i < 16; i++) {
        out[2 * i] = (uint8_t)(res[i] & 0xff);
        out[2 * i + 1] = (uint8_t)((res[i] >> 8) & 0xff);
    }
}

static void mora_x25519_decode_hex32(const char *hex, uint8_t out[32], const char *label) {
    if (!hex || strlen(hex) != 64u) {
        fprintf(stderr, "error[E0401]: %s X25519 harus 64 karakter hex (32 byte)\n", label);
        exit(1);
    }
    for (size_t i = 0u; i < 32u; i++) {
        int hi = mora_hex_nibble(hex[i * 2u]);
        int lo = mora_hex_nibble(hex[i * 2u + 1u]);
        if (hi < 0 || lo < 0) {
            fprintf(stderr, "error[E0401]: %s X25519 mengandung karakter non-hex\n", label);
            exit(1);
        }
        out[i] = (uint8_t)((hi << 4) | lo);
    }
}

static MoraMap mora_crypto_x25519_keypair(MoraArena *a) {
    uint8_t priv_b[32], pub_b[32], base[32];
    mora_fill_random_bytes(priv_b, 32u);
    priv_b[0] &= 248u;
    priv_b[31] &= 127u;
    priv_b[31] |= 64u;
    memset(base, 0, 32u);
    base[0] = 9u;
    mora_x25519_scalarmult(pub_b, priv_b, base);

    const char *priv_hex = mora_p256_encode_hex_arena(a, priv_b, 32u);
    const char *pub_hex = mora_p256_encode_hex_arena(a, pub_b, 32u);
    MoraMap m = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    const char *k1 = "private";
    const char *k2 = "public";
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k1, &priv_hex, NULL);
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k2, &pub_hex, NULL);
    return m;
}

static MoraBytes mora_crypto_x25519_dh(const char *priv_hex, const char *peer_pub_hex) {
    uint8_t sk[32], pk[32], shared[32];
    mora_x25519_decode_hex32(priv_hex, sk, "private key");
    mora_x25519_decode_hex32(peer_pub_hex, pk, "public key");
    mora_x25519_scalarmult(shared, sk, pk);
    uint8_t acc = 0u;
    for (size_t i = 0u; i < 32u; i++) acc |= shared[i];
    if (acc == 0u) {
        fprintf(stderr, "error[E0401]: output X25519 nol (public key low-order tidak valid)\n");
        exit(1);
    }
    return mora_bytes_from_raw(shared, 32u);
}

static MoraBytes mora_crypto_aes_cbc_encrypt(MoraBytes key, MoraBytes iv, MoraBytes pt) {
    MoraAesKey aes;
    const uint8_t *kptr = (key.len > 0u && key.buf && key.buf->data) ? (key.buf->data + key.off) : NULL;
    const uint8_t *ivptr = (iv.len > 0u && iv.buf && iv.buf->data) ? (iv.buf->data + iv.off) : NULL;
    if (!kptr || !mora_aes_init(&aes, kptr, key.len)) {
        fprintf(stderr, "error[E0401]: panjang kunci 'crypto.aes_cbc_encrypt' harus 16 atau 32 byte\n");
        exit(1);
    }
    if (!ivptr || iv.len != 16u) {
        fprintf(stderr, "error[E0401]: panjang IV 'crypto.aes_cbc_encrypt' harus 16 byte\n");
        exit(1);
    }
    const uint8_t *pptr = (pt.len > 0u && pt.buf && pt.buf->data) ? (pt.buf->data + pt.off) : (const uint8_t *)"";
    size_t pad = 16u - (pt.len % 16u);
    size_t total = pt.len + pad;
    uint8_t *out = (uint8_t *)malloc(total);
    if (!out) { fprintf(stderr, "mora native OOM (aes_cbc_encrypt)\n"); exit(1); }

    uint8_t prev[16];
    memcpy(prev, ivptr, 16u);
    for (size_t off = 0u; off < total; off += 16u) {
        uint8_t blk[16];
        for (size_t j = 0u; j < 16u; j++) {
            uint8_t b = (off + j < pt.len) ? pptr[off + j] : (uint8_t)pad;
            blk[j] = (uint8_t)(b ^ prev[j]);
        }
        mora_aes_encrypt_block(&aes, blk, out + off);
        memcpy(prev, out + off, 16u);
    }
    MoraBytes res = mora_bytes_from_raw(out, total);
    free(out);
    return res;
}

static MoraBytes mora_crypto_aes_cbc_decrypt_raw(MoraBytes key, MoraBytes iv, MoraBytes ct, bool *out_ok) {
    MoraAesKey aes;
    const uint8_t *kptr = (key.len > 0u && key.buf && key.buf->data) ? (key.buf->data + key.off) : NULL;
    const uint8_t *ivptr = (iv.len > 0u && iv.buf && iv.buf->data) ? (iv.buf->data + iv.off) : NULL;
    if (!kptr || !mora_aes_init(&aes, kptr, key.len)) {
        fprintf(stderr, "error[E0401]: panjang kunci 'crypto.aes_cbc_decrypt' harus 16 atau 32 byte\n");
        exit(1);
    }
    if (!ivptr || iv.len != 16u) {
        fprintf(stderr, "error[E0401]: panjang IV 'crypto.aes_cbc_decrypt' harus 16 byte\n");
        exit(1);
    }
    if (ct.len == 0u || (ct.len % 16u) != 0u || !ct.buf || !ct.buf->data) {
        if (out_ok) *out_ok = false;
        return mora_bytes_from_raw(NULL, 0u);
    }
    const uint8_t *cptr = ct.buf->data + ct.off;
    uint8_t *out = (uint8_t *)malloc(ct.len);
    if (!out) { fprintf(stderr, "mora native OOM (aes_cbc_decrypt)\n"); exit(1); }

    uint8_t prev[16];
    memcpy(prev, ivptr, 16u);
    for (size_t off = 0u; off < ct.len; off += 16u) {
        uint8_t dec[16];
        mora_aes_decrypt_block(&aes, cptr + off, dec);
        for (size_t j = 0u; j < 16u; j++) {
            out[off + j] = (uint8_t)(dec[j] ^ prev[j]);
        }
        memcpy(prev, cptr + off, 16u);
    }
    uint8_t pad = out[ct.len - 1u];
    uint8_t bad = (pad == 0u || pad > 16u) ? 1u : 0u;
    size_t pad_sz = (pad >= 1u && pad <= 16u) ? (size_t)pad : 1u;
    for (size_t j = 0u; j < 16u; j++) {
        if (j < pad_sz && out[ct.len - 1u - j] != pad) {
            bad = 1u;
        }
    }
    if (bad != 0u) {
        free(out);
        if (out_ok) *out_ok = false;
        return mora_bytes_from_raw(NULL, 0u);
    }
    MoraBytes res = mora_bytes_from_raw(out, ct.len - pad_sz);
    free(out);
    if (out_ok) *out_ok = true;
    return res;
}

static MoraBytes mora_crypto_aes_cfb8_encrypt(MoraBytes key, MoraBytes iv, MoraBytes pt) {
    MoraAesKey aes;
    const uint8_t *kptr = (key.len > 0u && key.buf && key.buf->data) ? (key.buf->data + key.off) : NULL;
    const uint8_t *ivptr = (iv.len > 0u && iv.buf && iv.buf->data) ? (iv.buf->data + iv.off) : NULL;
    if (!kptr || !mora_aes_init(&aes, kptr, key.len)) {
        fprintf(stderr, "error[E0401]: panjang kunci 'crypto.aes_cfb8_encrypt' harus 16 atau 32 byte\n");
        exit(1);
    }
    if (!ivptr || iv.len != 16u) {
        fprintf(stderr, "error[E0401]: panjang IV 'crypto.aes_cfb8_encrypt' harus 16 byte\n");
        exit(1);
    }
    const uint8_t *pptr = (pt.len > 0u && pt.buf && pt.buf->data) ? (pt.buf->data + pt.off) : (const uint8_t *)"";
    uint8_t *out = pt.len ? (uint8_t *)malloc(pt.len) : NULL;
    if (pt.len && !out) { fprintf(stderr, "mora native OOM (aes_cfb8_encrypt)\n"); exit(1); }
    uint8_t reg[16];
    memcpy(reg, ivptr, 16u);
    for (size_t i = 0u; i < pt.len; i++) {
        uint8_t ks[16];
        mora_aes_encrypt_block(&aes, reg, ks);
        uint8_t cb = (uint8_t)(pptr[i] ^ ks[0]);
        out[i] = cb;
        memmove(reg, reg + 1, 15u);
        reg[15] = cb;
    }
    MoraBytes res = mora_bytes_from_raw(out, pt.len);
    free(out);
    return res;
}

static MoraBytes mora_crypto_aes_cfb8_decrypt(MoraBytes key, MoraBytes iv, MoraBytes ct) {
    MoraAesKey aes;
    const uint8_t *kptr = (key.len > 0u && key.buf && key.buf->data) ? (key.buf->data + key.off) : NULL;
    const uint8_t *ivptr = (iv.len > 0u && iv.buf && iv.buf->data) ? (iv.buf->data + iv.off) : NULL;
    if (!kptr || !mora_aes_init(&aes, kptr, key.len)) {
        fprintf(stderr, "error[E0401]: panjang kunci 'crypto.aes_cfb8_decrypt' harus 16 atau 32 byte\n");
        exit(1);
    }
    if (!ivptr || iv.len != 16u) {
        fprintf(stderr, "error[E0401]: panjang IV 'crypto.aes_cfb8_decrypt' harus 16 byte\n");
        exit(1);
    }
    const uint8_t *cptr = (ct.len > 0u && ct.buf && ct.buf->data) ? (ct.buf->data + ct.off) : (const uint8_t *)"";
    uint8_t *out = ct.len ? (uint8_t *)malloc(ct.len) : NULL;
    if (ct.len && !out) { fprintf(stderr, "mora native OOM (aes_cfb8_decrypt)\n"); exit(1); }
    uint8_t reg[16];
    memcpy(reg, ivptr, 16u);
    for (size_t i = 0u; i < ct.len; i++) {
        uint8_t ks[16];
        mora_aes_encrypt_block(&aes, reg, ks);
        uint8_t cb = cptr[i];
        out[i] = (uint8_t)(cb ^ ks[0]);
        memmove(reg, reg + 1, 15u);
        reg[15] = cb;
    }
    MoraBytes res = mora_bytes_from_raw(out, ct.len);
    free(out);
    return res;
}

/* ==== Pure-C99 TOML 1.0 & YAML 1.2 Parsers (to JSON for mora_json_parse) ==== */

typedef enum {
    MORA_CFG_NULL = 0,
    MORA_CFG_BOOL,
    MORA_CFG_INT,
    MORA_CFG_FLOAT,
    MORA_CFG_STR,
    MORA_CFG_ARRAY,
    MORA_CFG_OBJECT
} MoraCfgKind;

typedef struct MoraCfgVal MoraCfgVal;

typedef struct {
    char *key;
    MoraCfgVal *val;
} MoraCfgKV;

struct MoraCfgVal {
    MoraCfgKind kind;
    bool b;
    int64_t i;
    double f;
    char *s;
    MoraCfgVal **items;
    size_t len;
    size_t cap;
    MoraCfgKV *kvs;
    bool is_array_table;
};

static MoraCfgVal *mora_cfg_new(MoraCfgKind kind) {
    MoraCfgVal *v = (MoraCfgVal *)calloc(1u, sizeof(MoraCfgVal));
    if (!v) { fprintf(stderr, "mora native OOM (cfg)\n"); exit(1); }
    v->kind = kind;
    return v;
}

static char *mora_cfg_strdup_n(const char *s, size_t n) {
    char *p = (char *)malloc(n + 1u);
    if (!p) { fprintf(stderr, "mora native OOM (cfg strdup)\n"); exit(1); }
    if (n > 0u) memcpy(p, s, n);
    p[n] = '\0';
    return p;
}

static MoraCfgVal *mora_cfg_str_n(const char *s, size_t n) {
    MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR);
    v->s = mora_cfg_strdup_n(s, n);
    return v;
}

static void mora_cfg_arr_push(MoraCfgVal *arr, MoraCfgVal *item) {
    if (arr->len == arr->cap) {
        size_t nc = arr->cap ? arr->cap * 2u : 8u;
        arr->items = (MoraCfgVal **)realloc(arr->items, nc * sizeof(MoraCfgVal *));
        if (!arr->items) { fprintf(stderr, "mora native OOM (cfg arr)\n"); exit(1); }
        arr->cap = nc;
    }
    arr->items[arr->len++] = item;
}

static MoraCfgVal *mora_cfg_obj_get(const MoraCfgVal *obj, const char *key) {
    if (!obj || obj->kind != MORA_CFG_OBJECT) return NULL;
    for (size_t i = 0u; i < obj->len; i++) {
        if (strcmp(obj->kvs[i].key, key) == 0) return obj->kvs[i].val;
    }
    return NULL;
}

static void mora_cfg_obj_set(MoraCfgVal *obj, const char *key, MoraCfgVal *val) {
    for (size_t i = 0u; i < obj->len; i++) {
        if (strcmp(obj->kvs[i].key, key) == 0) {
            obj->kvs[i].val = val;
            return;
        }
    }
    if (obj->len == obj->cap) {
        size_t nc = obj->cap ? obj->cap * 2u : 8u;
        obj->kvs = (MoraCfgKV *)realloc(obj->kvs, nc * sizeof(MoraCfgKV));
        if (!obj->kvs) { fprintf(stderr, "mora native OOM (cfg obj)\n"); exit(1); }
        obj->cap = nc;
    }
    obj->kvs[obj->len].key = mora_cfg_strdup_n(key, strlen(key));
    obj->kvs[obj->len].val = val;
    obj->len++;
}

static void mora_cfg_free(MoraCfgVal *v) {
    if (!v) return;
    if (v->kind == MORA_CFG_STR) free(v->s);
    else if (v->kind == MORA_CFG_ARRAY) {
        for (size_t i = 0u; i < v->len; i++) mora_cfg_free(v->items[i]);
        free(v->items);
    } else if (v->kind == MORA_CFG_OBJECT) {
        for (size_t i = 0u; i < v->len; i++) {
            free(v->kvs[i].key);
            mora_cfg_free(v->kvs[i].val);
        }
        free(v->kvs);
    }
    free(v);
}

static void mora_cfg_emit_json(MoraStrBuf *sb, const MoraCfgVal *v) {
    if (!v || v->kind == MORA_CFG_NULL) { mora_sb_push_str(sb, "null"); return; }
    if (v->kind == MORA_CFG_BOOL) { mora_sb_push_str(sb, v->b ? "true" : "false"); return; }
    if (v->kind == MORA_CFG_INT) {
        char buf[32];
        snprintf(buf, sizeof(buf), "%lld", (long long)v->i);
        mora_sb_push_str(sb, buf);
        return;
    }
    if (v->kind == MORA_CFG_FLOAT) {
        char buf[64];
        snprintf(buf, sizeof(buf), "%.17g", v->f);
        mora_sb_push_str(sb, buf);
        return;
    }
    if (v->kind == MORA_CFG_STR) { mora_json_write_escaped_str(sb, v->s); return; }
    if (v->kind == MORA_CFG_ARRAY) {
        mora_sb_push_bytes(sb, "[", 1u);
        for (size_t i = 0u; i < v->len; i++) {
            if (i > 0u) mora_sb_push_bytes(sb, ",", 1u);
            mora_cfg_emit_json(sb, v->items[i]);
        }
        mora_sb_push_bytes(sb, "]", 1u);
        return;
    }
    mora_sb_push_bytes(sb, "{", 1u);
    for (size_t i = 0u; i < v->len; i++) {
        if (i > 0u) mora_sb_push_bytes(sb, ",", 1u);
        mora_json_write_escaped_str(sb, v->kvs[i].key);
        mora_sb_push_bytes(sb, ":", 1u);
        mora_cfg_emit_json(sb, v->kvs[i].val);
    }
    mora_sb_push_bytes(sb, "}", 1u);
}

static void mora_cfg_fail(const char *kind, const char *msg) {
    fprintf(stderr, "mora native %s parse error: %s\n", kind, msg);
    exit(1);
}

static bool mora_cfg_parse_i64_str(const char *s, size_t n, int64_t *out) {
    if (n == 0u) return false;
    char *clean = (char *)malloc(n + 1u);
    if (!clean) return false;
    size_t j = 0u;
    for (size_t i = 0u; i < n; i++) {
        if (s[i] != '_') clean[j++] = s[i];
    }
    clean[j] = '\0';
    if (j == 0u) { free(clean); return false; }
    char *end = NULL;
    long long v = 0;
    if (j > 2u && clean[0] == '0' && (clean[1] == 'x' || clean[1] == 'X')) {
        v = strtoll(clean + 2, &end, 16);
    } else if (j > 2u && clean[0] == '0' && (clean[1] == 'o' || clean[1] == 'O')) {
        v = strtoll(clean + 2, &end, 8);
    } else if (j > 2u && clean[0] == '0' && (clean[1] == 'b' || clean[1] == 'B')) {
        v = strtoll(clean + 2, &end, 2);
    } else {
        v = strtoll(clean, &end, 10);
    }
    bool ok = (end && *end == '\0');
    free(clean);
    if (ok) *out = (int64_t)v;
    return ok;
}

static bool mora_cfg_parse_f64_str(const char *s, size_t n, double *out) {
    if (n == 0u) return false;
    char *clean = (char *)malloc(n + 1u);
    if (!clean) return false;
    size_t j = 0u;
    bool has_dot_or_exp = false;
    for (size_t i = 0u; i < n; i++) {
        if (s[i] == '.' || s[i] == 'e' || s[i] == 'E') has_dot_or_exp = true;
        if (s[i] != '_') clean[j++] = s[i];
    }
    clean[j] = '\0';
    if (!has_dot_or_exp || j == 0u) { free(clean); return false; }
    char *end = NULL;
    double v = strtod(clean, &end);
    bool ok = (end && *end == '\0');
    free(clean);
    if (ok) *out = v;
    return ok;
}

/* ---- TOML 1.0 C99 Parser ---- */

typedef struct {
    const char *src;
    size_t len;
    size_t pos;
} MoraTomlP;

static void mora_toml_skip_ws_inline(MoraTomlP *p) {
    while (p->pos < p->len && (p->src[p->pos] == ' ' || p->src[p->pos] == '\t')) p->pos++;
}

static void mora_toml_skip_ws_comments(MoraTomlP *p) {
    for (;;) {
        while (p->pos < p->len && (p->src[p->pos] == ' ' || p->src[p->pos] == '\t' || p->src[p->pos] == '\r' || p->src[p->pos] == '\n')) p->pos++;
        if (p->pos < p->len && p->src[p->pos] == '#') {
            while (p->pos < p->len && p->src[p->pos] != '\n') p->pos++;
            continue;
        }
        break;
    }
}

static char *mora_toml_parse_basic_str(MoraTomlP *p, bool multi) {
    MoraStrBuf sb; mora_sb_init(&sb);
    if (multi) {
        p->pos += 3u;
        if (p->pos < p->len && p->src[p->pos] == '\r') p->pos++;
        if (p->pos < p->len && p->src[p->pos] == '\n') p->pos++;
    } else {
        p->pos += 1u;
    }
    while (p->pos < p->len) {
        if (multi) {
            if (p->pos + 2u < p->len && p->src[p->pos] == '"' && p->src[p->pos + 1u] == '"' && p->src[p->pos + 2u] == '"') {
                p->pos += 3u;
                char *out = mora_cfg_strdup_n(sb.buf ? sb.buf : "", sb.len);
                free(sb.buf);
                return out;
            }
        } else {
            if (p->src[p->pos] == '"') {
                p->pos += 1u;
                char *out = mora_cfg_strdup_n(sb.buf ? sb.buf : "", sb.len);
                free(sb.buf);
                return out;
            }
            if (p->src[p->pos] == '\n' || p->src[p->pos] == '\r') {
                free(sb.buf);
                mora_cfg_fail("toml", "newline di dalam basic string");
            }
        }
        if (p->src[p->pos] == '\\') {
            p->pos++;
            if (p->pos >= p->len) { free(sb.buf); mora_cfg_fail("toml", "escape tidak lengkap"); }
            char c = p->src[p->pos++];
            char out_c = c;
            if (c == 'n') out_c = '\n';
            else if (c == 'r') out_c = '\r';
            else if (c == 't') out_c = '\t';
            else if (c == 'b') out_c = '\b';
            else if (c == 'f') out_c = '\f';
            else if (c == '\\') out_c = '\\';
            else if (c == '"') out_c = '"';
            else if (multi && (c == '\n' || c == '\r' || c == ' ' || c == '\t')) {
                while (p->pos < p->len && (p->src[p->pos] == ' ' || p->src[p->pos] == '\t' || p->src[p->pos] == '\r' || p->src[p->pos] == '\n')) p->pos++;
                continue;
            }
            mora_sb_push_bytes(&sb, &out_c, 1u);
        } else {
            mora_sb_push_bytes(&sb, &p->src[p->pos], 1u);
            p->pos++;
        }
    }
    free(sb.buf);
    mora_cfg_fail("toml", "string tidak ditutup");
    return NULL;
}

static char *mora_toml_parse_lit_str(MoraTomlP *p, bool multi) {
    if (multi) {
        p->pos += 3u;
        if (p->pos < p->len && p->src[p->pos] == '\r') p->pos++;
        if (p->pos < p->len && p->src[p->pos] == '\n') p->pos++;
        size_t st = p->pos;
        while (p->pos + 2u < p->len) {
            if (p->src[p->pos] == '\'' && p->src[p->pos + 1u] == '\'' && p->src[p->pos + 2u] == '\'') {
                char *out = mora_cfg_strdup_n(p->src + st, p->pos - st);
                p->pos += 3u;
                return out;
            }
            p->pos++;
        }
        mora_cfg_fail("toml", "multiline literal string tidak ditutup");
    } else {
        p->pos += 1u;
        size_t st = p->pos;
        while (p->pos < p->len && p->src[p->pos] != '\'' && p->src[p->pos] != '\n' && p->src[p->pos] != '\r') p->pos++;
        if (p->pos >= p->len || p->src[p->pos] != '\'') mora_cfg_fail("toml", "literal string tidak ditutup");
        char *out = mora_cfg_strdup_n(p->src + st, p->pos - st);
        p->pos++;
        return out;
    }
    return NULL;
}

static char *mora_toml_parse_key_part(MoraTomlP *p) {
    mora_toml_skip_ws_inline(p);
    if (p->pos >= p->len) mora_cfg_fail("toml", "key diharapkan");
    if (p->src[p->pos] == '"') return mora_toml_parse_basic_str(p, false);
    if (p->src[p->pos] == '\'') return mora_toml_parse_lit_str(p, false);
    size_t st = p->pos;
    while (p->pos < p->len) {
        char c = p->src[p->pos];
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-') p->pos++;
        else break;
    }
    if (p->pos == st) mora_cfg_fail("toml", "key TOML tidak valid");
    return mora_cfg_strdup_n(p->src + st, p->pos - st);
}

static void mora_toml_parse_dotted_key(MoraTomlP *p, char ***out_parts, size_t *out_n) {
    char **parts = NULL;
    size_t n = 0u;
    for (;;) {
        char *k = mora_toml_parse_key_part(p);
        parts = (char **)realloc(parts, (n + 1u) * sizeof(char *));
        parts[n++] = k;
        mora_toml_skip_ws_inline(p);
        if (p->pos < p->len && p->src[p->pos] == '.') { p->pos++; continue; }
        break;
    }
    *out_parts = parts;
    *out_n = n;
}

static MoraCfgVal *mora_toml_parse_value(MoraTomlP *p);

static MoraCfgVal *mora_toml_parse_array(MoraTomlP *p) {
    p->pos++; /* '[' */
    MoraCfgVal *arr = mora_cfg_new(MORA_CFG_ARRAY);
    for (;;) {
        mora_toml_skip_ws_comments(p);
        if (p->pos >= p->len) mora_cfg_fail("toml", "array '[' tidak ditutup");
        if (p->src[p->pos] == ']') { p->pos++; return arr; }
        mora_cfg_arr_push(arr, mora_toml_parse_value(p));
        mora_toml_skip_ws_comments(p);
        if (p->pos < p->len && p->src[p->pos] == ',') { p->pos++; continue; }
        if (p->pos < p->len && p->src[p->pos] == ']') { p->pos++; return arr; }
        mora_cfg_fail("toml", "diharapkan ',' atau ']' di array TOML");
    }
}

static void mora_toml_set_dotted(MoraCfgVal *tbl, char **parts, size_t n, MoraCfgVal *val) {
    MoraCfgVal *cur = tbl;
    for (size_t i = 0u; i + 1u < n; i++) {
        MoraCfgVal *nxt = mora_cfg_obj_get(cur, parts[i]);
        if (!nxt) {
            nxt = mora_cfg_new(MORA_CFG_OBJECT);
            mora_cfg_obj_set(cur, parts[i], nxt);
        }
        cur = nxt;
    }
    mora_cfg_obj_set(cur, parts[n - 1u], val);
}

static MoraCfgVal *mora_toml_parse_inline_table(MoraTomlP *p) {
    p->pos++; /* '{' */
    MoraCfgVal *obj = mora_cfg_new(MORA_CFG_OBJECT);
    for (;;) {
        mora_toml_skip_ws_inline(p);
        if (p->pos >= p->len) mora_cfg_fail("toml", "inline table '{' tidak ditutup");
        if (p->src[p->pos] == '}') { p->pos++; return obj; }
        char **parts = NULL; size_t n = 0u;
        mora_toml_parse_dotted_key(p, &parts, &n);
        mora_toml_skip_ws_inline(p);
        if (p->pos >= p->len || p->src[p->pos] != '=') mora_cfg_fail("toml", "diharapkan '=' di inline table");
        p->pos++;
        mora_toml_skip_ws_inline(p);
        MoraCfgVal *val = mora_toml_parse_value(p);
        mora_toml_set_dotted(obj, parts, n, val);
        for (size_t i = 0u; i < n; i++) free(parts[i]);
        free(parts);
        mora_toml_skip_ws_inline(p);
        if (p->pos < p->len && p->src[p->pos] == ',') { p->pos++; continue; }
        if (p->pos < p->len && p->src[p->pos] == '}') { p->pos++; return obj; }
        mora_cfg_fail("toml", "diharapkan ',' atau '}' di inline table");
    }
}

static MoraCfgVal *mora_toml_parse_value(MoraTomlP *p) {
    mora_toml_skip_ws_inline(p);
    if (p->pos >= p->len) mora_cfg_fail("toml", "nilai diharapkan");
    char c = p->src[p->pos];
    if (c == '"') {
        bool multi = (p->pos + 2u < p->len && p->src[p->pos + 1u] == '"' && p->src[p->pos + 2u] == '"');
        char *s = mora_toml_parse_basic_str(p, multi);
        MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR);
        v->s = s;
        return v;
    }
    if (c == '\'') {
        bool multi = (p->pos + 2u < p->len && p->src[p->pos + 1u] == '\'' && p->src[p->pos + 2u] == '\'');
        char *s = mora_toml_parse_lit_str(p, multi);
        MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR);
        v->s = s;
        return v;
    }
    if (c == '[') return mora_toml_parse_array(p);
    if (c == '{') return mora_toml_parse_inline_table(p);
    size_t st = p->pos;
    while (p->pos < p->len) {
        char ch = p->src[p->pos];
        if (ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' || ch == '#' || ch == ',' || ch == ']' || ch == '}') break;
        p->pos++;
    }
    size_t n = p->pos - st;
    if (n == 4u && strncmp(p->src + st, "true", 4u) == 0) { MoraCfgVal *v = mora_cfg_new(MORA_CFG_BOOL); v->b = true; return v; }
    if (n == 5u && strncmp(p->src + st, "false", 5u) == 0) { MoraCfgVal *v = mora_cfg_new(MORA_CFG_BOOL); v->b = false; return v; }
    int64_t iv = 0;
    if (mora_cfg_parse_i64_str(p->src + st, n, &iv)) { MoraCfgVal *v = mora_cfg_new(MORA_CFG_INT); v->i = iv; return v; }
    double fv = 0.0;
    if (mora_cfg_parse_f64_str(p->src + st, n, &fv)) { MoraCfgVal *v = mora_cfg_new(MORA_CFG_FLOAT); v->f = fv; return v; }
    mora_cfg_fail("toml", "literal TOML tidak valid");
    return NULL;
}

static MoraCfgVal *mora_toml_ensure_table(MoraCfgVal *root, char **parts, size_t n, bool array_table) {
    MoraCfgVal *cur = root;
    for (size_t i = 0u; i < n; i++) {
        bool is_last = (i + 1u == n);
        MoraCfgVal *existing = mora_cfg_obj_get(cur, parts[i]);
        if (is_last && array_table) {
            if (!existing) {
                existing = mora_cfg_new(MORA_CFG_ARRAY);
                existing->is_array_table = true;
                mora_cfg_obj_set(cur, parts[i], existing);
            } else if (existing->kind != MORA_CFG_ARRAY) {
                mora_cfg_fail("toml", "konflik tipe array-of-tables");
            }
            MoraCfgVal *elem = mora_cfg_new(MORA_CFG_OBJECT);
            mora_cfg_arr_push(existing, elem);
            cur = elem;
        } else {
            if (!existing) {
                existing = mora_cfg_new(MORA_CFG_OBJECT);
                mora_cfg_obj_set(cur, parts[i], existing);
            } else if (existing->kind == MORA_CFG_ARRAY) {
                if (existing->len == 0u) mora_cfg_fail("toml", "array-of-tables kosong");
                existing = existing->items[existing->len - 1u];
            } else if (existing->kind != MORA_CFG_OBJECT) {
                mora_cfg_fail("toml", "konflik tipe tabel TOML");
            }
            cur = existing;
        }
    }
    return cur;
}

static const char *mora_toml_to_json(MoraArena *a, const char *raw) {
    MoraTomlP p = { raw ? raw : "", raw ? strlen(raw) : 0u, 0u };
    MoraCfgVal *root = mora_cfg_new(MORA_CFG_OBJECT);
    MoraCfgVal *cur = root;

    for (;;) {
        mora_toml_skip_ws_comments(&p);
        if (p.pos >= p.len) break;
        if (p.src[p.pos] == '[') {
            bool is_arr = (p.pos + 1u < p.len && p.src[p.pos + 1u] == '[');
            p.pos += is_arr ? 2u : 1u;
            char **parts = NULL; size_t n = 0u;
            mora_toml_parse_dotted_key(&p, &parts, &n);
            mora_toml_skip_ws_inline(&p);
            if (is_arr) {
                if (p.pos + 1u >= p.len || p.src[p.pos] != ']' || p.src[p.pos + 1u] != ']') mora_cfg_fail("toml", "diharapkan ']]'");
                p.pos += 2u;
            } else {
                if (p.pos >= p.len || p.src[p.pos] != ']') mora_cfg_fail("toml", "diharapkan ']'");
                p.pos += 1u;
            }
            cur = mora_toml_ensure_table(root, parts, n, is_arr);
            for (size_t i = 0u; i < n; i++) free(parts[i]);
            free(parts);
        } else {
            char **parts = NULL; size_t n = 0u;
            mora_toml_parse_dotted_key(&p, &parts, &n);
            mora_toml_skip_ws_inline(&p);
            if (p.pos >= p.len || p.src[p.pos] != '=') mora_cfg_fail("toml", "diharapkan '=' setelah key");
            p.pos++;
            MoraCfgVal *val = mora_toml_parse_value(&p);
            mora_toml_set_dotted(cur, parts, n, val);
            for (size_t i = 0u; i < n; i++) free(parts[i]);
            free(parts);
        }
        mora_toml_skip_ws_inline(&p);
        if (p.pos < p.len && p.src[p.pos] == '#') {
            while (p.pos < p.len && p.src[p.pos] != '\n') p.pos++;
        }
        if (p.pos < p.len) {
            if (p.src[p.pos] == '\r') p.pos++;
            if (p.pos < p.len && p.src[p.pos] == '\n') p.pos++;
            else if (p.pos < p.len) mora_cfg_fail("toml", "token tak terduga di akhir baris");
        }
    }

    MoraStrBuf sb; mora_sb_init(&sb);
    mora_cfg_emit_json(&sb, root);
    mora_cfg_free(root);
    return mora_sb_finish(a, &sb);
}

/* ---- YAML 1.2 C99 Parser ---- */

typedef struct {
    size_t lineno;
    size_t indent;
    char *text;
    char *raw_after;
} MoraYamlLine;

static char *mora_yaml_strip_comment(const char *s, size_t n) {
    bool in_dq = false, in_sq = false;
    size_t end = n;
    for (size_t i = 0u; i < n; i++) {
        char b = s[i];
        if (in_dq) {
            if (b == '\\' && i + 1u < n) { i++; continue; }
            if (b == '"') in_dq = false;
        } else if (in_sq) {
            if (b == '\'') {
                if (i + 1u < n && s[i + 1u] == '\'') { i++; continue; }
                in_sq = false;
            }
        } else if (b == '"') in_dq = true;
        else if (b == '\'') in_sq = true;
        else if (b == '#' && (i == 0u || s[i - 1u] == ' ' || s[i - 1u] == '\t')) { end = i; break; }
    }
    while (end > 0u && (s[end - 1u] == ' ' || s[end - 1u] == '\t')) end--;
    return mora_cfg_strdup_n(s, end);
}

static char *mora_yaml_dq(const char *s, size_t *out_used) {
    MoraStrBuf sb; mora_sb_init(&sb);
    size_t i = 1u;
    while (s[i]) {
        if (s[i] == '"') { *out_used = i + 1u; char *r = mora_cfg_strdup_n(sb.buf ? sb.buf : "", sb.len); free(sb.buf); return r; }
        if (s[i] == '\\' && s[i + 1u]) {
            i++;
            char c = s[i++];
            char oc = c;
            if (c == 'n') oc = '\n'; else if (c == 'r') oc = '\r'; else if (c == 't') oc = '\t';
            else if (c == '\\') oc = '\\'; else if (c == '"') oc = '"'; else if (c == '/') oc = '/';
            mora_sb_push_bytes(&sb, &oc, 1u);
        } else {
            mora_sb_push_bytes(&sb, &s[i], 1u);
            i++;
        }
    }
    free(sb.buf);
    mora_cfg_fail("yaml", "string kutip ganda tidak ditutup");
    return NULL;
}

static char *mora_yaml_sq(const char *s, size_t *out_used) {
    MoraStrBuf sb; mora_sb_init(&sb);
    size_t i = 1u;
    while (s[i]) {
        if (s[i] == '\'') {
            if (s[i + 1u] == '\'') { mora_sb_push_bytes(&sb, "'", 1u); i += 2u; continue; }
            *out_used = i + 1u;
            char *r = mora_cfg_strdup_n(sb.buf ? sb.buf : "", sb.len);
            free(sb.buf);
            return r;
        }
        mora_sb_push_bytes(&sb, &s[i], 1u);
        i++;
    }
    free(sb.buf);
    mora_cfg_fail("yaml", "string kutip tunggal tidak ditutup");
    return NULL;
}

static MoraCfgVal *mora_yaml_parse_scalar(const char *s) {
    while (*s == ' ' || *s == '\t') s++;
    size_t n = strlen(s);
    while (n > 0u && (s[n - 1u] == ' ' || s[n - 1u] == '\t')) n--;
    if (n == 0u || (n == 1u && s[0] == '~') ||
        (n == 4u && (strncmp(s, "null", 4u) == 0 || strncmp(s, "Null", 4u) == 0 || strncmp(s, "NULL", 4u) == 0))) {
        return mora_cfg_new(MORA_CFG_NULL);
    }
    if (s[0] == '"') {
        size_t used = 0u;
        char *str = mora_yaml_dq(s, &used);
        MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR); v->s = str; return v;
    }
    if (s[0] == '\'') {
        size_t used = 0u;
        char *str = mora_yaml_sq(s, &used);
        MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR); v->s = str; return v;
    }
    if ((n == 4u && (strncmp(s, "true", 4u) == 0 || strncmp(s, "True", 4u) == 0 || strncmp(s, "TRUE", 4u) == 0))) {
        MoraCfgVal *v = mora_cfg_new(MORA_CFG_BOOL); v->b = true; return v;
    }
    if ((n == 5u && (strncmp(s, "false", 5u) == 0 || strncmp(s, "False", 5u) == 0 || strncmp(s, "FALSE", 5u) == 0))) {
        MoraCfgVal *v = mora_cfg_new(MORA_CFG_BOOL); v->b = false; return v;
    }
    int64_t iv = 0;
    if (mora_cfg_parse_i64_str(s, n, &iv)) { MoraCfgVal *v = mora_cfg_new(MORA_CFG_INT); v->i = iv; return v; }
    double fv = 0.0;
    if (mora_cfg_parse_f64_str(s, n, &fv)) { MoraCfgVal *v = mora_cfg_new(MORA_CFG_FLOAT); v->f = fv; return v; }
    return mora_cfg_str_n(s, n);
}

static MoraCfgVal *mora_yaml_parse_flow_val(const char **pp);

static void mora_yaml_flow_ws(const char **pp) {
    while (**pp == ' ' || **pp == '\t' || **pp == '\n' || **pp == '\r') (*pp)++;
}

static MoraCfgVal *mora_yaml_parse_flow_seq(const char **pp) {
    (*pp)++; /* '[' */
    MoraCfgVal *arr = mora_cfg_new(MORA_CFG_ARRAY);
    for (;;) {
        mora_yaml_flow_ws(pp);
        if (!**pp) mora_cfg_fail("yaml", "flow sequence '[' tidak ditutup");
        if (**pp == ']') { (*pp)++; return arr; }
        mora_cfg_arr_push(arr, mora_yaml_parse_flow_val(pp));
        mora_yaml_flow_ws(pp);
        if (**pp == ',') { (*pp)++; continue; }
        if (**pp == ']') { (*pp)++; return arr; }
        mora_cfg_fail("yaml", "diharapkan ',' atau ']' di flow sequence");
    }
}

static MoraCfgVal *mora_yaml_parse_flow_map(const char **pp) {
    (*pp)++; /* '{' */
    MoraCfgVal *obj = mora_cfg_new(MORA_CFG_OBJECT);
    for (;;) {
        mora_yaml_flow_ws(pp);
        if (!**pp) mora_cfg_fail("yaml", "flow mapping '{' tidak ditutup");
        if (**pp == '}') { (*pp)++; return obj; }
        char *key = NULL;
        if (**pp == '"') { size_t u = 0u; key = mora_yaml_dq(*pp, &u); *pp += u; }
        else if (**pp == '\'') { size_t u = 0u; key = mora_yaml_sq(*pp, &u); *pp += u; }
        else {
            const char *st = *pp;
            while (**pp && **pp != ':') {
                if (**pp == ',' || **pp == '}') mora_cfg_fail("yaml", "diharapkan ':' di flow mapping");
                (*pp)++;
            }
            const char *en = *pp;
            while (en > st && (en[-1] == ' ' || en[-1] == '\t')) en--;
            key = mora_cfg_strdup_n(st, (size_t)(en - st));
        }
        mora_yaml_flow_ws(pp);
        if (**pp != ':') mora_cfg_fail("yaml", "diharapkan ':' di flow mapping");
        (*pp)++;
        MoraCfgVal *val = mora_yaml_parse_flow_val(pp);
        mora_cfg_obj_set(obj, key, val);
        free(key);
        mora_yaml_flow_ws(pp);
        if (**pp == ',') { (*pp)++; continue; }
        if (**pp == '}') { (*pp)++; return obj; }
        mora_cfg_fail("yaml", "diharapkan ',' atau '}' di flow mapping");
    }
}

static MoraCfgVal *mora_yaml_parse_flow_val(const char **pp) {
    mora_yaml_flow_ws(pp);
    if (!**pp) mora_cfg_fail("yaml", "nilai flow YAML habis");
    if (**pp == '[') return mora_yaml_parse_flow_seq(pp);
    if (**pp == '{') return mora_yaml_parse_flow_map(pp);
    if (**pp == '"') { size_t u = 0u; char *s = mora_yaml_dq(*pp, &u); *pp += u; MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR); v->s = s; return v; }
    if (**pp == '\'') { size_t u = 0u; char *s = mora_yaml_sq(*pp, &u); *pp += u; MoraCfgVal *v = mora_cfg_new(MORA_CFG_STR); v->s = s; return v; }
    const char *st = *pp;
    while (**pp && **pp != ',' && **pp != ']' && **pp != '}') (*pp)++;
    char *sub = mora_cfg_strdup_n(st, (size_t)(*pp - st));
    MoraCfgVal *v = mora_yaml_parse_scalar(sub);
    free(sub);
    return v;
}

static MoraCfgVal *mora_yaml_parse_inline(const char *s) {
    while (*s == ' ' || *s == '\t') s++;
    if (*s == '[' || *s == '{') {
        const char *p = s;
        MoraCfgVal *v = mora_yaml_parse_flow_val(&p);
        mora_yaml_flow_ws(&p);
        if (*p) mora_cfg_fail("yaml", "token tak terduga setelah flow YAML");
        return v;
    }
    return mora_yaml_parse_scalar(s);
}

static bool mora_yaml_split_kv(const char *s, char **out_k, char **out_v) {
    if (s[0] == '"') {
        size_t u = 0u;
        char *k = mora_yaml_dq(s, &u);
        const char *after = s + u;
        while (*after == ' ' || *after == '\t') after++;
        if (*after == ':' && (after[1] == '\0' || after[1] == ' ' || after[1] == '\t')) {
            after++;
            while (*after == ' ' || *after == '\t') after++;
            *out_k = k; *out_v = mora_cfg_strdup_n(after, strlen(after)); return true;
        }
        free(k); return false;
    }
    if (s[0] == '\'') {
        size_t u = 0u;
        char *k = mora_yaml_sq(s, &u);
        const char *after = s + u;
        while (*after == ' ' || *after == '\t') after++;
        if (*after == ':' && (after[1] == '\0' || after[1] == ' ' || after[1] == '\t')) {
            after++;
            while (*after == ' ' || *after == '\t') after++;
            *out_k = k; *out_v = mora_cfg_strdup_n(after, strlen(after)); return true;
        }
        free(k); return false;
    }
    int depth = 0;
    for (size_t i = 0u; s[i]; i++) {
        char b = s[i];
        if (b == '[' || b == '{') depth++;
        else if (b == ']' || b == '}') depth--;
        else if (b == ':' && depth == 0 && (s[i + 1u] == '\0' || s[i + 1u] == ' ' || s[i + 1u] == '\t')) {
            size_t kn = i;
            while (kn > 0u && (s[kn - 1u] == ' ' || s[kn - 1u] == '\t')) kn--;
            const char *vp = s + i + 1u;
            while (*vp == ' ' || *vp == '\t') vp++;
            *out_k = mora_cfg_strdup_n(s, kn);
            *out_v = mora_cfg_strdup_n(vp, strlen(vp));
            return true;
        }
    }
    return false;
}

static bool mora_yaml_is_seq(const char *s) {
    return (s[0] == '-' && (s[1] == '\0' || s[1] == ' '));
}

static bool mora_yaml_is_block_hdr(const char *v) {
    return strcmp(v, "|") == 0 || strcmp(v, "|-") == 0 || strcmp(v, "|+") == 0 ||
           strcmp(v, ">") == 0 || strcmp(v, ">-") == 0 || strcmp(v, ">+") == 0;
}

static MoraCfgVal *mora_yaml_parse_block_scalar(const MoraYamlLine *lines, size_t nlines, size_t *idx, size_t parent_indent, const char *hdr) {
    bool folded = (hdr[0] == '>');
    bool strip = (strchr(hdr, '-') != NULL);
    MoraStrBuf sb; mora_sb_init(&sb);
    bool has_base = false;
    size_t base = 0u;
    size_t count = 0u;
    while (*idx < nlines) {
        const MoraYamlLine *ln = &lines[*idx];
        if (ln->indent <= parent_indent) break;
        if (!has_base) { base = ln->indent; has_base = true; }
        if (ln->indent < base) break;
        if (count > 0u) mora_sb_push_bytes(&sb, folded ? " " : "\n", 1u);
        for (size_t k = 0u; k < ln->indent - base; k++) mora_sb_push_bytes(&sb, " ", 1u);
        size_t rn = strlen(ln->raw_after);
        while (rn > 0u && (ln->raw_after[rn - 1u] == ' ' || ln->raw_after[rn - 1u] == '\t')) rn--;
        if (rn > 0u) mora_sb_push_bytes(&sb, ln->raw_after, rn);
        count++;
        (*idx)++;
    }
    if (!strip && sb.len > 0u) mora_sb_push_bytes(&sb, "\n", 1u);
    MoraCfgVal *v = mora_cfg_str_n(sb.buf ? sb.buf : "", sb.len);
    free(sb.buf);
    return v;
}

static MoraCfgVal *mora_yaml_parse_block(const MoraYamlLine *lines, size_t nlines, size_t *idx, size_t min_indent);
static MoraCfgVal *mora_yaml_parse_mapping(const MoraYamlLine *lines, size_t nlines, size_t *idx, size_t map_indent);

static MoraCfgVal *mora_yaml_parse_sequence(const MoraYamlLine *lines, size_t nlines, size_t *idx, size_t seq_indent) {
    MoraCfgVal *arr = mora_cfg_new(MORA_CFG_ARRAY);
    while (*idx < nlines) {
        const MoraYamlLine *ln = &lines[*idx];
        if (ln->indent < seq_indent || !mora_yaml_is_seq(ln->text)) break;
        if (ln->indent > seq_indent) mora_cfg_fail("yaml", "indentasi item sequence tidak sejajar");
        const char *rest = (ln->text[1] == '\0') ? "" : (ln->text + 2);
        while (*rest == ' ' || *rest == '\t') rest++;
        (*idx)++;
        if (*rest == '\0') {
            if (*idx < nlines && lines[*idx].indent > seq_indent) {
                mora_cfg_arr_push(arr, mora_yaml_parse_block(lines, nlines, idx, seq_indent + 1u));
            } else {
                mora_cfg_arr_push(arr, mora_cfg_new(MORA_CFG_NULL));
            }
            continue;
        }
        char *k = NULL, *v = NULL;
        if (mora_yaml_split_kv(rest, &k, &v)) {
            MoraCfgVal *obj = mora_cfg_new(MORA_CFG_OBJECT);
            size_t item_indent = seq_indent + 2u;
            MoraCfgVal *fv = NULL;
            if (mora_yaml_is_block_hdr(v)) fv = mora_yaml_parse_block_scalar(lines, nlines, idx, seq_indent, v);
            else if (*v == '\0') {
                if (*idx < nlines && (lines[*idx].indent > item_indent || (lines[*idx].indent == item_indent && mora_yaml_is_seq(lines[*idx].text)))) {
                    fv = mora_yaml_parse_block(lines, nlines, idx, item_indent);
                } else fv = mora_cfg_new(MORA_CFG_NULL);
            } else fv = mora_yaml_parse_inline(v);
            mora_cfg_obj_set(obj, k, fv);
            free(k); free(v);
            if (*idx < nlines && lines[*idx].indent >= item_indent && !mora_yaml_is_seq(lines[*idx].text)) {
                MoraCfgVal *extra = mora_yaml_parse_mapping(lines, nlines, idx, lines[*idx].indent);
                for (size_t ei = 0u; ei < extra->len; ei++) {
                    mora_cfg_obj_set(obj, extra->kvs[ei].key, extra->kvs[ei].val);
                    extra->kvs[ei].val = NULL;
                }
                mora_cfg_free(extra);
            }
            mora_cfg_arr_push(arr, obj);
        } else {
            mora_cfg_arr_push(arr, mora_yaml_parse_inline(rest));
        }
    }
    return arr;
}

static MoraCfgVal *mora_yaml_parse_mapping(const MoraYamlLine *lines, size_t nlines, size_t *idx, size_t map_indent) {
    MoraCfgVal *obj = mora_cfg_new(MORA_CFG_OBJECT);
    while (*idx < nlines) {
        const MoraYamlLine *ln = &lines[*idx];
        if (ln->indent < map_indent) break;
        if (ln->indent > map_indent) mora_cfg_fail("yaml", "indentasi mapping tidak sejajar");
        if (mora_yaml_is_seq(ln->text)) break;
        char *k = NULL, *v = NULL;
        if (!mora_yaml_split_kv(ln->text, &k, &v)) mora_cfg_fail("yaml", "diharapkan 'key: value'");
        (*idx)++;
        MoraCfgVal *val = NULL;
        if (mora_yaml_is_block_hdr(v)) val = mora_yaml_parse_block_scalar(lines, nlines, idx, map_indent, v);
        else if (*v == '\0') {
            if (*idx < nlines && (lines[*idx].indent > map_indent || (lines[*idx].indent == map_indent && mora_yaml_is_seq(lines[*idx].text)))) {
                val = mora_yaml_parse_block(lines, nlines, idx, map_indent);
            } else val = mora_cfg_new(MORA_CFG_NULL);
        } else val = mora_yaml_parse_inline(v);
        mora_cfg_obj_set(obj, k, val);
        free(k); free(v);
    }
    return obj;
}

static MoraCfgVal *mora_yaml_parse_block(const MoraYamlLine *lines, size_t nlines, size_t *idx, size_t min_indent) {
    if (*idx >= nlines) return mora_cfg_new(MORA_CFG_NULL);
    size_t bi = lines[*idx].indent;
    if (bi < min_indent) return mora_cfg_new(MORA_CFG_NULL);
    if (mora_yaml_is_seq(lines[*idx].text)) return mora_yaml_parse_sequence(lines, nlines, idx, bi);
    char *k = NULL, *v = NULL;
    if (mora_yaml_split_kv(lines[*idx].text, &k, &v)) {
        free(k); free(v);
        return mora_yaml_parse_mapping(lines, nlines, idx, bi);
    }
    MoraCfgVal *val = mora_yaml_parse_inline(lines[*idx].text);
    (*idx)++;
    return val;
}

static const char *mora_yaml_to_json(MoraArena *a, const char *raw) {
    const char *s = raw ? raw : "";
    size_t slen = strlen(s);
    MoraYamlLine *lines = NULL;
    size_t nlines = 0u, cap = 0u, lineno = 1u;
    size_t pos = 0u;
    while (pos <= slen) {
        size_t end = pos;
        while (end < slen && s[end] != '\n') end++;
        size_t lend = end;
        if (lend > pos && s[lend - 1u] == '\r') lend--;
        size_t indent = 0u;
        while (pos + indent < lend) {
            if (s[pos + indent] == ' ') indent++;
            else if (s[pos + indent] == '\t') mora_cfg_fail("yaml", "tab indentation tidak didukung");
            else break;
        }
        size_t alen = lend - (pos + indent);
        char *stripped = mora_yaml_strip_comment(s + pos + indent, alen);
        if (stripped[0] != '\0' && strcmp(stripped, "---") != 0 && strcmp(stripped, "...") != 0) {
            if (nlines == cap) {
                cap = cap ? cap * 2u : 16u;
                lines = (MoraYamlLine *)realloc(lines, cap * sizeof(MoraYamlLine));
                if (!lines) { fprintf(stderr, "mora native OOM (yaml lines)\n"); exit(1); }
            }
            lines[nlines].lineno = lineno;
            lines[nlines].indent = indent;
            lines[nlines].text = stripped;
            lines[nlines].raw_after = mora_cfg_strdup_n(s + pos + indent, alen);
            nlines++;
        } else {
            free(stripped);
        }
        if (end >= slen) break;
        pos = end + 1u;
        lineno++;
    }

    MoraCfgVal *root = NULL;
    if (nlines == 0u) {
        root = mora_cfg_new(MORA_CFG_OBJECT);
    } else {
        size_t idx = 0u;
        root = mora_yaml_parse_block(lines, nlines, &idx, 0u);
        if (idx < nlines) mora_cfg_fail("yaml", "konten tak terduga di tingkat teratas");
    }
    for (size_t i = 0u; i < nlines; i++) {
        free(lines[i].text);
        free(lines[i].raw_after);
    }
    free(lines);

    MoraStrBuf sb; mora_sb_init(&sb);
    mora_cfg_emit_json(&sb, root);
    mora_cfg_free(root);
    return mora_sb_finish(a, &sb);
}

/* ==== Pure-C99 RFC 1951 DEFLATE, RFC 1952 Gzip & PKZIP ==== */

static uint32_t mora_crc32_raw(const uint8_t *data, size_t len) {
    uint32_t crc = 0xFFFFFFFFu;
    for (size_t i = 0u; i < len; i++) {
        crc ^= (uint32_t)data[i];
        for (int b = 0; b < 8; b++) {
            uint32_t mask = (uint32_t)(-(int32_t)(crc & 1u));
            crc = (crc >> 1) ^ (0xEDB88320u & mask);
        }
    }
    return ~crc;
}

typedef struct {
    uint8_t *data;
    size_t len;
    size_t cap;
} MoraByteVec;

static void mora_bv_reserve(MoraByteVec *v, size_t extra) {
    if (v->len + extra <= v->cap) return;
    size_t nc = v->cap ? v->cap : 64u;
    while (nc < v->len + extra) nc *= 2u;
    uint8_t *nb = (uint8_t *)realloc(v->data, nc);
    if (!nb) { fprintf(stderr, "mora native OOM (archive)\n"); exit(1); }
    v->data = nb;
    v->cap = nc;
}

static void mora_bv_push(MoraByteVec *v, uint8_t b) {
    mora_bv_reserve(v, 1u);
    v->data[v->len++] = b;
}

static void mora_bv_push_bytes(MoraByteVec *v, const uint8_t *src, size_t n) {
    if (n == 0u || !src) return;
    mora_bv_reserve(v, n);
    memcpy(v->data + v->len, src, n);
    v->len += n;
}

static void mora_bv_push_u16le(MoraByteVec *v, uint16_t val) {
    uint8_t b[2] = { (uint8_t)(val & 0xFFu), (uint8_t)((val >> 8) & 0xFFu) };
    mora_bv_push_bytes(v, b, 2u);
}

static void mora_bv_push_u32le(MoraByteVec *v, uint32_t val) {
    uint8_t b[4] = {
        (uint8_t)(val & 0xFFu),
        (uint8_t)((val >> 8) & 0xFFu),
        (uint8_t)((val >> 16) & 0xFFu),
        (uint8_t)((val >> 24) & 0xFFu)
    };
    mora_bv_push_bytes(v, b, 4u);
}

typedef struct {
    MoraByteVec bv;
    uint64_t bit_buf;
    uint32_t bit_cnt;
} MoraBitW;

static void mora_bw_write(MoraBitW *bw, uint32_t val, uint32_t n) {
    bw->bit_buf |= ((uint64_t)val) << bw->bit_cnt;
    bw->bit_cnt += n;
    while (bw->bit_cnt >= 8u) {
        mora_bv_push(&bw->bv, (uint8_t)(bw->bit_buf & 0xFFu));
        bw->bit_buf >>= 8;
        bw->bit_cnt -= 8u;
    }
}

static void mora_bw_write_msb(MoraBitW *bw, uint32_t code, uint32_t len) {
    uint32_t rev = 0u;
    for (uint32_t i = 0u; i < len; i++) {
        if ((code >> (len - 1u - i)) & 1u) rev |= (1u << i);
    }
    mora_bw_write(bw, rev, len);
}

static void mora_bw_finish(MoraBitW *bw) {
    if (bw->bit_cnt > 0u) {
        mora_bv_push(&bw->bv, (uint8_t)(bw->bit_buf & 0xFFu));
        bw->bit_buf = 0u;
        bw->bit_cnt = 0u;
    }
}

static const uint16_t MORA_DEF_LEN_BASE[29] = {
    3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258
};
static const uint8_t MORA_DEF_LEN_EXTRA[29] = {
    0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0
};
static const uint16_t MORA_DEF_DIST_BASE[30] = {
    1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577
};
static const uint8_t MORA_DEF_DIST_EXTRA[30] = {
    0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13
};

static void mora_emit_fixed_lit(MoraBitW *bw, uint32_t sym) {
    if (sym <= 143u) mora_bw_write_msb(bw, 0x30u + sym, 8u);
    else if (sym <= 255u) mora_bw_write_msb(bw, 0x190u + (sym - 144u), 9u);
    else if (sym <= 279u) mora_bw_write_msb(bw, sym - 256u, 7u);
    else mora_bw_write_msb(bw, 0xC0u + (sym - 280u), 8u);
}

static void mora_emit_fixed_match(MoraBitW *bw, size_t length, size_t distance) {
    size_t lidx = 0u;
    while (lidx + 1u < 29u && (size_t)MORA_DEF_LEN_BASE[lidx + 1u] <= length) lidx++;
    mora_emit_fixed_lit(bw, 257u + (uint32_t)lidx);
    uint32_t lex = (uint32_t)MORA_DEF_LEN_EXTRA[lidx];
    if (lex > 0u) mora_bw_write(bw, (uint32_t)(length - (size_t)MORA_DEF_LEN_BASE[lidx]), lex);

    size_t didx = 0u;
    while (didx + 1u < 30u && (size_t)MORA_DEF_DIST_BASE[didx + 1u] <= distance) didx++;
    mora_bw_write_msb(bw, (uint32_t)didx, 5u);
    uint32_t dex = (uint32_t)MORA_DEF_DIST_EXTRA[didx];
    if (dex > 0u) mora_bw_write(bw, (uint32_t)(distance - (size_t)MORA_DEF_DIST_BASE[didx]), dex);
}

static MoraByteVec mora_deflate_stored(const uint8_t *data, size_t len) {
    MoraByteVec out = {0};
    if (len == 0u) {
        const uint8_t empty_blk[5] = { 0x01u, 0x00u, 0x00u, 0xFFu, 0xFFu };
        mora_bv_push_bytes(&out, empty_blk, 5u);
        return out;
    }
    size_t off = 0u;
    while (off < len) {
        size_t chunk = (len - off > 65535u) ? 65535u : (len - off);
        uint8_t bfinal = (off + chunk == len) ? 1u : 0u;
        mora_bv_push(&out, bfinal);
        uint16_t l16 = (uint16_t)chunk;
        mora_bv_push_u16le(&out, l16);
        mora_bv_push_u16le(&out, (uint16_t)(~l16));
        mora_bv_push_bytes(&out, data + off, chunk);
        off += chunk;
    }
    return out;
}

static MoraByteVec mora_deflate_compress_raw(const uint8_t *data, size_t len) {
    if (len == 0u || !data) return mora_deflate_stored(NULL, 0u);
    MoraBitW bw = {0};
    mora_bw_write(&bw, 1u, 1u);
    mora_bw_write(&bw, 1u, 2u);

    const size_t HASH_SIZE = 1u << 15;
    int32_t *head = (int32_t *)malloc(HASH_SIZE * sizeof(int32_t));
    int32_t *prev = (int32_t *)malloc(len * sizeof(int32_t));
    if (!head || !prev) { fprintf(stderr, "mora native OOM (deflate)\n"); exit(1); }
    for (size_t i = 0u; i < HASH_SIZE; i++) head[i] = -1;
    for (size_t i = 0u; i < len; i++) prev[i] = -1;

    size_t pos = 0u;
    while (pos < len) {
        size_t best_len = 0u, best_dist = 0u;
        if (pos + 3u <= len) {
            size_t h = ((((size_t)data[pos] << 10) ^ ((size_t)data[pos + 1u] << 5) ^ (size_t)data[pos + 2u])) & (HASH_SIZE - 1u);
            int32_t cur = head[h];
            prev[pos] = cur;
            head[h] = (int32_t)pos;

            size_t steps = 0u;
            while (cur >= 0 && steps < 32u) {
                size_t cpos = (size_t)cur;
                size_t dist = pos - cpos;
                if (dist == 0u || dist > 32768u) break;
                size_t max_l = (len - pos < 258u) ? (len - pos) : 258u;
                size_t probe = (best_len < max_l) ? best_len : (max_l - 1u);
                if (max_l >= 3u && (best_len < 3u || data[cpos + probe] == data[pos + probe])) {
                    size_t mlen = 0u;
                    while (mlen < max_l && data[cpos + mlen] == data[pos + mlen]) mlen++;
                    if (mlen >= 3u && mlen > best_len) {
                        best_len = mlen;
                        best_dist = dist;
                        if (mlen == 258u) break;
                    }
                }
                cur = prev[cpos];
                steps++;
            }
        }
        if (best_len >= 3u) {
            mora_emit_fixed_match(&bw, best_len, best_dist);
            size_t end = (pos + best_len < len) ? (pos + best_len) : len;
            for (size_t p = pos + 1u; p < end; p++) {
                if (p + 3u <= len) {
                    size_t h = ((((size_t)data[p] << 10) ^ ((size_t)data[p + 1u] << 5) ^ (size_t)data[p + 2u])) & (HASH_SIZE - 1u);
                    prev[p] = head[h];
                    head[h] = (int32_t)p;
                }
            }
            pos += best_len;
        } else {
            mora_emit_fixed_lit(&bw, (uint32_t)data[pos]);
            pos++;
        }
    }
    mora_emit_fixed_lit(&bw, 256u);
    free(head);
    free(prev);
    mora_bw_finish(&bw);

    MoraByteVec stored = mora_deflate_stored(data, len);
    if (stored.len < bw.bv.len) {
        free(bw.bv.data);
        return stored;
    }
    free(stored.data);
    return bw.bv;
}

typedef struct {
    const uint8_t *data;
    size_t len;
    size_t byte_pos;
    uint64_t bit_buf;
    uint32_t bit_cnt;
} MoraBitR;

static void mora_arch_fail(const char *kind, const char *msg) {
    fprintf(stderr, "mora native %s error: %s\n", kind, msg);
    exit(1);
}

static uint32_t mora_br_read(MoraBitR *br, uint32_t n) {
    if (n == 0u) return 0u;
    while (br->bit_cnt < n) {
        if (br->byte_pos >= br->len) mora_arch_fail("deflate", "data terpotong");
        br->bit_buf |= ((uint64_t)br->data[br->byte_pos++]) << br->bit_cnt;
        br->bit_cnt += 8u;
    }
    uint32_t v = (uint32_t)(br->bit_buf & ((1ULL << n) - 1ULL));
    br->bit_buf >>= n;
    br->bit_cnt -= n;
    return v;
}

static void mora_br_align(MoraBitR *br) {
    uint32_t drop = br->bit_cnt % 8u;
    br->bit_buf >>= drop;
    br->bit_cnt -= drop;
    size_t whole = (size_t)(br->bit_cnt / 8u);
    br->byte_pos -= whole;
    br->bit_buf = 0u;
    br->bit_cnt = 0u;
}

static uint16_t mora_br_u16le(MoraBitR *br) {
    if (br->byte_pos + 2u > br->len) mora_arch_fail("deflate", "stored block terpotong");
    uint16_t v = (uint16_t)br->data[br->byte_pos] | ((uint16_t)br->data[br->byte_pos + 1u] << 8);
    br->byte_pos += 2u;
    return v;
}

typedef struct {
    uint16_t counts[16];
    uint16_t syms[320];
} MoraHuffTbl;

static void mora_huff_build(MoraHuffTbl *t, const uint8_t *lens, size_t n) {
    memset(t->counts, 0, sizeof(t->counts));
    for (size_t i = 0u; i < n; i++) {
        if (lens[i] > 15u) mora_arch_fail("deflate", "panjang kode Huffman > 15");
        if (lens[i] > 0u) t->counts[lens[i]]++;
    }
    uint16_t offs[16];
    uint16_t total = 0u;
    for (int b = 1; b <= 15; b++) { offs[b] = total; total += t->counts[b]; }
    for (size_t i = 0u; i < n; i++) {
        if (lens[i] > 0u) t->syms[offs[lens[i]]++] = (uint16_t)i;
    }
}

static uint16_t mora_huff_decode(const MoraHuffTbl *t, MoraBitR *br) {
    int32_t code = 0, first = 0, idx = 0;
    for (int len = 1; len <= 15; len++) {
        code |= (int32_t)mora_br_read(br, 1u);
        int32_t cnt = (int32_t)t->counts[len];
        if (code - cnt < first) return t->syms[idx + (code - first)];
        idx += cnt;
        first += cnt;
        first <<= 1;
        code <<= 1;
    }
    mora_arch_fail("deflate", "kode Huffman tidak valid");
    return 0u;
}

static MoraByteVec mora_deflate_decompress_raw(const uint8_t *data, size_t len) {
    MoraBitR br = { data, len, 0u, 0u, 0u };
    MoraByteVec out = {0};
    for (;;) {
        uint32_t bfinal = mora_br_read(&br, 1u);
        uint32_t btype = mora_br_read(&br, 2u);
        if (btype == 0u) {
            mora_br_align(&br);
            uint16_t blen = mora_br_u16le(&br);
            uint16_t nlen = mora_br_u16le(&br);
            if (blen != (uint16_t)(~nlen)) mora_arch_fail("deflate", "LEN/NLEN tidak cocok");
            if (br.byte_pos + (size_t)blen > br.len) mora_arch_fail("deflate", "stored block keluar batas");
            mora_bv_push_bytes(&out, br.data + br.byte_pos, (size_t)blen);
            br.byte_pos += (size_t)blen;
        } else if (btype == 1u || btype == 2u) {
            MoraHuffTbl lit_t, dist_t;
            if (btype == 1u) {
                uint8_t ll[288], dl[32];
                for (size_t i = 0u; i <= 143u; i++) ll[i] = 8u;
                for (size_t i = 144u; i <= 255u; i++) ll[i] = 9u;
                for (size_t i = 256u; i <= 279u; i++) ll[i] = 7u;
                for (size_t i = 280u; i <= 287u; i++) ll[i] = 8u;
                memset(dl, 5, 32u);
                mora_huff_build(&lit_t, ll, 288u);
                mora_huff_build(&dist_t, dl, 32u);
            } else {
                static const size_t CL_ORD[19] = {16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15};
                size_t hlit = (size_t)mora_br_read(&br, 5u) + 257u;
                size_t hdist = (size_t)mora_br_read(&br, 5u) + 1u;
                size_t hclen = (size_t)mora_br_read(&br, 4u) + 4u;
                uint8_t cl[19] = {0};
                for (size_t i = 0u; i < hclen; i++) cl[CL_ORD[i]] = (uint8_t)mora_br_read(&br, 3u);
                MoraHuffTbl cl_t;
                mora_huff_build(&cl_t, cl, 19u);
                size_t total = hlit + hdist;
                if (total > 320u) mora_arch_fail("deflate", "tabel dinamis terlalu besar");
                uint8_t lens[320];
                size_t li = 0u;
                while (li < total) {
                    uint16_t sym = mora_huff_decode(&cl_t, &br);
                    if (sym <= 15u) {
                        lens[li++] = (uint8_t)sym;
                    } else if (sym == 16u) {
                        if (li == 0u) mora_arch_fail("deflate", "RLE 16 invalid");
                        uint8_t prev_l = lens[li - 1u];
                        size_t rep = (size_t)mora_br_read(&br, 2u) + 3u;
                        for (size_t r = 0u; r < rep && li < total; r++) lens[li++] = prev_l;
                    } else if (sym == 17u) {
                        size_t rep = (size_t)mora_br_read(&br, 3u) + 3u;
                        for (size_t r = 0u; r < rep && li < total; r++) lens[li++] = 0u;
                    } else if (sym == 18u) {
                        size_t rep = (size_t)mora_br_read(&br, 7u) + 11u;
                        for (size_t r = 0u; r < rep && li < total; r++) lens[li++] = 0u;
                    } else {
                        mora_arch_fail("deflate", "kode panjang dinamis tidak valid");
                    }
                }
                mora_huff_build(&lit_t, lens, hlit);
                mora_huff_build(&dist_t, lens + hlit, hdist);
            }
            for (;;) {
                uint16_t sym = mora_huff_decode(&lit_t, &br);
                if (sym < 256u) {
                    mora_bv_push(&out, (uint8_t)sym);
                } else if (sym == 256u) {
                    break;
                } else {
                    size_t lidx = (size_t)sym - 257u;
                    if (lidx >= 29u) mora_arch_fail("deflate", "kode panjang LZ77 invalid");
                    size_t mlen = (size_t)MORA_DEF_LEN_BASE[lidx] + (size_t)mora_br_read(&br, MORA_DEF_LEN_EXTRA[lidx]);
                    uint16_t dsym = mora_huff_decode(&dist_t, &br);
                    if (dsym >= 30u) mora_arch_fail("deflate", "kode jarak LZ77 invalid");
                    size_t dist = (size_t)MORA_DEF_DIST_BASE[dsym] + (size_t)mora_br_read(&br, MORA_DEF_DIST_EXTRA[dsym]);
                    if (dist == 0u || dist > out.len) mora_arch_fail("deflate", "jarak LZ77 keluar batas");
                    for (size_t k = 0u; k < mlen; k++) {
                        uint8_t b = out.data[out.len - dist];
                        mora_bv_push(&out, b);
                    }
                }
            }
        } else {
            mora_arch_fail("deflate", "BTYPE=3 tidak valid");
        }
        if (bfinal == 1u) break;
    }
    return out;
}

static MoraBytes mora_gzip_compress(MoraBytes data) {
    const uint8_t *ptr = (data.buf && data.len > 0u) ? (data.buf->data + data.off) : NULL;
    MoraByteVec def = mora_deflate_compress_raw(ptr, data.len);
    MoraByteVec gz = {0};
    const uint8_t hdr[10] = { 0x1Fu, 0x8Bu, 0x08u, 0x00u, 0u, 0u, 0u, 0u, 0x00u, 0xFFu };
    mora_bv_push_bytes(&gz, hdr, 10u);
    mora_bv_push_bytes(&gz, def.data, def.len);
    free(def.data);
    mora_bv_push_u32le(&gz, mora_crc32_raw(ptr ? ptr : (const uint8_t *)"", data.len));
    mora_bv_push_u32le(&gz, (uint32_t)data.len);
    MoraBytes res = mora_bytes_from_raw(gz.data, gz.len);
    free(gz.data);
    return res;
}

static MoraBytes mora_gzip_decompress(MoraBytes data) {
    const uint8_t *ptr = (data.buf && data.len > 0u) ? (data.buf->data + data.off) : NULL;
    if (!ptr || data.len < 18u) mora_arch_fail("gzip", "data terlalu pendek");
    if (ptr[0] != 0x1Fu || ptr[1] != 0x8Bu || ptr[2] != 0x08u) mora_arch_fail("gzip", "header gzip tidak valid");
    uint8_t flg = ptr[3];
    size_t pos = 10u;
    if (flg & 0x04u) {
        if (pos + 2u > data.len) mora_arch_fail("gzip", "FEXTRA terpotong");
        size_t xlen = (size_t)ptr[pos] | ((size_t)ptr[pos + 1u] << 8);
        pos += 2u + xlen;
    }
    if (flg & 0x08u) { while (pos < data.len && ptr[pos] != 0u) pos++; pos++; }
    if (flg & 0x10u) { while (pos < data.len && ptr[pos] != 0u) pos++; pos++; }
    if (flg & 0x02u) pos += 2u;
    if (pos + 8u > data.len) mora_arch_fail("gzip", "header atau trailer terpotong");

    MoraByteVec out = mora_deflate_decompress_raw(ptr + pos, data.len - pos - 8u);
    const uint8_t *tr = ptr + data.len - 8u;
    uint32_t exp_crc = (uint32_t)tr[0] | ((uint32_t)tr[1] << 8) | ((uint32_t)tr[2] << 16) | ((uint32_t)tr[3] << 24);
    uint32_t exp_len = (uint32_t)tr[4] | ((uint32_t)tr[5] << 8) | ((uint32_t)tr[6] << 16) | ((uint32_t)tr[7] << 24);
    if (mora_crc32_raw(out.data ? out.data : (const uint8_t *)"", out.len) != exp_crc || (uint32_t)out.len != exp_len) {
        free(out.data);
        mora_arch_fail("gzip", "CRC32 atau ISIZE tidak cocok");
    }
    MoraBytes res = mora_bytes_from_raw(out.data, out.len);
    free(out.data);
    return res;
}

static uint16_t mora_zip_rd16(const uint8_t *p) { return (uint16_t)p[0] | ((uint16_t)p[1] << 8); }
static uint32_t mora_zip_rd32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static void mora_zip_validate_name(const char *name, size_t nlen) {
    if (nlen > 0u && (name[0] == '/' || name[0] == '\\')) mora_arch_fail("zip", "path absolut ditolak");
    for (size_t i = 0u; i < nlen; i++) {
        if (name[i] == '.' && i + 1u < nlen && name[i + 1u] == '.' &&
            (i == 0u || name[i - 1u] == '/' || name[i - 1u] == '\\') &&
            (i + 2u == nlen || name[i + 2u] == '/' || name[i + 2u] == '\\')) {
            mora_arch_fail("zip", "path traversal ditolak");
        }
    }
}

typedef struct {
    const char *name;
    size_t name_len;
    uint16_t method;
    uint32_t crc;
    uint32_t comp_size;
    uint32_t uncomp_size;
    uint32_t local_off;
} MoraZipCdRec;

static MoraBytes mora_zip_create(MoraMap entries) {
    size_t count = entries.buf ? entries.buf->len : 0u;
    MoraByteVec out = {0};
    MoraZipCdRec *recs = count ? (MoraZipCdRec *)calloc(count, sizeof(MoraZipCdRec)) : NULL;

    for (size_t i = 0u; i < count; i++) {
        const char *name = ((const char **)entries.buf->keys)[i];
        MoraBytes val = ((const MoraBytes *)entries.buf->vals)[i];
        size_t nlen = name ? strlen(name) : 0u;
        const uint8_t *vptr = (val.buf && val.len > 0u) ? (val.buf->data + val.off) : NULL;
        uint32_t crc = mora_crc32_raw(vptr ? vptr : (const uint8_t *)"", val.len);
        MoraByteVec def = mora_deflate_compress_raw(vptr, val.len);
        bool use_def = (def.len < val.len);
        uint16_t method = use_def ? 8u : 0u;
        const uint8_t *comp = use_def ? def.data : vptr;
        uint32_t comp_sz = (uint32_t)(use_def ? def.len : val.len);
        uint32_t local_off = (uint32_t)out.len;

        mora_bv_push_u32le(&out, 0x04034B50u);
        mora_bv_push_u16le(&out, 20u);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, method);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, 0x5421u);
        mora_bv_push_u32le(&out, crc);
        mora_bv_push_u32le(&out, comp_sz);
        mora_bv_push_u32le(&out, (uint32_t)val.len);
        mora_bv_push_u16le(&out, (uint16_t)nlen);
        mora_bv_push_u16le(&out, 0u);
        if (nlen > 0u) mora_bv_push_bytes(&out, (const uint8_t *)name, nlen);
        if (comp_sz > 0u && comp) mora_bv_push_bytes(&out, comp, comp_sz);
        free(def.data);

        recs[i].name = name ? name : "";
        recs[i].name_len = nlen;
        recs[i].method = method;
        recs[i].crc = crc;
        recs[i].comp_size = comp_sz;
        recs[i].uncomp_size = (uint32_t)val.len;
        recs[i].local_off = local_off;
    }

    uint32_t cd_off = (uint32_t)out.len;
    for (size_t i = 0u; i < count; i++) {
        mora_bv_push_u32le(&out, 0x02014B50u);
        mora_bv_push_u16le(&out, 20u);
        mora_bv_push_u16le(&out, 20u);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, recs[i].method);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, 0x5421u);
        mora_bv_push_u32le(&out, recs[i].crc);
        mora_bv_push_u32le(&out, recs[i].comp_size);
        mora_bv_push_u32le(&out, recs[i].uncomp_size);
        mora_bv_push_u16le(&out, (uint16_t)recs[i].name_len);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u16le(&out, 0u);
        mora_bv_push_u32le(&out, 0u);
        mora_bv_push_u32le(&out, recs[i].local_off);
        if (recs[i].name_len > 0u) mora_bv_push_bytes(&out, (const uint8_t *)recs[i].name, recs[i].name_len);
    }
    uint32_t cd_sz = (uint32_t)out.len - cd_off;
    mora_bv_push_u32le(&out, 0x06054B50u);
    mora_bv_push_u16le(&out, 0u);
    mora_bv_push_u16le(&out, 0u);
    mora_bv_push_u16le(&out, (uint16_t)count);
    mora_bv_push_u16le(&out, (uint16_t)count);
    mora_bv_push_u32le(&out, cd_sz);
    mora_bv_push_u32le(&out, cd_off);
    mora_bv_push_u16le(&out, 0u);
    free(recs);

    MoraBytes res = mora_bytes_from_raw(out.data, out.len);
    free(out.data);
    return res;
}

static size_t mora_zip_find_eocd(const uint8_t *p, size_t len) {
    if (!p || len < 22u) mora_arch_fail("zip", "arsip terlalu pendek");
    size_t min_off = (len > 22u + 65535u) ? (len - 22u - 65535u) : 0u;
    for (size_t i = len - 22u + 1u; i > min_off; i--) {
        size_t idx = i - 1u;
        if (mora_zip_rd32(p + idx) == 0x06054B50u) return idx;
    }
    mora_arch_fail("zip", "EOCD tidak ditemukan");
    return 0u;
}

static MoraList mora_zip_list(MoraArena *a, MoraBytes archive) {
    const uint8_t *p = (archive.buf && archive.len > 0u) ? (archive.buf->data + archive.off) : NULL;
    size_t eocd = mora_zip_find_eocd(p, archive.len);
    uint16_t total = mora_zip_rd16(p + eocd + 10u);
    uint32_t cd_sz = mora_zip_rd32(p + eocd + 12u);
    uint32_t cd_off = mora_zip_rd32(p + eocd + 16u);
    if ((size_t)cd_off + (size_t)cd_sz > archive.len) mora_arch_fail("zip", "CD keluar batas");

    MoraList out = mora_list_new(sizeof(const char *), (size_t)total);
    const char **arr = (const char **)out.buf->data;
    size_t pos = (size_t)cd_off;
    for (uint16_t i = 0u; i < total; i++) {
        if (pos + 46u > archive.len || mora_zip_rd32(p + pos) != 0x02014B50u) mora_arch_fail("zip", "CD header invalid");
        size_t nlen = (size_t)mora_zip_rd16(p + pos + 28u);
        size_t xlen = (size_t)mora_zip_rd16(p + pos + 30u);
        size_t clen = (size_t)mora_zip_rd16(p + pos + 32u);
        if (pos + 46u + nlen + xlen + clen > archive.len) mora_arch_fail("zip", "CD entry terpotong");
        mora_zip_validate_name((const char *)(p + pos + 46u), nlen);
        char *nm = (char *)mora_arena_alloc(a, nlen + 1u);
        if (nlen > 0u) memcpy(nm, p + pos + 46u, nlen);
        nm[nlen] = '\0';
        arr[i] = nm;
        pos += 46u + nlen + xlen + clen;
    }
    return out;
}

static MoraMap mora_zip_extract(MoraArena *a, MoraBytes archive) {
    const uint8_t *p = (archive.buf && archive.len > 0u) ? (archive.buf->data + archive.off) : NULL;
    size_t eocd = mora_zip_find_eocd(p, archive.len);
    uint16_t total = mora_zip_rd16(p + eocd + 10u);
    uint32_t cd_sz = mora_zip_rd32(p + eocd + 12u);
    uint32_t cd_off = mora_zip_rd32(p + eocd + 16u);
    if ((size_t)cd_off + (size_t)cd_sz > archive.len) mora_arch_fail("zip", "CD keluar batas");

    MoraMap out = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(MoraBytes));
    size_t pos = (size_t)cd_off;
    for (uint16_t i = 0u; i < total; i++) {
        if (pos + 46u > archive.len || mora_zip_rd32(p + pos) != 0x02014B50u) mora_arch_fail("zip", "CD header invalid");
        uint16_t method = mora_zip_rd16(p + pos + 10u);
        uint32_t crc = mora_zip_rd32(p + pos + 16u);
        size_t comp_sz = (size_t)mora_zip_rd32(p + pos + 20u);
        size_t uncomp_sz = (size_t)mora_zip_rd32(p + pos + 24u);
        size_t nlen = (size_t)mora_zip_rd16(p + pos + 28u);
        size_t xlen = (size_t)mora_zip_rd16(p + pos + 30u);
        size_t clen = (size_t)mora_zip_rd16(p + pos + 32u);
        size_t lo = (size_t)mora_zip_rd32(p + pos + 42u);
        if (pos + 46u + nlen + xlen + clen > archive.len) mora_arch_fail("zip", "CD entry terpotong");
        mora_zip_validate_name((const char *)(p + pos + 46u), nlen);
        char *nm = (char *)mora_arena_alloc(a, nlen + 1u);
        if (nlen > 0u) memcpy(nm, p + pos + 46u, nlen);
        nm[nlen] = '\0';

        if (lo + 30u > archive.len || mora_zip_rd32(p + lo) != 0x04034B50u) mora_arch_fail("zip", "LFH invalid");
        size_t lnlen = (size_t)mora_zip_rd16(p + lo + 26u);
        size_t lxlen = (size_t)mora_zip_rd16(p + lo + 28u);
        size_t doff = lo + 30u + lnlen + lxlen;
        if (doff + comp_sz > archive.len) mora_arch_fail("zip", "payload terpotong");

        MoraBytes val;
        if (method == 0u) {
            if (comp_sz != uncomp_sz || mora_crc32_raw(p + doff, comp_sz) != crc) mora_arch_fail("zip", "CRC32 tidak cocok");
            val = mora_bytes_from_raw(p + doff, comp_sz);
        } else if (method == 8u) {
            MoraByteVec raw = mora_deflate_decompress_raw(p + doff, comp_sz);
            if (raw.len != uncomp_sz || mora_crc32_raw(raw.data ? raw.data : (const uint8_t *)"", raw.len) != crc) {
                free(raw.data);
                mora_arch_fail("zip", "CRC32 tidak cocok");
            }
            val = mora_bytes_from_raw(raw.data, raw.len);
            free(raw.data);
        } else {
            mora_arch_fail("zip", "metode kompresi tidak didukung");
        }
        mora_map_set_raw(&out, MORA_KEY_STR, sizeof(const char *), sizeof(MoraBytes), &nm, &val, NULL);
        pos += 46u + nlen + xlen + clen;
    }
    return out;
}

/* ==== sys.hardware(), safetensors.*, tok.* ==== */
static void mora_sys_map_set_arena(MoraArena *a, MoraMap *m, const char *k, const char *v) {
    size_t vl = strlen(v);
    char *vc = (char *)mora_arena_alloc(a, vl + 1u);
    memcpy(vc, v, vl + 1u);
    const char *kp = k, *vp = vc;
    mora_map_set_raw(m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &kp, &vp, NULL);
}

static bool mora_sys_file_exists(const char *p) {
    FILE *f = fopen(p, "rb");
    if (f) { fclose(f); return true; }
    return false;
}

static MoraMap mora_sys_hardware(MoraArena *a) {
    MoraMap m = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
#if defined(_WIN32)
    mora_sys_map_set_arena(a, &m, "os", "windows");
#elif defined(__APPLE__)
    mora_sys_map_set_arena(a, &m, "os", "macos");
#else
    mora_sys_map_set_arena(a, &m, "os", "linux");
#endif
#if defined(__aarch64__) || defined(_M_ARM64)
    mora_sys_map_set_arena(a, &m, "arch", "aarch64");
#else
    mora_sys_map_set_arena(a, &m, "arch", "x86_64");
#endif
    long cores = 1;
#if defined(_WIN32)
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    if (si.dwNumberOfProcessors > 0) cores = (long)si.dwNumberOfProcessors;
#else
    long sc = sysconf(_SC_NPROCESSORS_ONLN);
    if (sc > 0) cores = sc;
#endif
    char cbuf[32];
    snprintf(cbuf, sizeof(cbuf), "%ld", cores);
    mora_sys_map_set_arena(a, &m, "cpu_cores", cbuf);

    unsigned long long ram_mb = 0ULL;
#if defined(__linux__)
    FILE *mf = fopen("/proc/meminfo", "r");
    if (mf) {
        char line[256];
        while (fgets(line, sizeof(line), mf)) {
            unsigned long long kb = 0ULL;
            if (sscanf(line, "MemTotal: %llu kB", &kb) == 1) {
                ram_mb = kb / 1024ULL;
                break;
            }
        }
        fclose(mf);
    }
#endif
    char rbuf[32];
    snprintf(rbuf, sizeof(rbuf), "%llu", ram_mb);
    mora_sys_map_set_arena(a, &m, "ram_mb", rbuf);

    bool has_vk = mora_sys_file_exists("/usr/lib/x86_64-linux-gnu/libvulkan.so.1") ||
                  mora_sys_file_exists("/usr/lib/aarch64-linux-gnu/libvulkan.so.1") ||
                  mora_sys_file_exists("/usr/lib/libvulkan.so.1") ||
                  mora_sys_file_exists("/usr/lib64/libvulkan.so.1");
    bool has_cuda = mora_sys_file_exists("/dev/nvidiactl") ||
                    mora_sys_file_exists("/usr/lib/x86_64-linux-gnu/libcuda.so.1") ||
                    mora_sys_file_exists("/usr/lib64/libcuda.so.1");
#if defined(__APPLE__)
    bool has_metal = true;
#else
    bool has_metal = false;
#endif
    mora_sys_map_set_arena(a, &m, "vulkan", has_vk ? "true" : "false");
    mora_sys_map_set_arena(a, &m, "cuda", has_cuda ? "true" : "false");
    mora_sys_map_set_arena(a, &m, "metal", has_metal ? "true" : "false");
    return m;
}

static uint64_t mora_st_read_le64(const uint8_t b[8]) {
    uint64_t v = 0ULL;
    for (int i = 7; i >= 0; i--) v = (v << 8) | (uint64_t)b[i];
    return v;
}

static void mora_st_write_le64(uint8_t b[8], uint64_t v) {
    for (size_t i = 0u; i < 8u; i++) {
        b[i] = (uint8_t)(v & 0xffu);
        v >>= 8;
    }
}

static const char *mora_safetensors_read_header(MoraArena *a, const char *path) {
    const char *p = path ? path : "";
    FILE *f = fopen(p, "rb");
    if (!f) { fprintf(stderr, "error[E0401]: gagal membuka safetensors '%s'\n", p); exit(1); }
    uint8_t lb[8];
    if (fread(lb, 1u, 8u, f) != 8u) { fclose(f); fprintf(stderr, "error[E0401]: header safetensors terpotong\n"); exit(1); }
    uint64_t hlen = mora_st_read_le64(lb);
    if (hlen == 0ULL || hlen > 100000000ULL) { fclose(f); fprintf(stderr, "error[E0401]: ukuran header safetensors tidak valid\n"); exit(1); }
    char *buf = (char *)mora_arena_alloc(a, (size_t)hlen + 1u);
    if (fread(buf, 1u, (size_t)hlen, f) != (size_t)hlen) { fclose(f); fprintf(stderr, "error[E0401]: gagal membaca header safetensors\n"); exit(1); }
    buf[hlen] = '\0';
    fclose(f);
    return buf;
}

static MoraBytes mora_safetensors_load_bytes(const char *path, const char *name) {
    const char *p = path ? path : "";
    const char *tname = name ? name : "";
    FILE *f = fopen(p, "rb");
    if (!f) { fprintf(stderr, "error[E0401]: gagal membuka safetensors '%s'\n", p); exit(1); }
    uint8_t lb[8];
    if (fread(lb, 1u, 8u, f) != 8u) { fclose(f); fprintf(stderr, "error[E0401]: header safetensors terpotong\n"); exit(1); }
    uint64_t hlen = mora_st_read_le64(lb);
    if (hlen == 0ULL || hlen > 100000000ULL) { fclose(f); fprintf(stderr, "error[E0401]: ukuran header safetensors tidak valid\n"); exit(1); }
    char *hdr = (char *)malloc((size_t)hlen + 1u);
    if (!hdr || fread(hdr, 1u, (size_t)hlen, f) != (size_t)hlen) { free(hdr); fclose(f); fprintf(stderr, "error[E0401]: gagal membaca header safetensors\n"); exit(1); }
    hdr[hlen] = '\0';

    size_t nlen = strlen(tname);
    char *needle = (char *)malloc(nlen + 4u);
    snprintf(needle, nlen + 4u, "\"%s\"", tname);
    const char *found = strstr(hdr, needle);
    free(needle);
    if (!found) { free(hdr); fclose(f); fprintf(stderr, "error[E0401]: tensor '%s' tidak ditemukan di '%s'\n", tname, p); exit(1); }
    const char *doff = strstr(found, "\"data_offsets\"");
    if (!doff) { free(hdr); fclose(f); fprintf(stderr, "error[E0401]: data_offsets '%s' tidak ditemukan\n", tname); exit(1); }
    const char *lbk = strchr(doff, '[');
    unsigned long long s_off = 0ULL, e_off = 0ULL;
    if (!lbk || sscanf(lbk, "[%llu , %llu]", &s_off, &e_off) != 2 || e_off < s_off) {
        free(hdr); fclose(f); fprintf(stderr, "error[E0401]: format data_offsets '%s' tidak valid\n", tname); exit(1);
    }
    free(hdr);

    size_t blen = (size_t)(e_off - s_off);
    if (fseek(f, (long)(8ULL + hlen + s_off), SEEK_SET) != 0) {
        fclose(f); fprintf(stderr, "error[E0401]: gagal seek safetensors '%s'\n", p); exit(1);
    }
    uint8_t *data = blen > 0u ? (uint8_t *)malloc(blen) : NULL;
    if (blen > 0u && (!data || fread(data, 1u, blen, f) != blen)) {
        free(data); fclose(f); fprintf(stderr, "error[E0401]: gagal membaca tensor '%s'\n", tname); exit(1);
    }
    fclose(f);
    MoraBytes out = mora_bytes_from_raw(data, blen);
    free(data);
    return out;
}

static bool mora_prod_map_find_val(MoraMap m, const char *key, size_t val_size, void *out_val) {
    if (!m.buf || !key) return false;
    for (size_t i = 0u; i < m.buf->len; i++) {
        const char *k = *(const char **)(m.buf->keys + i * m.buf->key_size);
        if (k && strcmp(k, key) == 0) {
            memcpy(out_val, m.buf->vals + i * val_size, val_size);
            return true;
        }
    }
    return false;
}

static void mora_safetensors_save(const char *path, MoraMap dtypes, MoraMap shapes, MoraMap tensors) {
    const char *p = path ? path : "";
    MoraStrBuf hdr;
    mora_sb_init(&hdr);
    mora_sb_push_str(&hdr, "{");
    uint64_t offset = 0ULL;
    if (tensors.buf) {
        for (size_t i = 0u; i < tensors.buf->len; i++) {
            const char *name = *(const char **)(tensors.buf->keys + i * tensors.buf->key_size);
            MoraBytes tb = *(const MoraBytes *)(tensors.buf->vals + i * tensors.buf->val_size);
            const char *dt = "F32";
            if (!mora_prod_map_find_val(dtypes, name, sizeof(const char *), &dt)) {
                free(hdr.buf);
                fprintf(stderr, "error[E0401]: dtype tensor '%s' tidak ditemukan\n", name);
                exit(1);
            }
            MoraList sh = {NULL};
            if (!mora_prod_map_find_val(shapes, name, sizeof(MoraList), &sh)) {
                free(hdr.buf);
                fprintf(stderr, "error[E0401]: shape tensor '%s' tidak ditemukan\n", name);
                exit(1);
            }
            if (i > 0u) mora_sb_push_str(&hdr, ",");
            mora_sb_push_str(&hdr, "\"");
            mora_sb_push_str(&hdr, name);
            mora_sb_push_str(&hdr, "\":{\"dtype\":\"");
            mora_sb_push_str(&hdr, dt);
            mora_sb_push_str(&hdr, "\",\"shape\":[");
            size_t slen = sh.buf ? sh.buf->len : 0u;
            const int64_t *sdims = sh.buf ? (const int64_t *)sh.buf->data : NULL;
            for (size_t j = 0u; j < slen; j++) {
                char db[32];
                snprintf(db, sizeof(db), "%s%lld", j > 0u ? "," : "", (long long)sdims[j]);
                mora_sb_push_str(&hdr, db);
            }
            uint64_t end = offset + (uint64_t)tb.len;
            char ob[96];
            snprintf(ob, sizeof(ob), "],\"data_offsets\":[%llu,%llu]}", (unsigned long long)offset, (unsigned long long)end);
            mora_sb_push_str(&hdr, ob);
            offset = end;
        }
    }
    mora_sb_push_str(&hdr, "}");
    FILE *f = fopen(p, "wb");
    if (!f) { free(hdr.buf); fprintf(stderr, "error[E0401]: gagal membuat safetensors '%s'\n", p); exit(1); }
    uint8_t lb[8];
    mora_st_write_le64(lb, (uint64_t)hdr.len);
    (void)fwrite(lb, 1u, 8u, f);
    if (hdr.len > 0u && hdr.buf) (void)fwrite(hdr.buf, 1u, hdr.len, f);
    free(hdr.buf);
    if (tensors.buf) {
        for (size_t i = 0u; i < tensors.buf->len; i++) {
            MoraBytes tb = *(const MoraBytes *)(tensors.buf->vals + i * tensors.buf->val_size);
            if (tb.len > 0u && tb.buf && tb.buf->data) {
                (void)fwrite(tb.buf->data + tb.off, 1u, tb.len, f);
            }
        }
    }
    fclose(f);
}

static size_t mora_utf8_char_len(uint8_t b) {
    if (b < 0x80u) return 1u;
    if ((b & 0xe0u) == 0xc0u) return 2u;
    if ((b & 0xf0u) == 0xe0u) return 3u;
    if ((b & 0xf8u) == 0xf0u) return 4u;
    return 1u;
}

static MoraList mora_tok_encode(const char *text, MoraMap vocab, MoraList merges) {
    MoraList out = mora_list_new(sizeof(int64_t), 0);
    if (!text || text[0] == '\0') return out;
    size_t tlen = strlen(text);
    size_t cap = tlen + 1u;
    char **toks = (char **)malloc(cap * sizeof(char *));
    size_t ntoks = 0u;
    for (size_t pos = 0u; pos < tlen; ) {
        size_t cl = mora_utf8_char_len((uint8_t)text[pos]);
        if (pos + cl > tlen) cl = tlen - pos;
        char *s = (char *)malloc(cl + 1u);
        memcpy(s, text + pos, cl);
        s[cl] = '\0';
        toks[ntoks++] = s;
        pos += cl;
    }

    size_t mlen = merges.buf ? merges.buf->len : 0u;
    const char **m_items = merges.buf ? (const char **)merges.buf->data : NULL;
    while (ntoks >= 2u && mlen > 0u) {
        size_t best_rank = (size_t)-1;
        char *best_a = NULL;
        char *best_b = NULL;
        for (size_t i = 0u; i + 1u < ntoks; i++) {
            size_t al = strlen(toks[i]), bl = strlen(toks[i + 1u]);
            for (size_t r = 0u; r < mlen && r < best_rank; r++) {
                const char *m = m_items[r];
                if (!m) continue;
                const char *sp = strchr(m, ' ');
                if (!sp) continue;
                size_t mal = (size_t)(sp - m);
                size_t mbl = strlen(sp + 1);
                if (mal == al && mbl == bl && memcmp(m, toks[i], al) == 0 && memcmp(sp + 1, toks[i + 1u], bl) == 0) {
                    best_rank = r;
                    best_a = toks[i];
                    best_b = toks[i + 1u];
                    break;
                }
            }
        }
        if (!best_a) break;
        size_t ba_len = strlen(best_a), bb_len = strlen(best_b);
        char *pa_copy = (char *)malloc(ba_len + 1u);
        char *pb_copy = (char *)malloc(bb_len + 1u);
        memcpy(pa_copy, best_a, ba_len + 1u);
        memcpy(pb_copy, best_b, bb_len + 1u);

        size_t w = 0u;
        for (size_t i = 0u; i < ntoks; ) {
            if (i + 1u < ntoks && strcmp(toks[i], pa_copy) == 0 && strcmp(toks[i + 1u], pb_copy) == 0) {
                char *merged = (char *)malloc(ba_len + bb_len + 1u);
                memcpy(merged, pa_copy, ba_len);
                memcpy(merged + ba_len, pb_copy, bb_len + 1u);
                free(toks[i]);
                free(toks[i + 1u]);
                toks[w++] = merged;
                i += 2u;
            } else {
                toks[w++] = toks[i++];
            }
        }
        free(pa_copy);
        free(pb_copy);
        ntoks = w;
    }

    for (size_t i = 0u; i < ntoks; i++) {
        int64_t id = -1;
        const char *tk = toks[i];
        (void)mora_prod_map_find_val(vocab, tk, sizeof(int64_t), &id);
        mora_list_push_raw(&out, &id, sizeof(int64_t), NULL);
        free(toks[i]);
    }
    free(toks);
    return out;
}

static const char *mora_tok_decode(MoraArena *a, MoraList ids, MoraMap vocab) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    size_t nids = ids.buf ? ids.buf->len : 0u;
    const int64_t *id_items = ids.buf ? (const int64_t *)ids.buf->data : NULL;
    for (size_t i = 0u; i < nids; i++) {
        int64_t target = id_items[i];
        if (vocab.buf) {
            const char **ks = (const char **)vocab.buf->keys;
            const int64_t *vs = (const int64_t *)vocab.buf->vals;
            for (size_t j = 0u; j < vocab.buf->len; j++) {
                if (vs[j] == target && ks[j]) {
                    mora_sb_push_str(&sb, ks[j]);
                    break;
                }
            }
        }
    }
    return mora_sb_finish(a, &sb);
}
