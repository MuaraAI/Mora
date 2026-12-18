
static MoraArena g_mora_sys_arena_global = {NULL, 0, 0, 0, true, MORA_RT_MUTEX_INIT};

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

typedef struct MoraBytesBuf {
    size_t len;
    size_t cap;
    bool shared;
    uint8_t *data;
    struct MoraBytesBuf *alloc_next;
} MoraBytesBuf;

typedef struct {
    MoraBytesBuf *buf;
    size_t off;
    size_t len;
} MoraBytes;

static MoraListBuf *g_mora_all_lists_global = NULL;
static MoraMapBuf *g_mora_all_maps_global = NULL;
static MoraBytesBuf *g_mora_all_bytes_global = NULL;
static MoraRtMutex g_mora_sys_alloc_lock = MORA_RT_MUTEX_INIT;

/* Per-request allocation scope for synchronous HTTP dispatch. While a scope is
   active on this thread, the sys arena and the list/map/bytes registries point
   at the scope instead of the process-wide globals, so a finished request can
   release its allocations even while SSE producer/writer threads keep using
   the globals. Outside a dispatch the macros below resolve to the globals. */
typedef struct MoraReqScope {
    MoraArena arena;
    MoraListBuf *lists;
    MoraMapBuf *maps;
    MoraBytesBuf *bytes;
    struct MoraReqScope *next_deferred;
    bool exported;
    long refs; /* export scopes only: the export itself plus its live threads */
} MoraReqScope;

static _Thread_local MoraReqScope *g_mora_req_scope = NULL;

static MoraArena *mora_sys_arena_ref(void) {
    return g_mora_req_scope ? &g_mora_req_scope->arena : &g_mora_sys_arena_global;
}

static MoraListBuf **mora_all_lists_ref(void) {
    return g_mora_req_scope ? &g_mora_req_scope->lists : &g_mora_all_lists_global;
}

static MoraMapBuf **mora_all_maps_ref(void) {
    return g_mora_req_scope ? &g_mora_req_scope->maps : &g_mora_all_maps_global;
}

static MoraBytesBuf **mora_all_bytes_ref(void) {
    return g_mora_req_scope ? &g_mora_req_scope->bytes : &g_mora_all_bytes_global;
}

#define g_mora_sys_arena (*mora_sys_arena_ref())
#define g_mora_all_lists (*mora_all_lists_ref())
#define g_mora_all_maps (*mora_all_maps_ref())
#define g_mora_all_bytes (*mora_all_bytes_ref())

static MoraRtMutex g_mora_spawn_active_lock = MORA_RT_MUTEX_INIT;
static long g_mora_spawn_active = 0;

static long mora_spawn_active_count(void) {
    mora_rt_mutex_lock(&g_mora_spawn_active_lock);
    long n = g_mora_spawn_active;
    mora_rt_mutex_unlock(&g_mora_spawn_active_lock);
    return n;
}

static void mora_spawn_active_inc(void) {
    mora_rt_mutex_lock(&g_mora_spawn_active_lock);
    g_mora_spawn_active++;
    mora_rt_mutex_unlock(&g_mora_spawn_active_lock);
}

static void mora_spawn_active_dec(void) {
    mora_rt_mutex_lock(&g_mora_spawn_active_lock);
    g_mora_spawn_active--;
    mora_rt_mutex_unlock(&g_mora_spawn_active_lock);
}

static MoraReqScope *mora_req_scope_new(void) {
    MoraReqScope *scope = (MoraReqScope *)calloc(1, sizeof(*scope));
    if (!scope) { fprintf(stderr, "mora native OOM (request scope)\n"); exit(1); }
    scope->arena.use_lock = true;
#if defined(_WIN32)
    InitializeSRWLock(&scope->arena.lock);
#else
    pthread_mutex_init(&scope->arena.lock, NULL);
#endif
    return scope;
}

static void mora_req_scope_free(MoraReqScope *scope) {
    MoraListBuf *cur = scope->lists;
    while (cur) {
        MoraListBuf *nxt = cur->alloc_next;
        free(cur->data);
        free(cur);
        cur = nxt;
    }
    MoraMapBuf *mcur = scope->maps;
    while (mcur) {
        MoraMapBuf *mnxt = mcur->alloc_next;
        free(mcur->keys);
        free(mcur->vals);
        free(mcur);
        mcur = mnxt;
    }
    MoraBytesBuf *bcur = scope->bytes;
    while (bcur) {
        MoraBytesBuf *bnxt = bcur->alloc_next;
        free(bcur->data);
        free(bcur);
        bcur = bnxt;
    }
    for (size_t j = 0; j < scope->arena.num_slabs; j++) {
        free(scope->arena.slabs[j].buf);
    }
    free(scope->arena.slabs);
    free(scope);
}

/* Android callbacks are C exports that never exit the process, so without a
   scope every frame and event leaks. Other targets keep the old lifetime:
   a C host may hold pointers Mora passed to it. */
#if defined(__ANDROID__) && !defined(MORA_SCOPED_EXPORTS)
#define MORA_SCOPED_EXPORTS 1
#endif

