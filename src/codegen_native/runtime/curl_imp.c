/* http.request_ex with {"impersonate": "<target>"}: the request goes through libcurl-impersonate, loaded with
 * dlopen, so the TLS and HTTP/2 fingerprint is the browser's. Mirrors src/runtime/curl_impersonate.rs.
 * The library is never bundled and never replaced by another client: if it is missing the program exits. */
#define MORA_CURL_CHROME_ALIAS "chrome152"
#define MORA_CURL_DEFAULT_TIMEOUT_MS 30000
#define MORA_CURL_MAX_BODY ((size_t)64u * 1024u * 1024u)

#if !defined(_WIN32)
#include <dlfcn.h>

#define MORA_CURLOPT_WRITEDATA 10001
#define MORA_CURLOPT_URL 10002
#define MORA_CURLOPT_PROXY 10004
#define MORA_CURLOPT_ERRORBUFFER 10010
#define MORA_CURLOPT_HTTPHEADER 10023
#define MORA_CURLOPT_CUSTOMREQUEST 10036
#define MORA_CURLOPT_CAINFO 10065
#define MORA_CURLOPT_HEADERDATA 10029
#define MORA_CURLOPT_COPYPOSTFIELDS 10165
#define MORA_CURLOPT_POSTFIELDSIZE 60
#define MORA_CURLOPT_NOBODY 44
#define MORA_CURLOPT_FOLLOWLOCATION 52
#define MORA_CURLOPT_MAXREDIRS 68
#define MORA_CURLOPT_NOSIGNAL 99
#define MORA_CURLOPT_TIMEOUT_MS 155
#define MORA_CURLOPT_WRITEFUNCTION 20011
#define MORA_CURLOPT_HEADERFUNCTION 20079
#define MORA_CURLINFO_RESPONSE_CODE 0x200002

typedef struct {
    bool tried;
    bool loaded;
    char err[512];
    int (*global_init)(long);
    void *(*easy_init)(void);
    int (*setopt)(void *, int, ...);
    int (*perform)(void *);
    void (*cleanup)(void *);
    int (*getinfo)(void *, int, ...);
    int (*impersonate)(void *, const char *, int);
    void *(*slist_append)(void *, const char *);
    void (*slist_free)(void *);
} MoraCurlApi;

static MoraRtMutex g_mora_curl_lock = MORA_RT_MUTEX_INIT;
static MoraCurlApi g_mora_curl = {0};

static bool mora_curl_load(void) {
    mora_rt_mutex_lock(&g_mora_curl_lock);
    if (!g_mora_curl.tried) {
        g_mora_curl.tried = true;
        const char *env = getenv("MORA_CURL_IMPERSONATE_LIB");
        void *h = NULL;
        if (env && env[0]) {
            h = dlopen(env, RTLD_LAZY | RTLD_LOCAL);
            if (!h) snprintf(g_mora_curl.err, sizeof(g_mora_curl.err), "MORA_CURL_IMPERSONATE_LIB='%s' tidak bisa dimuat", env);
        } else {
            const char *names[] = {
                "libcurl-impersonate.so",
                "libcurl-impersonate.so.4",
                "libcurl-impersonate-chrome.so",
                "libcurl-impersonate.dylib",
                "libcurl-impersonate.4.dylib"
            };
            for (size_t i = 0u; i < sizeof(names) / sizeof(names[0]) && !h; i++) {
                h = dlopen(names[i], RTLD_LAZY | RTLD_LOCAL);
            }
            if (!h) {
                snprintf(g_mora_curl.err, sizeof(g_mora_curl.err),
                    "libcurl-impersonate tidak ditemukan (dicoba: libcurl-impersonate.so, .so.4, -chrome.so, .dylib). "
                    "Pasang library-nya atau set MORA_CURL_IMPERSONATE_LIB=/path/ke/libcurl-impersonate.so");
            }
        }
        if (h) {
            const char *missing = NULL;
#define MORA_CURL_SYM(field, name) do { \
    void *_s = dlsym(h, name); \
    memcpy(&g_mora_curl.field, &_s, sizeof(_s)); \
    if (!_s && !missing) missing = name; \
} while (0)
            MORA_CURL_SYM(global_init, "curl_global_init");
            MORA_CURL_SYM(easy_init, "curl_easy_init");
            MORA_CURL_SYM(setopt, "curl_easy_setopt");
            MORA_CURL_SYM(perform, "curl_easy_perform");
            MORA_CURL_SYM(cleanup, "curl_easy_cleanup");
            MORA_CURL_SYM(getinfo, "curl_easy_getinfo");
            MORA_CURL_SYM(impersonate, "curl_easy_impersonate");
            MORA_CURL_SYM(slist_append, "curl_slist_append");
            MORA_CURL_SYM(slist_free, "curl_slist_free_all");
#undef MORA_CURL_SYM
            if (missing) {
                snprintf(g_mora_curl.err, sizeof(g_mora_curl.err), "library tidak punya simbol '%s' (bukan libcurl-impersonate?)", missing);
            } else if (g_mora_curl.global_init(3L) != 0) {
                snprintf(g_mora_curl.err, sizeof(g_mora_curl.err), "curl_global_init gagal");
            } else {
                g_mora_curl.loaded = true;
            }
        }
    }
    bool ok = g_mora_curl.loaded;
    mora_rt_mutex_unlock(&g_mora_curl_lock);
    return ok;
}

