
static MoraArena g_mora_sys_arena = {NULL, 0, 0, 0, true, MORA_RT_MUTEX_INIT};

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
static MoraRtMutex g_mora_sys_alloc_lock = MORA_RT_MUTEX_INIT;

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