#ifdef MORA_SCOPED_EXPORTS
static void mora_export_scope_release(MoraReqScope *scope) {
    if (scope && __atomic_sub_fetch(&scope->refs, 1, __ATOMIC_ACQ_REL) == 0) {
        mora_req_scope_free(scope);
    }
}

/* A spawned thread shares the export's scope, so it must keep it alive.
   ponytail: a thread that never ends keeps its own export's scope. */
static MoraReqScope *mora_export_scope_retain(void) {
    MoraReqScope *scope = g_mora_req_scope;
    if (!scope || !scope->exported) return NULL;
    __atomic_add_fetch(&scope->refs, 1, __ATOMIC_RELAXED);
    return scope;
}

static MoraReqScope *mora_export_scope_begin(void) {
    if (g_mora_req_scope) return NULL;
    g_mora_req_scope = mora_req_scope_new();
    g_mora_req_scope->exported = true;
    g_mora_req_scope->refs = 1;
    return g_mora_req_scope;
}

static void mora_export_scope_end(MoraReqScope *scope) {
    if (!scope) return;
    g_mora_req_scope = NULL;
    mora_export_scope_release(scope);
}
#endif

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
    MoraBytesBuf *bcur = g_mora_all_bytes;
    while (bcur) {
        MoraBytesBuf *bnxt = bcur->alloc_next;
        free(bcur->data);
        free(bcur);
        bcur = bnxt;
    }
    g_mora_all_bytes = NULL;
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
    mora_rt_mutex_lock(&g_mora_sys_alloc_lock);
    b->alloc_next = g_mora_all_lists;
    g_mora_all_lists = b;
    mora_rt_mutex_unlock(&g_mora_sys_alloc_lock);
    return b;
}

static MoraList mora_list_new(size_t elem_size, size_t len) {
    MoraList l;
    size_t cap = len > 0 ? len : 0;
    l.buf = mora_list_buf_alloc(elem_size, len, cap);
    return l;
}