typedef struct {
    char *buf;
    size_t len;
    size_t cap;
    bool too_big;
    MoraArena *a;
    MoraMap headers;
} MoraCurlSink;

static size_t mora_curl_write_cb(char *p, size_t size, size_t nmemb, void *user) {
    MoraCurlSink *s = (MoraCurlSink *)user;
    if (nmemb != 0u && size > MORA_CURL_MAX_BODY / nmemb) { s->too_big = true; return 0u; }
    size_t n = size * nmemb;
    if (s->len > MORA_CURL_MAX_BODY - n) { s->too_big = true; return 0u; }
    if (s->len + n + 1u > s->cap) {
        size_t cap = s->cap ? s->cap : 4096u;
        while (cap < s->len + n + 1u) cap *= 2u;
        char *nb = (char *)realloc(s->buf, cap);
        if (!nb) return 0u;
        s->buf = nb;
        s->cap = cap;
    }
    if (n > 0u) memcpy(s->buf + s->len, p, n);
    s->len += n;
    return n;
}

static size_t mora_curl_header_cb(char *p, size_t size, size_t nmemb, void *user) {
    MoraCurlSink *s = (MoraCurlSink *)user;
    size_t n = size * nmemb;
    if (n >= 5u && memcmp(p, "HTTP/", 5u) == 0) {
        /* A redirect sends several heads; only the last response counts. */
        s->headers = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
        return n;
    }
    const char *colon = (const char *)memchr(p, ':', n);
    if (colon) {
        size_t klen = (size_t)(colon - p);
        const char *vstart = colon + 1;
        size_t vlen = n - klen - 1u;
        while (vlen > 0u && (vstart[vlen - 1u] == '\r' || vstart[vlen - 1u] == '\n')) vlen--;
        const char *k = mora_http_arena_lower_trim(s->a, p, klen);
        const char *v = mora_http_arena_trim(s->a, vstart, vlen);
        mora_http_resp_header_put(s->a, &s->headers, k, v);
    }
    return n;
}