static MoraList mora_tensor_split(MoraArena *a, MoraTensor src, int64_t axis, int64_t chunks) {
    if (axis < 0 || (size_t)axis >= src.rank || chunks <= 0 || src.dims[axis] % chunks != 0) {
        fprintf(stderr, "error[E0402]: split axis/chunks tidak valid\n");
        exit(1);
    }
    size_t ax = (size_t)axis;
    size_t ch = (size_t)chunks;
    int64_t part_dim = src.dims[ax] / chunks;
    int64_t part_dims[8] = {0};
    for (size_t d = 0; d < src.rank; d++) part_dims[d] = src.dims[d];
    part_dims[ax] = part_dim;
    size_t outer = 1, inner = 1;
    for (size_t d = 0; d < ax; d++) outer *= (size_t)src.dims[d];
    for (size_t d = ax + 1; d < src.rank; d++) inner *= (size_t)src.dims[d];
    size_t full_stride = (size_t)src.dims[ax] * inner;
    size_t part_chunk = (size_t)part_dim * inner;
    MoraList out = mora_list_new(sizeof(MoraTensor), ch);
    MoraTensor *items = (MoraTensor *)out.buf->data;
    for (size_t c = 0; c < ch; c++) {
        MoraTensor p = mora_tensor_alloc(a, src.rank, part_dims);
        for (size_t o = 0; o < outer; o++) {
            memcpy(p.data + o * part_chunk, src.data + o * full_stride + c * part_chunk, part_chunk * sizeof(float));
        }
        items[c] = p;
    }
    return out;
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

static MoraBytesBuf *mora_bytes_buf_alloc(size_t len, size_t cap) {
    MoraBytesBuf *b = (MoraBytesBuf *)malloc(sizeof(MoraBytesBuf));
    if (!b) { fprintf(stderr, "mora native OOM (bytes buf)\n"); exit(1); }
    b->len = len;
    b->cap = cap;
    b->shared = false;
    b->data = cap > 0 ? (uint8_t *)calloc(cap, 1u) : NULL;
    if (cap > 0 && !b->data) { fprintf(stderr, "mora native OOM (bytes data)\n"); exit(1); }
    mora_rt_mutex_lock(&g_mora_sys_alloc_lock);
    b->alloc_next = g_mora_all_bytes;
    g_mora_all_bytes = b;
    mora_rt_mutex_unlock(&g_mora_sys_alloc_lock);
    return b;
}

static MoraBytes mora_bytes_from_raw(const uint8_t *data, size_t len) {
    MoraBytes out;
    out.buf = mora_bytes_buf_alloc(len, len);
    out.off = 0u;
    out.len = len;
    if (len > 0 && data) {
        memcpy(out.buf->data, data, len);
    }
    return out;
}

static void mora_bytes_ensure_unique(MoraBytes *b) {
    if (!b->buf) {
        b->buf = mora_bytes_buf_alloc(0u, 8u);
        b->off = 0u;
        b->len = 0u;
        return;
    }
    if (!b->buf->shared && b->off == 0u && b->len == b->buf->len) {
        return;
    }
    MoraBytesBuf *old = b->buf;
    size_t cap = b->len > 0u ? b->len : 8u;
    MoraBytesBuf *nb = mora_bytes_buf_alloc(b->len, cap);
    if (b->len > 0u && old->data) {
        memcpy(nb->data, old->data + b->off, b->len);
    }
    b->buf = nb;
    b->off = 0u;
}

static MoraBytes mora_bytes_alloc(int64_t n) {
    if (n < 0) {
        fprintf(stderr, "error[E0401]: ukuran bytes.alloc tidak boleh negatif: %lld\n", (long long)n);
        exit(1);
    }
    size_t len = (size_t)n;
    MoraBytes out;
    out.buf = mora_bytes_buf_alloc(len, len);
    out.off = 0u;
    out.len = len;
    return out;
}

static MoraBytes mora_bytes_from_str(const char *s) {
    const char *ss = s ? s : "";
    size_t n = strlen(ss);
    return mora_bytes_from_raw((const uint8_t *)ss, n);
}

static MoraBytes mora_bytes_from_list(MoraList l) {
    size_t n = l.buf ? l.buf->len : 0u;
    const int64_t *arr = (l.buf && l.buf->data) ? (const int64_t *)l.buf->data : NULL;
    MoraBytes out;
    out.buf = mora_bytes_buf_alloc(n, n);
    out.off = 0u;
    out.len = n;
    for (size_t i = 0; i < n; i++) {
        int64_t v = arr[i];
        if (v < 0 || v > 255) {
            fprintf(stderr, "error[E0401]: elemen bytes.from_list %lld di luar rentang 0..=255\n", (long long)v);
            exit(1);
        }
        out.buf->data[i] = (uint8_t)v;
    }
    return out;
}

static int mora_hex_nibble(unsigned char c) {
    if (c >= '0' && c <= '9') return (int)(c - '0');
    if (c >= 'a' && c <= 'f') return (int)(c - 'a' + 10);
    if (c >= 'A' && c <= 'F') return (int)(c - 'A' + 10);
    return -1;
}

static MoraBytes mora_bytes_from_hex(const char *s) {
    const char *ss = s ? s : "";
    size_t n = strlen(ss);
    if ((n % 2u) != 0u) {
        fprintf(stderr, "error[E0401]: panjang string hex harus genap, ditemukan %zu\n", n);
        exit(1);
    }
    size_t out_len = n / 2u;
    MoraBytes out;
    out.buf = mora_bytes_buf_alloc(out_len, out_len);
    out.off = 0u;
    out.len = out_len;
    for (size_t i = 0; i < out_len; i++) {
        int hi = mora_hex_nibble((unsigned char)ss[i * 2u]);
        int lo = mora_hex_nibble((unsigned char)ss[i * 2u + 1u]);
        if (hi < 0 || lo < 0) {
            fprintf(stderr, "error[E0401]: karakter hex tidak valid pada bytes.from_hex\n");
            exit(1);
        }
        out.buf->data[i] = (uint8_t)((hi << 4) | lo);
    }
    return out;
}

static int mora_b64_val(unsigned char c, bool url_safe) {
    if (c >= 'A' && c <= 'Z') return (int)(c - 'A');
    if (c >= 'a' && c <= 'z') return (int)(c - 'a' + 26);
    if (c >= '0' && c <= '9') return (int)(c - '0' + 52);
    if (!url_safe) {
        if (c == '+') return 62;
        if (c == '/') return 63;
    } else {
        if (c == '-') return 62;
        if (c == '_') return 63;
    }
    return -1;
}

static MoraBytes mora_bytes_from_base64(const char *s, bool url_safe) {
    const char *ss = s ? s : "";
    size_t raw_len = strlen(ss);
    uint8_t *clean = raw_len > 0 ? (uint8_t *)malloc(raw_len) : NULL;
    if (raw_len > 0 && !clean) { fprintf(stderr, "mora native OOM (b64 clean)\n"); exit(1); }
    size_t clen = 0u;
    for (size_t i = 0; i < raw_len; i++) {
        unsigned char b = (unsigned char)ss[i];
        if (b != '\r' && b != '\n') clean[clen++] = b;
    }
    if (clen == 0u) {
        free(clean);
        return mora_bytes_from_raw(NULL, 0u);
    }
    size_t pad = 0u;
    while (pad < clen && clean[clen - 1u - pad] == '=') {
        pad++;
    }
    if (pad > 2u || (url_safe && pad > 0u && (clen % 4u) != 0u)) {
        free(clean);
        fprintf(stderr, "error[E0401]: padding base64 tidak valid\n");
        exit(1);
    }
    size_t data_len = clen - pad;
    for (size_t i = 0; i < data_len; i++) {
        if (clean[i] == '=') {
            free(clean);
            fprintf(stderr, "error[E0401]: karakter '=' base64 tidak pada posisi akhir\n");
            exit(1);
        }
    }
    if (!url_safe && (clen % 4u) != 0u) {
        free(clean);
        fprintf(stderr, "error[E0401]: panjang string base64 harus kelipatan 4\n");
        exit(1);
    }
    size_t rem = data_len % 4u;
    if (rem == 1u) {
        free(clean);
        fprintf(stderr, "error[E0401]: panjang string base64 tidak valid\n");
        exit(1);
    }
    uint8_t *vals = (uint8_t *)malloc(data_len);
    if (!vals) { free(clean); fprintf(stderr, "mora native OOM (b64 vals)\n"); exit(1); }
    for (size_t i = 0; i < data_len; i++) {
        int v = mora_b64_val(clean[i], url_safe);
        if (v < 0) {
            unsigned char bad = clean[i];
            free(vals);
            free(clean);
            fprintf(stderr, "error[E0401]: karakter base64 tidak valid: '%c'\n", (char)bad);
            exit(1);
        }
        vals[i] = (uint8_t)v;
    }
    free(clean);
    size_t max_out = (data_len / 4u) * 3u + (rem == 2u ? 1u : (rem == 3u ? 2u : 0u));
    MoraBytes out;
    out.buf = mora_bytes_buf_alloc(max_out, max_out);
    out.off = 0u;
    out.len = max_out;
    size_t oi = 0u;
    size_t i = 0u;
    while (i + 4u <= data_len) {
        uint32_t n = ((uint32_t)vals[i] << 18) | ((uint32_t)vals[i + 1u] << 12) | ((uint32_t)vals[i + 2u] << 6) | (uint32_t)vals[i + 3u];
        out.buf->data[oi++] = (uint8_t)((n >> 16) & 255u);
        out.buf->data[oi++] = (uint8_t)((n >> 8) & 255u);
        out.buf->data[oi++] = (uint8_t)(n & 255u);
        i += 4u;
    }
    if (rem == 2u) {
        uint32_t n = ((uint32_t)vals[i] << 18) | ((uint32_t)vals[i + 1u] << 12);
        out.buf->data[oi++] = (uint8_t)((n >> 16) & 255u);
    } else if (rem == 3u) {
        uint32_t n = ((uint32_t)vals[i] << 18) | ((uint32_t)vals[i + 1u] << 12) | ((uint32_t)vals[i + 2u] << 6);
        out.buf->data[oi++] = (uint8_t)((n >> 16) & 255u);
        out.buf->data[oi++] = (uint8_t)((n >> 8) & 255u);
    }
    free(vals);
    return out;
}

static int64_t mora_bytes_len(MoraBytes b) {
    return (int64_t)b.len;
}

static MoraBytes mora_bytes_write_var_long_impl(int64_t v, size_t max_bytes) {
    (void)max_bytes;
    uint8_t tmp[10];
    size_t n = 0u;
    uint64_t zz = (uint64_t)((v << 1) ^ (v >> 63));
    uint64_t u = zz;
    for (;;) {
        uint8_t byte = (uint8_t)(u & 0x7fu);
        u >>= 7;
        if (u != 0u) byte = (uint8_t)(byte | 0x80u);
        tmp[n++] = byte;
        if (u == 0u) break;
    }
    return mora_bytes_from_raw(tmp, n);
}

static MoraBytes mora_bytes_write_varint(int64_t v) {
    return mora_bytes_write_var_long_impl(v, 5u);
}

static MoraBytes mora_bytes_write_varlong(int64_t v) {
    return mora_bytes_write_var_long_impl(v, 10u);
}

static int64_t mora_bytes_read_var_long_impl(MoraBytes b, int64_t off, size_t max_bytes, const char *fname) {
    if (off < 0 || (size_t)off >= b.len || !b.buf || !b.buf->data) {
        fprintf(stderr, "error[E0401]: %s offset %lld di luar batas untuk panjang %zu\n", fname, (long long)off, b.len);
        exit(1);
    }
    size_t start = (size_t)off;
    uint64_t result = 0u;
    uint32_t shift = 0u;
    size_t consumed = 0u;
    for (;;) {
        if (start + consumed >= b.len) {
            fprintf(stderr, "error[E0401]: %s terpotong pada offset %lld\n", fname, (long long)off);
            exit(1);
        }
        if (consumed >= max_bytes) {
            fprintf(stderr, "error[E0401]: %s melebihi %zu byte pada offset %lld\n", fname, max_bytes, (long long)off);
            exit(1);
        }
        uint8_t byte = b.buf->data[b.off + start + consumed];
        consumed++;
        result |= ((uint64_t)(byte & 0x7fu)) << shift;
        shift += 7u;
        if ((byte & 0x80u) == 0u) break;
        if (consumed >= max_bytes) {
            fprintf(stderr, "error[E0401]: %s continuation melebihi %zu byte pada offset %lld\n", fname, max_bytes, (long long)off);
            exit(1);
        }
    }
    return (int64_t)((result >> 1) ^ (uint64_t)(-(int64_t)(result & 1u)));
}

static int64_t mora_bytes_read_varint(MoraBytes b, int64_t off) {
    return mora_bytes_read_var_long_impl(b, off, 5u, "bytes.read_varint");
}

static int64_t mora_bytes_read_varlong(MoraBytes b, int64_t off) {
    return mora_bytes_read_var_long_impl(b, off, 10u, "bytes.read_varlong");
}
static int64_t mora_bytes_read_fixed(MoraBytes b, int64_t off, size_t width, bool be, const char *fname) {
    if (off < 0 || !b.buf || !b.buf->data || (size_t)off > b.len || width > b.len - (size_t)off) {
        fprintf(stderr, "error[E0401]: %s offset %lld di luar batas untuk panjang %zu\n", fname, (long long)off, b.len);
        exit(1);
    }
    size_t start = (size_t)off;
    uint64_t v = 0u;
    if (be) {
        for (size_t i = 0u; i < width; i++) {
            v = (v << 8u) | (uint64_t)b.buf->data[b.off + start + i];
        }
    } else {
        for (size_t i = width; i-- > 0u;) {
            v = (v << 8u) | (uint64_t)b.buf->data[b.off + start + i];
        }
    }
    return (int64_t)v;
}

static int64_t mora_bytes_read_u8(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 1u, false, "bytes.read_u8");
}

static int64_t mora_bytes_read_u16_le(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 2u, false, "bytes.read_u16_le");
}

static int64_t mora_bytes_read_u16_be(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 2u, true, "bytes.read_u16_be");
}

static int64_t mora_bytes_read_u32_le(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 4u, false, "bytes.read_u32_le");
}

static int64_t mora_bytes_read_u32_be(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 4u, true, "bytes.read_u32_be");
}

static int64_t mora_bytes_read_u64_le(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 8u, false, "bytes.read_u64_le");
}

static int64_t mora_bytes_read_u64_be(MoraBytes b, int64_t off) {
    return mora_bytes_read_fixed(b, off, 8u, true, "bytes.read_u64_be");
}

static MoraBytes mora_bytes_write_fixed(int64_t v, size_t width, bool be) {
    uint8_t tmp[8];
    uint64_t u = (uint64_t)v;
    if (be) {
        for (size_t i = 0u; i < width; i++) {
            tmp[i] = (uint8_t)(u >> (8u * (width - 1u - i)));
        }
    } else {
        for (size_t i = 0u; i < width; i++) {
            tmp[i] = (uint8_t)(u >> (8u * i));
        }
    }
    return mora_bytes_from_raw(tmp, width);
}

static MoraBytes mora_bytes_write_u16_le(int64_t v) {
    return mora_bytes_write_fixed(v, 2u, false);
}