static MoraHttpResponse mora_http_curl_request(
    MoraArena *a,
    const char *method,
    const char *url,
    MoraMap headers,
    bool has_headers,
    const char *body,
    size_t body_len,
    bool follow_redirects,
    const char *proxy_url,
    bool has_timeout,
    int64_t timeout_ms,
    const char *ca_bundle,
    const char *target
) {
    mora_http_validate_method(method);
    if (has_timeout && timeout_ms < 0) {
        fprintf(stderr, "error[E0401]: timeout_ms 'http.request_ex' harus >= 0, ditemukan %lld\n", (long long)timeout_ms);
        exit(1);
    }
    bool has_ct = false;
    mora_http_validate_headers(headers, has_headers, &has_ct);
    if (!mora_curl_load()) {
        fprintf(stderr, "error[E0401]: impersonate: %s\n", g_mora_curl.err);
        exit(1);
    }

    void *easy = g_mora_curl.easy_init();
    if (!easy) {
        fprintf(stderr, "error[E0401]: impersonate: curl_easy_init gagal\n");
        exit(1);
    }
    const char *resolved = mora_ascii_ieq(target, "chrome") ? MORA_CURL_CHROME_ALIAS : target;
    int rc = g_mora_curl.impersonate(easy, resolved, 1);
    if (rc != 0) {
        fprintf(stderr, "error[E0401]: impersonate: target '%s' tidak dikenal oleh library (kode %d)\n", target, rc);
        exit(1);
    }

    void *slist = NULL;
    if (has_headers && headers.buf) {
        const char **keys = (const char **)headers.buf->keys;
        const char **vals = (const char **)headers.buf->vals;
        for (size_t i = 0u; i < headers.buf->len; i++) {
            const char *k = keys[i] ? keys[i] : "";
            const char *v = vals[i] ? vals[i] : "";
            size_t cap = strlen(k) + strlen(v) + 3u;
            char *line = (char *)malloc(cap);
            if (!line) { fprintf(stderr, "error[E0401]: impersonate: memori habis\n"); exit(1); }
            snprintf(line, cap, v[0] ? "%s: %s" : "%s;", k, v);
            void *next = g_mora_curl.slist_append(slist, line);
            free(line);
            if (!next) { fprintf(stderr, "error[E0401]: impersonate: curl_slist_append gagal\n"); exit(1); }
            slist = next;
        }
    }

    char errbuf[256];
    errbuf[0] = '\0';
    MoraCurlSink sink;
    memset(&sink, 0, sizeof(sink));
    sink.a = a;
    sink.headers = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    void *write_fn = NULL;
    void *header_fn = NULL;
    size_t (*wcb)(char *, size_t, size_t, void *) = mora_curl_write_cb;
    size_t (*hcb)(char *, size_t, size_t, void *) = mora_curl_header_cb;
    memcpy(&write_fn, &wcb, sizeof(write_fn));
    memcpy(&header_fn, &hcb, sizeof(header_fn));

    g_mora_curl.setopt(easy, MORA_CURLOPT_NOSIGNAL, 1L);
    g_mora_curl.setopt(easy, MORA_CURLOPT_ERRORBUFFER, errbuf);
    g_mora_curl.setopt(easy, MORA_CURLOPT_URL, url);
    g_mora_curl.setopt(easy, MORA_CURLOPT_CUSTOMREQUEST, method);
    if (strcmp(method, "HEAD") == 0) g_mora_curl.setopt(easy, MORA_CURLOPT_NOBODY, 1L);
    if (slist) g_mora_curl.setopt(easy, MORA_CURLOPT_HTTPHEADER, slist);
    if (body && body_len > 0u) {
        g_mora_curl.setopt(easy, MORA_CURLOPT_POSTFIELDSIZE, (long)body_len);
        g_mora_curl.setopt(easy, MORA_CURLOPT_COPYPOSTFIELDS, body);
    }
    g_mora_curl.setopt(easy, MORA_CURLOPT_FOLLOWLOCATION, follow_redirects ? 1L : 0L);
    g_mora_curl.setopt(easy, MORA_CURLOPT_MAXREDIRS, 10L);
    g_mora_curl.setopt(easy, MORA_CURLOPT_TIMEOUT_MS, (long)(has_timeout ? timeout_ms : MORA_CURL_DEFAULT_TIMEOUT_MS));
    if (proxy_url && proxy_url[0]) g_mora_curl.setopt(easy, MORA_CURLOPT_PROXY, proxy_url);
    if (ca_bundle && ca_bundle[0]) g_mora_curl.setopt(easy, MORA_CURLOPT_CAINFO, ca_bundle);
    g_mora_curl.setopt(easy, MORA_CURLOPT_WRITEFUNCTION, write_fn);
    g_mora_curl.setopt(easy, MORA_CURLOPT_WRITEDATA, &sink);
    g_mora_curl.setopt(easy, MORA_CURLOPT_HEADERFUNCTION, header_fn);
    g_mora_curl.setopt(easy, MORA_CURLOPT_HEADERDATA, &sink);

    rc = g_mora_curl.perform(easy);
    if (rc != 0) {
        const char *why = sink.too_big ? "ukuran body response HTTP melebihi batas 64 MiB" : (errbuf[0] ? errbuf : "curl error");
        fprintf(stderr, "error[E0401]: %s %s gagal: %s\n", method, url, why);
        exit(1);
    }

    long status = 0;
    g_mora_curl.getinfo(easy, MORA_CURLINFO_RESPONSE_CODE, &status);
    g_mora_curl.cleanup(easy);
    if (slist) g_mora_curl.slist_free(slist);

    bool found = false;
    const char *ct = mora_http_header_get(a, sink.headers, "content-type", &found);
    const char *text = mora_http_arena_slice(a, sink.buf ? sink.buf : "", sink.len);
    free(sink.buf);
    return mora_http_make_response((int64_t)status, found ? ct : "", text, sink.headers, true);
}
#else
static MoraHttpResponse mora_http_curl_request(
    MoraArena *a,
    const char *method,
    const char *url,
    MoraMap headers,
    bool has_headers,
    const char *body,
    size_t body_len,
    bool follow_redirects,
    const char *proxy_url,
    bool has_timeout,
    int64_t timeout_ms,
    const char *ca_bundle,
    const char *target
) {
    (void)a; (void)method; (void)url; (void)headers; (void)has_headers; (void)body; (void)body_len;
    (void)follow_redirects; (void)proxy_url; (void)has_timeout; (void)timeout_ms; (void)ca_bundle; (void)target;
    fprintf(stderr, "error[E0401]: opsi 'impersonate' belum didukung di platform ini (hanya Linux/macOS/Android)\n");
    exit(1);
}
#endif