static MoraBytes mora_bytes_write_u16_be(int64_t v) {
    return mora_bytes_write_fixed(v, 2u, true);
}

static MoraBytes mora_bytes_write_u32_le(int64_t v) {
    return mora_bytes_write_fixed(v, 4u, false);
}

static MoraBytes mora_bytes_write_u32_be(int64_t v) {
    return mora_bytes_write_fixed(v, 4u, true);
}

static MoraBytes mora_bytes_write_u64_le(int64_t v) {
    return mora_bytes_write_fixed(v, 8u, false);
}

static MoraBytes mora_bytes_write_u64_be(int64_t v) {
    return mora_bytes_write_fixed(v, 8u, true);
}

static int64_t mora_bytes_index(MoraBytes b, int64_t idx) {
    if (idx < 0 || (size_t)idx >= b.len || !b.buf || !b.buf->data) {
        fprintf(stderr, "error[E0401]: indeks Bytes %lld di luar batas untuk panjang %zu\n", (long long)idx, b.len);
        exit(1);
    }
    return (int64_t)b.buf->data[b.off + (size_t)idx];
}

static bool mora_bytes_try_get(MoraBytes b, int64_t idx, int64_t *out_val) {
    if (idx < 0 || (size_t)idx >= b.len || !b.buf || !b.buf->data) {
        return false;
    }
    *out_val = (int64_t)b.buf->data[b.off + (size_t)idx];
    return true;
}

static MoraBytes mora_bytes_slice(MoraBytes b, int64_t start, int64_t end) {
    if (start < 0 || end < start || (size_t)end > b.len) {
        fprintf(stderr, "error[E0401]: rentang slice %lld..%lld tidak valid untuk Bytes panjang %zu\n", (long long)start, (long long)end, b.len);
        exit(1);
    }
    if (b.buf) {
        b.buf->shared = true;
    }
    MoraBytes out;
    out.buf = b.buf;
    out.off = b.off + (size_t)start;
    out.len = (size_t)(end - start);
    return out;
}

static MoraBytes mora_bytes_concat(MoraBytes a, MoraBytes b) {
    size_t total = a.len + b.len;
    MoraBytes out;
    out.buf = mora_bytes_buf_alloc(total, total);
    out.off = 0u;
    out.len = total;
    if (a.len > 0u && a.buf && a.buf->data) {
        memcpy(out.buf->data, a.buf->data + a.off, a.len);
    }
    if (b.len > 0u && b.buf && b.buf->data) {
        memcpy(out.buf->data + a.len, b.buf->data + b.off, b.len);
    }
    return out;
}

static void mora_bytes_set(MoraBytes *b, int64_t idx, int64_t val) {
    if (val < 0 || val > 255) {
        fprintf(stderr, "error[E0401]: nilai byte %lld di luar rentang 0..=255\n", (long long)val);
        exit(1);
    }
    if (idx < 0 || (size_t)idx >= b->len) {
        fprintf(stderr, "error[E0401]: indeks Bytes %lld di luar batas untuk panjang %zu\n", (long long)idx, b->len);
        exit(1);
    }
    mora_bytes_ensure_unique(b);
    b->buf->data[(size_t)idx] = (uint8_t)val;
}

static void mora_bytes_push(MoraBytes *b, int64_t val) {
    if (val < 0 || val > 255) {
        fprintf(stderr, "error[E0401]: nilai byte %lld di luar rentang 0..=255\n", (long long)val);
        exit(1);
    }
    mora_bytes_ensure_unique(b);
    MoraBytesBuf *buf = b->buf;
    if (buf->len >= buf->cap) {
        size_t new_cap = buf->cap == 0u ? 8u : buf->cap * 2u;
        uint8_t *nd = (uint8_t *)realloc(buf->data, new_cap);
        if (!nd) { fprintf(stderr, "mora native OOM (bytes push)\n"); exit(1); }
        buf->data = nd;
        buf->cap = new_cap;
    }
    buf->data[buf->len++] = (uint8_t)val;
    b->len = buf->len;
}

static void mora_bytes_append(MoraBytes *b, MoraBytes other) {
    if (!b || other.len == 0u || !other.buf || !other.buf->data) return;
    if (b->buf && other.buf == b->buf) {
        b->buf->shared = true;
    }
    size_t old_len = b->len;
    size_t add_len = other.len;
    MoraBytesBuf *src_buf = other.buf;
    size_t src_off = other.off;
    mora_bytes_ensure_unique(b);
    MoraBytesBuf *dst = b->buf;
    size_t need = old_len + add_len;
    if (need > dst->cap) {
        size_t new_cap = dst->cap == 0u ? 8u : dst->cap;
        while (new_cap < need) new_cap *= 2u;
        uint8_t *nd = (uint8_t *)realloc(dst->data, new_cap);
        if (!nd) { fprintf(stderr, "mora native OOM (bytes append)\n"); exit(1); }
        dst->data = nd;
        dst->cap = new_cap;
    }
    memcpy(dst->data + old_len, src_buf->data + src_off, add_len);
    dst->len = need;
    b->len = need;
}

static void mora_bytes_clear(MoraBytes *b) {
    if (!b) return;
    mora_bytes_ensure_unique(b);
    b->buf->len = 0u;
    b->off = 0u;
    b->len = 0u;
}

static bool mora_bytes_eq(MoraBytes a, MoraBytes b) {
    if (a.len != b.len) return false;
    if (a.len == 0u) return true;
    if (!a.buf || !b.buf || !a.buf->data || !b.buf->data) return false;
    return memcmp(a.buf->data + a.off, b.buf->data + b.off, a.len) == 0;
}

static bool mora_bytes_valid_utf8(const uint8_t *p, size_t n) {
    size_t i = 0u;
    while (i < n) {
        uint8_t b0 = p[i];
        if (b0 <= 0x7Fu) {
            i += 1u;
        } else if (b0 >= 0xC2u && b0 <= 0xDFu) {
            if (i + 1u >= n) return false;
            uint8_t b1 = p[i + 1u];
            if (b1 < 0x80u || b1 > 0xBFu) return false;
            i += 2u;
        } else if (b0 == 0xE0u) {
            if (i + 2u >= n) return false;
            uint8_t b1 = p[i + 1u], b2 = p[i + 2u];
            if (b1 < 0xA0u || b1 > 0xBFu || b2 < 0x80u || b2 > 0xBFu) return false;
            i += 3u;
        } else if ((b0 >= 0xE1u && b0 <= 0xECu) || b0 == 0xEEu || b0 == 0xEFu) {
            if (i + 2u >= n) return false;
            uint8_t b1 = p[i + 1u], b2 = p[i + 2u];
            if (b1 < 0x80u || b1 > 0xBFu || b2 < 0x80u || b2 > 0xBFu) return false;
            i += 3u;
        } else if (b0 == 0xEDu) {
            if (i + 2u >= n) return false;
            uint8_t b1 = p[i + 1u], b2 = p[i + 2u];
            if (b1 < 0x80u || b1 > 0x9Fu || b2 < 0x80u || b2 > 0xBFu) return false;
            i += 3u;
        } else if (b0 == 0xF0u) {
            if (i + 3u >= n) return false;
            uint8_t b1 = p[i + 1u], b2 = p[i + 2u], b3 = p[i + 3u];
            if (b1 < 0x90u || b1 > 0xBFu || b2 < 0x80u || b2 > 0xBFu || b3 < 0x80u || b3 > 0xBFu) return false;
            i += 4u;
        } else if (b0 >= 0xF1u && b0 <= 0xF3u) {
            if (i + 3u >= n) return false;
            uint8_t b1 = p[i + 1u], b2 = p[i + 2u], b3 = p[i + 3u];
            if (b1 < 0x80u || b1 > 0xBFu || b2 < 0x80u || b2 > 0xBFu || b3 < 0x80u || b3 > 0xBFu) return false;
            i += 4u;
        } else if (b0 == 0xF4u) {
            if (i + 3u >= n) return false;
            uint8_t b1 = p[i + 1u], b2 = p[i + 2u], b3 = p[i + 3u];
            if (b1 < 0x80u || b1 > 0x8Fu || b2 < 0x80u || b2 > 0xBFu || b3 < 0x80u || b3 > 0xBFu) return false;
            i += 4u;
        } else {
            return false;
        }
    }
    return true;
}

static const char *mora_bytes_to_str(MoraArena *a, MoraBytes b) {
    const uint8_t *p = (b.len > 0u && b.buf && b.buf->data) ? (b.buf->data + b.off) : NULL;
    if (b.len > 0u && !mora_bytes_valid_utf8(p, b.len)) {
        fprintf(stderr, "error[E0401]: Bytes bukan UTF-8 yang valid\n");
        exit(1);
    }
    char *out = (char *)mora_arena_alloc(a, b.len + 1u);
    if (b.len > 0u && p) {
        memcpy(out, p, b.len);
    }
    out[b.len] = '\0';
    return out;
}

static const char *mora_bytes_to_hex(MoraArena *a, MoraBytes b) {
    static const char HEX[] = "0123456789abcdef";
    const uint8_t *p = (b.len > 0u && b.buf && b.buf->data) ? (b.buf->data + b.off) : NULL;
    char *out = (char *)mora_arena_alloc(a, b.len * 2u + 1u);
    for (size_t i = 0; i < b.len; i++) {
        uint8_t byte = p[i];
        out[i * 2u] = HEX[(byte >> 4) & 0x0Fu];
        out[i * 2u + 1u] = HEX[byte & 0x0Fu];
    }
    out[b.len * 2u] = '\0';
    return out;
}

static const char *mora_bytes_to_base64(MoraArena *a, MoraBytes b, bool url_safe) {
    static const char STD[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    static const char URL[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    const char *alpha = url_safe ? URL : STD;
    const uint8_t *p = (b.len > 0u && b.buf && b.buf->data) ? (b.buf->data + b.off) : NULL;
    size_t max_len = ((b.len + 2u) / 3u) * 4u;
    char *out = (char *)mora_arena_alloc(a, max_len + 1u);
    size_t oi = 0u;
    size_t i = 0u;
    while (i + 3u <= b.len) {
        uint32_t n = ((uint32_t)p[i] << 16) | ((uint32_t)p[i + 1u] << 8) | (uint32_t)p[i + 2u];
        out[oi++] = alpha[(n >> 18) & 63u];
        out[oi++] = alpha[(n >> 12) & 63u];
        out[oi++] = alpha[(n >> 6) & 63u];
        out[oi++] = alpha[n & 63u];
        i += 3u;
    }
    size_t rem = b.len - i;
    if (rem == 1u) {
        uint32_t n = (uint32_t)p[i] << 16;
        out[oi++] = alpha[(n >> 18) & 63u];
        out[oi++] = alpha[(n >> 12) & 63u];
        if (!url_safe) {
            out[oi++] = '=';
            out[oi++] = '=';
        }
    } else if (rem == 2u) {
        uint32_t n = ((uint32_t)p[i] << 16) | ((uint32_t)p[i + 1u] << 8);
        out[oi++] = alpha[(n >> 18) & 63u];
        out[oi++] = alpha[(n >> 12) & 63u];
        out[oi++] = alpha[(n >> 6) & 63u];
        if (!url_safe) {
            out[oi++] = '=';
        }
    }
    out[oi] = '\0';
    return out;
}

static MoraList mora_bytes_to_list(MoraBytes b) {
    MoraList out = mora_list_new(sizeof(int64_t), b.len);
    if (b.len > 0u && b.buf && b.buf->data) {
        int64_t *arr = (int64_t *)out.buf->data;
        const uint8_t *p = b.buf->data + b.off;
        for (size_t i = 0; i < b.len; i++) {
            arr[i] = (int64_t)p[i];
        }
    }
    return out;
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
    mora_rt_mutex_lock(&g_mora_sys_alloc_lock);
    b->alloc_next = g_mora_all_maps;
    g_mora_all_maps = b;
    mora_rt_mutex_unlock(&g_mora_sys_alloc_lock);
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
    if (extra > SIZE_MAX - sb->len - 1u) {
        fprintf(stderr, "mora native OOM (sb overflow)\n");
        exit(1);
    }
    size_t needed = sb->len + extra + 1u;
    if (needed <= sb->cap) return;
    size_t nc = sb->cap;
    while (nc < needed) {
        if (nc > SIZE_MAX / 2u) {
            nc = needed;
            break;
        }
        nc *= 2u;
    }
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

static void *mora_ffi_bytes_ptr(MoraBytes b) {
    if (b.len == 0u || !b.buf || !b.buf->data) return NULL;
    return (void *)(b.buf->data + b.off);
}

static MoraBytes mora_ffi_bytes_from_ptr(void *ptr, int64_t len) {
    if (!ptr || len <= 0) return mora_bytes_from_raw(NULL, 0u);
    return mora_bytes_from_raw((const uint8_t *)ptr, (size_t)len);
}

static MoraBytes mora_str_to_utf16_bytes(const char *s) {
    const uint8_t *p = (const uint8_t *)(s ? s : "");
    size_t slen = strlen((const char *)p);
    size_t cap = (slen + 1u) * 2u;
    uint8_t *buf = (uint8_t *)malloc(cap);
    size_t out_len = 0u;
    size_t i = 0u;
    while (i < slen) {
        uint32_t cp = 0xFFFDu;
        uint8_t b0 = p[i];
        if (b0 < 0x80u) {
            cp = b0;
            i += 1u;
        } else if ((b0 & 0xE0u) == 0xC0u && i + 1u < slen) {
            cp = ((uint32_t)(b0 & 0x1Fu) << 6) | (uint32_t)(p[i + 1u] & 0x3Fu);
            i += 2u;
        } else if ((b0 & 0xF0u) == 0xE0u && i + 2u < slen) {
            cp = ((uint32_t)(b0 & 0x0Fu) << 12) | ((uint32_t)(p[i + 1u] & 0x3Fu) << 6) | (uint32_t)(p[i + 2u] & 0x3Fu);
            i += 3u;
        } else if ((b0 & 0xF8u) == 0xF0u && i + 3u < slen) {
            cp = ((uint32_t)(b0 & 0x07u) << 18) | ((uint32_t)(p[i + 1u] & 0x3Fu) << 12) | ((uint32_t)(p[i + 2u] & 0x3Fu) << 6) | (uint32_t)(p[i + 3u] & 0x3Fu);
            i += 4u;
        } else {
            i += 1u;
        }
        if (cp <= 0xFFFFu) {
            buf[out_len++] = (uint8_t)(cp & 0xFFu);
            buf[out_len++] = (uint8_t)((cp >> 8) & 0xFFu);
        } else {
            uint32_t u = cp - 0x10000u;
            uint16_t hi = (uint16_t)(0xD800u + (u >> 10));
            uint16_t lo = (uint16_t)(0xDC00u + (u & 0x3FFu));
            buf[out_len++] = (uint8_t)(hi & 0xFFu);
            buf[out_len++] = (uint8_t)((hi >> 8) & 0xFFu);
            buf[out_len++] = (uint8_t)(lo & 0xFFu);
            buf[out_len++] = (uint8_t)((lo >> 8) & 0xFFu);
        }
    }
    buf[out_len++] = 0u;
    buf[out_len++] = 0u;
    MoraBytes res = mora_bytes_from_raw(buf, out_len);
    free(buf);
    return res;
}

static const char *mora_str_from_utf16_bytes(MoraArena *a, MoraBytes b) {
    const uint8_t *p = (b.buf && b.buf->data) ? (b.buf->data + b.off) : NULL;
    if (!p || b.len < 2u) return "";
    size_t max_utf8 = b.len * 2u + 1u;
    char *out = (char *)mora_arena_alloc(a, max_utf8);
    size_t o = 0u;
    size_t i = 0u;
    while (i + 1u < b.len) {
        uint16_t w1 = (uint16_t)p[i] | ((uint16_t)p[i + 1u] << 8);
        i += 2u;
        if (w1 == 0u) break;
        uint32_t cp = w1;
        if (w1 >= 0xD800u && w1 <= 0xDBFFu && i + 1u < b.len) {
            uint16_t w2 = (uint16_t)p[i] | ((uint16_t)p[i + 1u] << 8);
            if (w2 >= 0xDC00u && w2 <= 0xDFFFu) {
                cp = 0x10000u + (((uint32_t)(w1 - 0xD800u) << 10) | (uint32_t)(w2 - 0xDC00u));
                i += 2u;
            }
        }
        if (cp < 0x80u) {
            out[o++] = (char)cp;
        } else if (cp < 0x800u) {
            out[o++] = (char)(0xC0u | (cp >> 6));
            out[o++] = (char)(0x80u | (cp & 0x3Fu));
        } else if (cp < 0x10000u) {
            out[o++] = (char)(0xE0u | (cp >> 12));
            out[o++] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
            out[o++] = (char)(0x80u | (cp & 0x3Fu));
        } else {
            out[o++] = (char)(0xF0u | (cp >> 18));
            out[o++] = (char)(0x80u | ((cp >> 12) & 0x3Fu));
            out[o++] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
            out[o++] = (char)(0x80u | (cp & 0x3Fu));
        }
    }
    out[o] = '\0';
    return out;
}

static int64_t mora_str_to_i64(const char *s) {
    const char *ts = s ? s : "";
    while (*ts && mora_is_ws((unsigned char)*ts)) ts++;
    if (*ts == '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke i64\n", s ? s : "");
        exit(1);
    }
    char *end = NULL;
    errno = 0;
    long long val = strtoll(ts, &end, 10);
    bool invalid = end == ts || errno == ERANGE || val < INT64_MIN || val > INT64_MAX;
    while (end && *end && mora_is_ws((unsigned char)*end)) end++;
    if (invalid || !end || *end != '\0') {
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

static double mora_str_to_f64(const char *s) {
    const char *ts = s ? s : "";
    while (*ts && mora_is_ws((unsigned char)*ts)) ts++;
    if (*ts == '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke f64\n", s ? s : "");
        exit(1);
    }
    char *end = NULL;
    double val = strtod(ts, &end);
    while (end && *end && mora_is_ws((unsigned char)*end)) end++;
    if (!end || *end != '\0') {
        fprintf(stderr, "error[E0401]: gagal mengonversi string '%s' ke f64\n", s ? s : "");
        exit(1);
    }
    return val;
}
