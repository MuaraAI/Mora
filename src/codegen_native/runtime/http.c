#if defined(_WIN32)
#define MORA_SOCK_WIN 1
#include <direct.h>
#include <sys/stat.h>
#include <winhttp.h>
#else
#define MORA_SOCK_WIN 0
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>
#endif

typedef struct {
    const char *f_method;
    const char *f_path;
    const char *f_query;
    const char *f_body;
    MoraMap f_headers;
} MoraHttpRequest;

typedef struct {
    int64_t f_status;
    const char *f_content_type;
    const char *f_body;
    MoraMap f_headers;
} MoraHttpResponse;

typedef MoraHttpResponse (*MoraHttpHandlerFn)(MoraArenaPool *pool, MoraHttpRequest req);

static bool mora_ascii_ieq(const char *a, const char *b) {
    if (!a || !b) return (!a && !b);
    while (*a && *b) {
        unsigned char ca = (unsigned char)*a++;
        unsigned char cb = (unsigned char)*b++;
        if (ca >= 'A' && ca <= 'Z') ca += 32u;
        if (cb >= 'A' && cb <= 'Z') cb += 32u;
        if (ca != cb) return false;
    }
    return *a == '\0' && *b == '\0';
}

static const char *mora_http_header_get(MoraArena *a, MoraMap headers, const char *name, bool *found) {
    *found = false;
    if (!headers.buf || !name) return "";
    size_t n = headers.buf->len;
    const char **keys = (const char **)headers.buf->keys;
    const char **vals = (const char **)headers.buf->vals;
    for (size_t i = 0; i < n; i++) {
        if (mora_ascii_ieq(keys[i], name)) {
            const char *v = vals[i] ? vals[i] : "";
            size_t len = strlen(v);
            char *copy = (char *)mora_arena_alloc(a, len + 1u);
            if (len > 0) memcpy(copy, v, len);
            copy[len] = '\0';
            *found = true;
            return copy;
        }
    }
    return "";
}

/* Stores a response header; repeats join with ", " (Set-Cookie: newline, as in the interpreter). */
static void mora_http_resp_header_put(MoraArena *a, MoraMap *m, const char *k, const char *v) {
    bool found = false;
    const char *old = mora_http_header_get(a, *m, k, &found);
    if (found) {
        bool nl = strcmp(k, "set-cookie") == 0;
        size_t lo = strlen(old), lv = strlen(v);
        const char *sep = nl ? "\n" : ((lo && lv) ? ", " : "");
        size_t ls = strlen(sep);
        char *joined = (char *)mora_arena_alloc(a, lo + ls + lv + 1u);
        memcpy(joined, old, lo);
        memcpy(joined + lo, sep, ls);
        memcpy(joined + lo + ls, v, lv + 1u);
        v = joined;
    }
    mora_map_set_raw(m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k, &v, NULL);
}

static MoraHttpResponse mora_http_make_response(
    int64_t status,
    const char *content_type,
    const char *body,
    MoraMap headers,
    bool has_headers
) {
    MoraHttpResponse r;
    r.f_status = status;
    r.f_content_type = content_type ? content_type : "text/plain; charset=utf-8";
    r.f_body = body ? body : "";
    if (has_headers && headers.buf) {
        r.f_headers = headers;
    } else {
        r.f_headers = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    }
    return r;
}

#ifdef MORA_HAS_JSON_CATCH
static MoraHttpResponse mora_http_json_error_response(MoraArenaPool *pool, const char *msg) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    mora_sb_push_str(&sb, "{\"error\":\"");
    for (const char *p = msg ? msg : "invalid JSON"; *p; p++) {
        unsigned char ch = (unsigned char)*p;
        if (ch == '"' || ch == '\\') {
            char esc[3] = {'\\', (char)ch, '\0'};
            mora_sb_push_str(&sb, esc);
        } else if (ch >= 0x20) {
            char one[2] = {(char)ch, '\0'};
            mora_sb_push_str(&sb, one);
        }
    }
    mora_sb_push_str(&sb, "\"}");
    const char *body = mora_sb_finish(mora_pool_get(pool, 0), &sb);
    return mora_http_make_response(400, "application/json", body, mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *)), false);
}
#endif

static const char *mora_http_status_reason(int64_t status) {
    switch (status) {
        case 200: return "OK";
        case 201: return "Created";
        case 202: return "Accepted";
        case 204: return "No Content";
        case 400: return "Bad Request";
        case 401: return "Unauthorized";
        case 403: return "Forbidden";
        case 404: return "Not Found";
        case 405: return "Method Not Allowed";
        case 500: return "Internal Server Error";
        default: return "OK";
    }
}

#define MORA_HTTP_MAX_CLIENTS 256
#define MORA_HTTP_MAX_HEADER_BYTES (64u * 1024u)
#define MORA_HTTP_MAX_BODY_BYTES (10u * 1024u * 1024u)

#if defined(_WIN32)
typedef SOCKET mora_sock_t;
typedef WSAPOLLFD MoraPollFd;
typedef ULONG MoraNfds;
typedef int mora_sock_io_t;
#define MORA_INVALID_SOCK INVALID_SOCKET
#define mora_sock_valid(s) ((s) != INVALID_SOCKET)
#define mora_sock_close(s) closesocket(s)
#define mora_sock_poll(p, n, t) WSAPoll((p), (ULONG)(n), (t))
static bool mora_sock_eintr(void) { return WSAGetLastError() == WSAEINTR; }
static bool mora_sock_would_block(void) { return WSAGetLastError() == WSAEWOULDBLOCK; }
static void mora_sock_set_nonblock(mora_sock_t s) {
    u_long nb = 1u;
    (void)ioctlsocket(s, FIONBIO, &nb);
}
static MoraRtMutex g_mora_http_init_lock = MORA_RT_MUTEX_INIT;

static void mora_sock_init_once(void) {
    mora_rt_mutex_lock(&g_mora_http_init_lock);
    static bool initialized = false;
    if (!initialized) {
        WSADATA wsa;
        if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
            mora_rt_mutex_unlock(&g_mora_http_init_lock);
            fprintf(stderr, "error[E0401]: WSAStartup gagal: %d\n", WSAGetLastError());
            exit(1);
        }
        initialized = true;
    }
    mora_rt_mutex_unlock(&g_mora_http_init_lock);
}
#else
typedef int mora_sock_t;
typedef struct pollfd MoraPollFd;
typedef nfds_t MoraNfds;
typedef ssize_t mora_sock_io_t;
#define MORA_INVALID_SOCK (-1)
#define mora_sock_valid(s) ((s) >= 0)
#define mora_sock_close(s) close(s)
#define mora_sock_poll(p, n, t) poll((p), (n), (t))
static bool mora_sock_eintr(void) { return errno == EINTR; }
static bool mora_sock_would_block(void) { return errno == EAGAIN || errno == EWOULDBLOCK; }
static void mora_sock_set_nonblock(mora_sock_t s) {
    int fl = fcntl(s, F_GETFL, 0);
    if (fl >= 0) (void)fcntl(s, F_SETFL, fl | O_NONBLOCK);
}
static MoraRtMutex g_mora_http_init_lock = MORA_RT_MUTEX_INIT;

static void mora_sock_init_once(void) {
    mora_rt_mutex_lock(&g_mora_http_init_lock);
    static bool initialized = false;
    if (!initialized) {
        signal(SIGPIPE, SIG_IGN);
        initialized = true;
    }
    mora_rt_mutex_unlock(&g_mora_http_init_lock);
}
#endif

typedef struct {
    mora_sock_t fd;
    char *rbuf;
    size_t rlen;
    size_t rcap;
    time_t last_active;
} MoraHttpClient;

#define MORA_HTTP_IDLE_SECS 30

static void mora_http_client_close(MoraHttpClient *c) {
    if (mora_sock_valid(c->fd)) {
        mora_sock_close(c->fd);
        c->fd = MORA_INVALID_SOCK;
    }
    free(c->rbuf);
    c->rbuf = NULL;
    c->rlen = 0;
    c->rcap = 0;
}

static bool mora_http_write_all(mora_sock_t fd, const char *data, size_t len) {
    size_t sent = 0;
    while (sent < len) {
        size_t rem = len - sent;
        if (rem > 65536u) rem = 65536u;
#if defined(_WIN32)
        mora_sock_io_t n = send(fd, data + sent, (int)rem, 0);
#else
        mora_sock_io_t n = send(fd, data + sent, rem, 0);
#endif
        if (n > 0) {
            sent += (size_t)n;
            continue;
        }
        if (n < 0 && mora_sock_eintr()) continue;
        if (n < 0 && mora_sock_would_block()) {
            MoraPollFd pfd;
            pfd.fd = fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            if (mora_sock_poll(&pfd, 1, 5000) <= 0) return false;
            continue;
        }
        return false;
    }
    return true;
}

/* Scopes of dispatches that handed off to an SSE stream stay deferred until
   every writer and spawned producer has finished. */
static MoraRtMutex g_mora_req_deferred_lock = MORA_RT_MUTEX_INIT;
static MoraReqScope *g_mora_req_deferred = NULL;
static long g_mora_sse_writers_active = 0;

static void mora_sse_writer_inc(void) {
    mora_rt_mutex_lock(&g_mora_req_deferred_lock);
    g_mora_sse_writers_active++;
    mora_rt_mutex_unlock(&g_mora_req_deferred_lock);
}

static void mora_sse_writer_dec(void) {
    mora_rt_mutex_lock(&g_mora_req_deferred_lock);
    g_mora_sse_writers_active--;
    mora_rt_mutex_unlock(&g_mora_req_deferred_lock);
}

static void mora_req_maybe_reclaim_deferred(void) {
    MoraReqScope *pending = NULL;
    mora_rt_mutex_lock(&g_mora_req_deferred_lock);
    if (g_mora_sse_writers_active == 0 && mora_spawn_active_count() == 0) {
        pending = g_mora_req_deferred;
        g_mora_req_deferred = NULL;
    }
    mora_rt_mutex_unlock(&g_mora_req_deferred_lock);
    while (pending) {
        MoraReqScope *next = pending->next_deferred;
        mora_req_scope_free(pending);
        pending = next;
    }
}

#ifdef MORA_HAS_CONC
typedef struct {
    uint64_t id;
    MoraChan *ch;
} MoraSseRespSlot;

static MoraRtMutex g_mora_sse_resp_lock = MORA_RT_MUTEX_INIT;
static MoraSseRespSlot g_mora_sse_resp_slots[128];
static uint64_t g_mora_sse_resp_next_id = 1u;

static uint64_t mora_sse_resp_register(MoraChan *ch) {
    mora_rt_mutex_lock(&g_mora_sse_resp_lock);
    uint64_t id = g_mora_sse_resp_next_id++;
    if (g_mora_sse_resp_next_id == 0u) g_mora_sse_resp_next_id = 1u;
    for (size_t i = 0u; i < 128u; i++) {
        if (g_mora_sse_resp_slots[i].id == 0u) {
            g_mora_sse_resp_slots[i].id = id;
            g_mora_sse_resp_slots[i].ch = ch;
            mora_rt_mutex_unlock(&g_mora_sse_resp_lock);
            return id;
        }
    }
    mora_rt_mutex_unlock(&g_mora_sse_resp_lock);
    return 0u;
}

static MoraChan *mora_sse_resp_take(uint64_t id) {
    if (id == 0u) return NULL;
    mora_rt_mutex_lock(&g_mora_sse_resp_lock);
    for (size_t i = 0u; i < 128u; i++) {
        if (g_mora_sse_resp_slots[i].id == id) {
            MoraChan *ch = g_mora_sse_resp_slots[i].ch;
            g_mora_sse_resp_slots[i].id = 0u;
            g_mora_sse_resp_slots[i].ch = NULL;
            mora_rt_mutex_unlock(&g_mora_sse_resp_lock);
            return ch;
        }
    }
    mora_rt_mutex_unlock(&g_mora_sse_resp_lock);
    return NULL;
}

static MoraHttpResponse mora_http_sse_response(
    MoraArena *a,
    MoraChan *ch,
    int64_t status,
    MoraMap headers,
    bool has_headers
) {
    MoraMap out_hdrs = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    if (has_headers && headers.buf) {
        size_t hn = headers.buf->len;
        const char **hk = (const char **)headers.buf->keys;
        const char **hv = (const char **)headers.buf->vals;
        for (size_t i = 0u; i < hn; i++) {
            const char *k = hk[i] ? hk[i] : "";
            const char *v = hv[i] ? hv[i] : "";
            mora_map_set_raw(&out_hdrs, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k, &v, NULL);
        }
    }
    uint64_t sid = mora_sse_resp_register(ch);
    char sid_buf[32];
    snprintf(sid_buf, sizeof(sid_buf), "%llu", (unsigned long long)sid);
    size_t slen = strlen(sid_buf);
    char *sid_copy = (char *)mora_arena_alloc(a, slen + 1u);
    memcpy(sid_copy, sid_buf, slen + 1u);
    const char *skey = "__mora_sse_stream_id";
    const char *sval = sid_copy;
    mora_map_set_raw(&out_hdrs, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &skey, &sval, NULL);
    return mora_http_make_response(status, "text/event-stream", "", out_hdrs, true);
}


typedef struct {
    mora_sock_t fd;
    MoraChan *ch;
    char *init_hdr;
    size_t init_hdr_len;
} MoraSseWriterCtx;

static void mora_sse_push_sanitized_line(MoraStrBuf *sb, const char *prefix, const char *val) {
    if (!val || !val[0]) return;
    mora_sb_push_str(sb, prefix);
    for (const char *p = val; *p; p++) {
        if (*p != '\r' && *p != '\n') {
            mora_sb_push_bytes(sb, p, 1u);
        }
    }
    mora_sb_push_str(sb, "\n");
}

static void mora_http_sse_writer_run(MoraSseWriterCtx *ctx) {
    if (!ctx) return;
    bool ok = ctx->init_hdr && mora_http_write_all(ctx->fd, ctx->init_hdr, ctx->init_hdr_len);
    if (ok && ctx->ch) {
        MoraMap ev_map = {NULL};
        while (mora_chan_recv(ctx->ch, &ev_map, false, 0LL, false)) {
            const char *ev_name = NULL;
            const char *ev_id = NULL;
            const char *ev_data = "";
            if (ev_map.buf) {
                const char **ks = (const char **)ev_map.buf->keys;
                const char **vs = (const char **)ev_map.buf->vals;
                for (size_t i = 0u; i < ev_map.buf->len; i++) {
                    const char *k = ks[i] ? ks[i] : "";
                    const char *v = vs[i] ? vs[i] : "";
                    if (strcmp(k, "event") == 0) ev_name = v;
                    else if (strcmp(k, "id") == 0) ev_id = v;
                    else if (strcmp(k, "data") == 0) ev_data = v;
                }
            }
            MoraStrBuf frame;
            mora_sb_init(&frame);
            mora_sse_push_sanitized_line(&frame, "event: ", ev_name);
            mora_sse_push_sanitized_line(&frame, "id: ", ev_id);
            const char *p = ev_data ? ev_data : "";
            for (;;) {
                const char *nl = strchr(p, '\n');
                size_t llen = nl ? (size_t)(nl - p) : strlen(p);
                if (llen > 0u && p[llen - 1u] == '\r') llen--;
                mora_sb_push_str(&frame, "data: ");
                if (llen > 0u) mora_sb_push_bytes(&frame, p, llen);
                mora_sb_push_str(&frame, "\n");
                if (!nl) break;
                p = nl + 1;
            }
            mora_sb_push_str(&frame, "\n");

            MoraStrBuf chunk;
            mora_sb_init(&chunk);
            char hex_hdr[32];
            snprintf(hex_hdr, sizeof(hex_hdr), "%zx\r\n", frame.len);
            mora_sb_push_str(&chunk, hex_hdr);
            if (frame.len > 0u && frame.buf) mora_sb_push_bytes(&chunk, frame.buf, frame.len);
            mora_sb_push_str(&chunk, "\r\n");
            bool sent = chunk.buf && mora_http_write_all(ctx->fd, chunk.buf, chunk.len);
            free(frame.buf);
            free(chunk.buf);
            if (!sent) {
                mora_chan_close(ctx->ch);
                ok = false;
                break;
            }
        }
        if (ok) {
            (void)mora_http_write_all(ctx->fd, "0\r\n\r\n", 5u);
        }
    }
    if (mora_sock_valid(ctx->fd)) mora_sock_close(ctx->fd);
    free(ctx->init_hdr);
    free(ctx);
    mora_sse_writer_dec();
    mora_req_maybe_reclaim_deferred();
}

#if defined(_WIN32)
static unsigned __stdcall mora_sse_writer_win_entry(void *arg) {
    mora_http_sse_writer_run((MoraSseWriterCtx *)arg);
    return 0u;
}
#else
static void *mora_sse_writer_posix_entry(void *arg) {
    mora_http_sse_writer_run((MoraSseWriterCtx *)arg);
    return NULL;
}
#endif
#endif

static void mora_http_send_simple(mora_sock_t fd, int64_t status, const char *body, bool keep_alive) {
    const char *b = body ? body : "";
    size_t blen = strlen(b);
    MoraStrBuf sb;
    mora_sb_init(&sb);
    char hdr[256];
    snprintf(
        hdr,
        sizeof(hdr),
        "HTTP/1.1 %lld %s\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: %zu\r\nConnection: %s\r\n\r\n",
        (long long)status,
        mora_http_status_reason(status),
        blen,
        keep_alive ? "keep-alive" : "close"
    );
    mora_sb_push_str(&sb, hdr);
    if (blen > 0) mora_sb_push_bytes(&sb, b, blen);
    if (sb.buf) {
        (void)mora_http_write_all(fd, sb.buf, sb.len);
        free(sb.buf);
    }
}

static char *mora_http_arena_lower_trim(MoraArena *a, const char *s, size_t n) {
    while (n > 0 && (*s == ' ' || *s == '\t')) { s++; n--; }
    while (n > 0 && (s[n - 1] == ' ' || s[n - 1] == '\t')) n--;
    char *out = (char *)mora_arena_alloc(a, n + 1u);
    for (size_t i = 0; i < n; i++) {
        unsigned char ch = (unsigned char)s[i];
        out[i] = (ch >= 'A' && ch <= 'Z') ? (char)(ch + 32u) : (char)ch;
    }
    out[n] = '\0';
    return out;
}

static char *mora_http_arena_trim(MoraArena *a, const char *s, size_t n) {
    while (n > 0 && (*s == ' ' || *s == '\t')) { s++; n--; }
    while (n > 0 && (s[n - 1] == ' ' || s[n - 1] == '\t')) n--;
    char *out = (char *)mora_arena_alloc(a, n + 1u);
    if (n > 0) memcpy(out, s, n);
    out[n] = '\0';
    return out;
}

static char *mora_http_arena_slice(MoraArena *a, const char *s, size_t n) {
    char *out = (char *)mora_arena_alloc(a, n + 1u);
    if (n > 0) memcpy(out, s, n);
    out[n] = '\0';
    return out;
}

static bool mora_http_find_hdr_end(const char *buf, size_t len, size_t *out_end) {
    if (len < 4u) return false;
    for (size_t i = 0; i + 3u < len; i++) {
        if (buf[i] == '\r' && buf[i + 1u] == '\n' && buf[i + 2u] == '\r' && buf[i + 3u] == '\n') {
            *out_end = i + 4u;
            return true;
        }
    }
    return false;
}

/* Returns: 0 = need more data, 1 = processed request (stay open if *keep_alive), -1 = error/close. */
static int mora_http_try_dispatch_client_impl(
    MoraArenaPool *pool,
    MoraHttpClient *c,
    MoraHttpHandlerFn handler,
    bool *keep_alive_out
) {
    *keep_alive_out = false;
    size_t hdr_end = 0;
    if (!mora_http_find_hdr_end(c->rbuf, c->rlen, &hdr_end)) {
        if (c->rlen > MORA_HTTP_MAX_HEADER_BYTES) {
            mora_http_send_simple(c->fd, 400, "Bad Request: header too large", false);
            return -1;
        }
        return 0;
    }
    if (hdr_end > MORA_HTTP_MAX_HEADER_BYTES) {
        mora_http_send_simple(c->fd, 400, "Bad Request: header too large", false);
        return -1;
    }

    const char *hdr = c->rbuf;
    const char *line_end = NULL;
    for (size_t i = 0; i + 1u < hdr_end; i++) {
        if (hdr[i] == '\r' && hdr[i + 1u] == '\n') {
            line_end = hdr + i;
            break;
        }
    }
    if (!line_end || line_end == hdr) {
        mora_http_send_simple(c->fd, 400, "Bad Request: empty request line", false);
        return -1;
    }

    /* Parse METHOD TARGET PROTO */
    const char *p = hdr;
    while (p < line_end && (*p == ' ' || *p == '\t')) p++;
    const char *m_start = p;
    while (p < line_end && *p != ' ' && *p != '\t') p++;
    size_t m_len = (size_t)(p - m_start);
    while (p < line_end && (*p == ' ' || *p == '\t')) p++;
    const char *t_start = p;
    while (p < line_end && *p != ' ' && *p != '\t') p++;
    size_t t_len = (size_t)(p - t_start);
    while (p < line_end && (*p == ' ' || *p == '\t')) p++;
    const char *pr_start = p;
    size_t pr_len = (size_t)(line_end - pr_start);
    if (m_len == 0 || t_len == 0) {
        mora_http_send_simple(c->fd, 400, "Bad Request: malformed request line", false);
        return -1;
    }

    bool is_http_10 = (pr_len == 8 && memcmp(pr_start, "HTTP/1.0", 8) == 0);
    bool has_close = false;
    bool has_keep_alive = false;
    bool has_cl = false;
    size_t content_len = 0;

    MoraMap headers_map = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    const char *cur = line_end + 2;
    const char *hdr_limit = hdr + hdr_end - 2;
    while (cur < hdr_limit) {
        const char *nl = cur;
        while (nl + 1 < hdr_limit && !(nl[0] == '\r' && nl[1] == '\n')) nl++;
        if (nl == hdr_limit && nl + 1 < hdr_limit + 2 && nl[0] == '\r' && nl[1] == '\n') {
            /* nl points at CRLF */
        }
        size_t llen = (size_t)(nl - cur);
        if (llen > 0) {
            const char *colon = (const char *)memchr(cur, ':', llen);
            if (colon) {
                const char *k = mora_http_arena_lower_trim(&g_mora_sys_arena, cur, (size_t)(colon - cur));
                const char *v = mora_http_arena_trim(&g_mora_sys_arena, colon + 1, (size_t)((cur + llen) - (colon + 1)));
                if (strcmp(k, "transfer-encoding") == 0) {
                    mora_http_send_simple(c->fd, 501, "Not Implemented: Transfer-Encoding not supported", false);
                    return -1;
                } else if (strcmp(k, "content-length") == 0) {
                    if (has_cl) {
                        mora_http_send_simple(c->fd, 400, "Bad Request: duplicate Content-Length", false);
                        return -1;
                    }
                    has_cl = true;
                    char *endp = NULL;
                    unsigned long long cl = strtoull(v, &endp, 10);
                    if (endp == v || *endp != '\0' || cl > (unsigned long long)MORA_HTTP_MAX_BODY_BYTES) {
                        mora_http_send_simple(c->fd, 400, "Bad Request: invalid Content-Length", false);
                        return -1;
                    }
                    content_len = (size_t)cl;
                } else if (strcmp(k, "connection") == 0) {
                    if (mora_ascii_ieq(v, "close") || strstr(v, "close") != NULL) has_close = true;
                    if (mora_ascii_ieq(v, "keep-alive") || strstr(v, "keep-alive") != NULL) has_keep_alive = true;
                }
                mora_map_set_raw(
                    &headers_map,
                    MORA_KEY_STR,
                    sizeof(const char *),
                    sizeof(const char *),
                    &k,
                    &v,
                    NULL
                );
            }
        }
        cur = (nl + 2 <= hdr_limit) ? (nl + 2) : hdr_limit;
    }

    if (c->rlen < hdr_end + content_len) {
        return 0;
    }

    bool keep_alive = !has_close && (!is_http_10 || has_keep_alive);
    *keep_alive_out = keep_alive;

    const char *qmark = (const char *)memchr(t_start, '?', t_len);
    size_t path_len = qmark ? (size_t)(qmark - t_start) : t_len;
    size_t query_len = qmark ? (t_len - path_len - 1u) : 0u;
    const char *query_ptr = qmark ? (qmark + 1) : "";

    MoraHttpRequest req;
    req.f_method = mora_http_arena_slice(&g_mora_sys_arena, m_start, m_len);
    req.f_path = mora_http_arena_slice(&g_mora_sys_arena, t_start, path_len);
    req.f_query = mora_http_arena_slice(&g_mora_sys_arena, query_ptr, query_len);
    req.f_body = mora_http_arena_slice(&g_mora_sys_arena, c->rbuf + hdr_end, content_len);
    req.f_headers = headers_map;

    size_t consumed = hdr_end + content_len;
    size_t rem = c->rlen - consumed;
    if (rem > 0) memmove(c->rbuf, c->rbuf + consumed, rem);
    c->rlen = rem;

    MoraMark req_mark = mora_arena_mark(mora_pool_get(pool, 0));
    MoraHttpResponse resp;
#ifdef MORA_HAS_JSON_CATCH
    // A failed json.parse inside the handler answers 400 instead of exiting the server.
    jmp_buf json_outer_jmp;
    bool json_outer_catch = g_mora_json_catch;
    memcpy(&json_outer_jmp, &g_mora_json_jmp, sizeof(jmp_buf));
    g_mora_json_catch = true;
    if (setjmp(g_mora_json_jmp) == 0) {
        resp = handler(pool, req);
    } else {
        resp = mora_http_json_error_response(pool, g_mora_json_err_msg);
    }
    g_mora_json_catch = json_outer_catch;
    memcpy(&g_mora_json_jmp, &json_outer_jmp, sizeof(jmp_buf));
#else
    resp = handler(pool, req);
#endif

#ifdef MORA_HAS_CONC
    if (resp.f_headers.buf) {
        const char *sid_val = NULL;
        size_t hn = resp.f_headers.buf->len;
        const char **hk = (const char **)resp.f_headers.buf->keys;
        const char **hv = (const char **)resp.f_headers.buf->vals;
        for (size_t i = 0u; i < hn; i++) {
            if (hk[i] && strcmp(hk[i], "__mora_sse_stream_id") == 0) {
                sid_val = hv[i];
                break;
            }
        }
        if (sid_val && sid_val[0]) {
            uint64_t sid = (uint64_t)strtoull(sid_val, NULL, 10);
            MoraChan *sse_ch = mora_sse_resp_take(sid);
            if (sse_ch) {
                MoraStrBuf hsb;
                mora_sb_init(&hsb);
                char sl[128];
                snprintf(
                    sl,
                    sizeof(sl),
                    "HTTP/1.1 %lld %s\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n",
                    (long long)resp.f_status,
                    mora_http_status_reason(resp.f_status)
                );
                mora_sb_push_str(&hsb, sl);
                for (size_t i = 0u; i < hn; i++) {
                    const char *k = hk[i] ? hk[i] : "";
                    const char *v = hv[i] ? hv[i] : "";
                    if (strcmp(k, "__mora_sse_stream_id") == 0 ||
                        mora_ascii_ieq(k, "content-length") ||
                        mora_ascii_ieq(k, "transfer-encoding") ||
                        mora_ascii_ieq(k, "connection") ||
                        mora_ascii_ieq(k, "content-type") ||
                        mora_ascii_ieq(k, "cache-control")) {
                        continue;
                    }
                    mora_sb_push_str(&hsb, k);
                    mora_sb_push_str(&hsb, ": ");
                    mora_sb_push_str(&hsb, v);
                    mora_sb_push_str(&hsb, "\r\n");
                }
                mora_sb_push_str(&hsb, "\r\n");

                MoraSseWriterCtx *wctx = (MoraSseWriterCtx *)malloc(sizeof(MoraSseWriterCtx));
                if (!wctx) {
                    free(hsb.buf);
                    mora_chan_close(sse_ch);
                    mora_arena_reset(mora_pool_get(pool, 0), req_mark);
                    return -1;
                }
                wctx->fd = c->fd;
                wctx->ch = sse_ch;
                wctx->init_hdr = hsb.buf;
                wctx->init_hdr_len = hsb.len;
                c->fd = MORA_INVALID_SOCK;
                free(c->rbuf);
                c->rbuf = NULL;
                c->rlen = 0u;
                c->rcap = 0u;

                mora_sse_writer_inc();
#if defined(_WIN32)
                uintptr_t h = _beginthreadex(NULL, 0, mora_sse_writer_win_entry, wctx, 0, NULL);
                if (h) CloseHandle((HANDLE)h);
                else {
                    mora_sock_close(wctx->fd);
                    mora_chan_close(sse_ch);
                    free(wctx->init_hdr);
                    free(wctx);
                    mora_sse_writer_dec();
                }
#else
                pthread_t th;
                if (pthread_create(&th, NULL, mora_sse_writer_posix_entry, wctx) == 0) {
                    pthread_detach(th);
                } else {
                    mora_sock_close(wctx->fd);
                    mora_chan_close(sse_ch);
                    free(wctx->init_hdr);
                    free(wctx);
                    mora_sse_writer_dec();
                }
#endif
                mora_arena_reset(mora_pool_get(pool, 0), req_mark);
                return 2;
            }
        }
    }
#endif

    const char *resp_body = resp.f_body ? resp.f_body : "";
    size_t body_len = strlen(resp_body);
    const char *raw_ct = (resp.f_content_type && resp.f_content_type[0])
        ? resp.f_content_type
        : "text/plain; charset=utf-8";
    const char *ct = (strchr(raw_ct, '\r') || strchr(raw_ct, '\n'))
        ? "text/plain; charset=utf-8"
        : raw_ct;

    MoraStrBuf sb;
    mora_sb_init(&sb);
    char status_line[128];
    snprintf(
        status_line,
        sizeof(status_line),
        "HTTP/1.1 %lld %s\r\n",
        (long long)resp.f_status,
        mora_http_status_reason(resp.f_status)
    );
    mora_sb_push_str(&sb, status_line);
    mora_sb_push_str(&sb, "Content-Type: ");
    mora_sb_push_str(&sb, ct);
    mora_sb_push_str(&sb, "\r\nContent-Length: ");
    char clbuf[32];
    snprintf(clbuf, sizeof(clbuf), "%zu", body_len);
    mora_sb_push_str(&sb, clbuf);
    mora_sb_push_str(&sb, "\r\nConnection: ");
    mora_sb_push_str(&sb, keep_alive ? "keep-alive\r\n" : "close\r\n");

    if (resp.f_headers.buf) {
        size_t hn = resp.f_headers.buf->len;
        const char **hk = (const char **)resp.f_headers.buf->keys;
        const char **hv = (const char **)resp.f_headers.buf->vals;
        for (size_t i = 0; i < hn; i++) {
            const char *k = hk[i] ? hk[i] : "";
            const char *v = hv[i] ? hv[i] : "";
            if (mora_ascii_ieq(k, "content-length") ||
                mora_ascii_ieq(k, "transfer-encoding") ||
                mora_ascii_ieq(k, "connection") ||
                mora_ascii_ieq(k, "content-type")) {
                continue;
            }
            for (const char *line = v; *line;) {
                const char *nl = strchr(line, '\n');
                size_t ll = nl ? (size_t)(nl - line) : strlen(line);
                if (ll > 0u) {
                    mora_sb_push_str(&sb, k);
                    mora_sb_push_str(&sb, ": ");
                    mora_sb_push_bytes(&sb, line, ll);
                    mora_sb_push_str(&sb, "\r\n");
                }
                line = nl ? nl + 1 : line + ll;
            }
        }
    }
    mora_sb_push_str(&sb, "\r\n");
    if (body_len > 0) mora_sb_push_bytes(&sb, resp_body, body_len);

    bool ok = sb.buf ? mora_http_write_all(c->fd, sb.buf, sb.len) : false;
    free(sb.buf);
    mora_arena_reset(mora_pool_get(pool, 0), req_mark);
    return ok ? 1 : -1;
}

/* Runs one dispatch inside a request scope so synchronous requests release
   their allocations when done, even while SSE streams stay live. A dispatch
   that hands off to a stream (rc == 2) defers its scope until every writer
   and spawned producer has finished. */
static int mora_http_try_dispatch_client(
    MoraArenaPool *pool,
    MoraHttpClient *c,
    MoraHttpHandlerFn handler,
    bool *keep_alive_out
) {
    /* An export scope lives as long as its server thread, so requests still get their own. */
    MoraReqScope *outer = g_mora_req_scope;
    if (outer && !outer->exported) {
        return mora_http_try_dispatch_client_impl(pool, c, handler, keep_alive_out);
    }
    MoraReqScope *scope = mora_req_scope_new();
    g_mora_req_scope = scope;
    int rc = mora_http_try_dispatch_client_impl(pool, c, handler, keep_alive_out);
    g_mora_req_scope = outer;
    if (rc == 2) {
        mora_rt_mutex_lock(&g_mora_req_deferred_lock);
        scope->next_deferred = g_mora_req_deferred;
        g_mora_req_deferred = scope;
        mora_rt_mutex_unlock(&g_mora_req_deferred_lock);
    } else {
        mora_req_scope_free(scope);
    }
    mora_req_maybe_reclaim_deferred();
    return rc;
}

static mora_sock_t mora_http_listen_tcp(const char *addr) {
    mora_sock_init_once();
    const char *raw = addr ? addr : "127.0.0.1:8080";
    char host[256];
    char port[32];
    if (raw[0] == '[') {
        const char *rb = strchr(raw, ']');
        if (!rb || rb[1] != ':') {
            fprintf(stderr, "error[E0401]: alamat IPv6 http.serve tidak valid: '%s'\n", raw);
            exit(1);
        }
        size_t hlen = (size_t)(rb - (raw + 1));
        if (hlen >= sizeof(host)) hlen = sizeof(host) - 1u;
        memcpy(host, raw + 1, hlen);
        host[hlen] = '\0';
        snprintf(port, sizeof(port), "%s", rb + 2);
    } else {
        const char *colon = strrchr(raw, ':');
        if (!colon || colon[1] == '\0') {
            fprintf(stderr, "error[E0401]: alamat http.serve harus berformat host:port, ditemukan '%s'\n", raw);
            exit(1);
        }
        size_t hlen = (size_t)(colon - raw);
        if (hlen == 0) {
            snprintf(host, sizeof(host), "0.0.0.0");
        } else {
            if (hlen >= sizeof(host)) hlen = sizeof(host) - 1u;
            memcpy(host, raw, hlen);
            host[hlen] = '\0';
        }
        snprintf(port, sizeof(port), "%s", colon + 1);
    }

    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_PASSIVE;
    struct addrinfo *res = NULL;
    int gai = getaddrinfo(host, port, &hints, &res);
    if (gai != 0 || !res) {
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal resolve alamat '%s': %s\n", raw, gai_strerrorA(gai));
#else
        fprintf(stderr, "error[E0401]: gagal resolve alamat '%s': %s\n", raw, gai_strerror(gai));
#endif
        exit(1);
    }

    mora_sock_t listen_fd = MORA_INVALID_SOCK;
    for (struct addrinfo *rp = res; rp != NULL; rp = rp->ai_next) {
        mora_sock_t fd = socket(rp->ai_family, rp->ai_socktype, rp->ai_protocol);
        if (!mora_sock_valid(fd)) continue;
        int opt = 1;
        (void)setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, (const char *)&opt, sizeof(opt));
#if defined(_WIN32)
        int alen = (int)rp->ai_addrlen;
#else
        socklen_t alen = rp->ai_addrlen;
#endif
        if (bind(fd, rp->ai_addr, alen) == 0 && listen(fd, 1024) == 0) {
            listen_fd = fd;
            break;
        }
        mora_sock_close(fd);
    }
    freeaddrinfo(res);
    if (!mora_sock_valid(listen_fd)) {
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal bind TCP di '%s': Win32 socket error %d\n", raw, WSAGetLastError());
#else
        fprintf(stderr, "error[E0401]: gagal bind TCP di '%s': %s\n", raw, strerror(errno));
#endif
        exit(1);
    }
    mora_sock_set_nonblock(listen_fd);
    return listen_fd;
}

static void mora_http_loop(MoraArenaPool *pool, mora_sock_t listen_fd, MoraHttpHandlerFn handler) {
    MoraHttpClient clients[MORA_HTTP_MAX_CLIENTS];
    for (int i = 0; i < MORA_HTTP_MAX_CLIENTS; i++) {
        clients[i].fd = MORA_INVALID_SOCK;
        clients[i].rbuf = NULL;
        clients[i].rlen = 0;
        clients[i].rcap = 0;
    }

    MoraPollFd pfds[MORA_HTTP_MAX_CLIENTS + 1];
    int slot_idx[MORA_HTTP_MAX_CLIENTS + 1];

    for (;;) {
        MoraNfds nfds = 0;
        pfds[nfds].fd = listen_fd;
        pfds[nfds].events = POLLIN;
        pfds[nfds].revents = 0;
        slot_idx[nfds] = -1;
        nfds++;

        for (int i = 0; i < MORA_HTTP_MAX_CLIENTS; i++) {
            if (mora_sock_valid(clients[i].fd)) {
                pfds[nfds].fd = clients[i].fd;
                pfds[nfds].events = POLLIN;
                pfds[nfds].revents = 0;
                slot_idx[nfds] = i;
                nfds++;
            }
        }

        int prc = mora_sock_poll(pfds, nfds, 1000);
        if (prc < 0) {
            if (mora_sock_eintr()) continue;
            break;
        }

        if (pfds[0].revents & POLLIN) {
            for (;;) {
                mora_sock_t cfd = accept(listen_fd, NULL, NULL);
                if (!mora_sock_valid(cfd)) {
                    if (mora_sock_would_block() || mora_sock_eintr()) break;
                    break;
                }
                int slot = -1;
                for (int i = 0; i < MORA_HTTP_MAX_CLIENTS; i++) {
                    if (!mora_sock_valid(clients[i].fd)) { slot = i; break; }
                }
                if (slot < 0) {
                    mora_sock_close(cfd);
                    continue;
                }
                mora_sock_set_nonblock(cfd);
                int nodelay = 1;
                (void)setsockopt(cfd, IPPROTO_TCP, TCP_NODELAY, (const char *)&nodelay, sizeof(nodelay));
                clients[slot].fd = cfd;
                clients[slot].rlen = 0;
                clients[slot].last_active = time(NULL);
                /* One per wakeup: draining here lets one loop take a burst while its siblings idle. */
                break;
            }
        }

        for (MoraNfds k = 1; k < nfds; k++) {
            int i = slot_idx[k];
            if (i < 0 || !mora_sock_valid(clients[i].fd)) continue;
            short rev = pfds[k].revents;
            if (rev & (POLLERR | POLLNVAL)) {
                mora_http_client_close(&clients[i]);
                continue;
            }
            if (rev & (POLLIN | POLLHUP)) {
                bool closed = false;
                char tmp[4096];
                for (;;) {
#if defined(_WIN32)
                    mora_sock_io_t n = recv(clients[i].fd, tmp, (int)sizeof(tmp), 0);
#else
                    mora_sock_io_t n = recv(clients[i].fd, tmp, sizeof(tmp), 0);
#endif
                    if (n > 0) {
                        clients[i].last_active = time(NULL);
                        size_t need = clients[i].rlen + (size_t)n;
                        if (need > clients[i].rcap) {
                            size_t nc = clients[i].rcap == 0 ? 4096u : clients[i].rcap * 2u;
                            while (nc < need) nc *= 2u;
                            char *nb = (char *)realloc(clients[i].rbuf, nc);
                            if (!nb) {
                                mora_http_client_close(&clients[i]);
                                closed = true;
                                break;
                            }
                            clients[i].rbuf = nb;
                            clients[i].rcap = nc;
                        }
                        memcpy(clients[i].rbuf + clients[i].rlen, tmp, (size_t)n);
                        clients[i].rlen = need;
                    } else if (n == 0) {
                        closed = true;
                        break;
                    } else {
                        if (mora_sock_eintr()) continue;
                        if (mora_sock_would_block()) break;
                        closed = true;
                        break;
                    }
                }
                if (mora_sock_valid(clients[i].fd) && clients[i].rlen > 0) {
                    for (;;) {
                        bool ka = false;
                        int drc = mora_http_try_dispatch_client(pool, &clients[i], handler, &ka);
                        if (drc < 0) {
                            mora_http_client_close(&clients[i]);
                            closed = true;
                            break;
                        }
                        if (drc == 0) break;
                        if (drc == 2) {
                            closed = false;
                            break;
                        }
                        if (!ka) {
                            mora_http_client_close(&clients[i]);
                            closed = true;
                            break;
                        }
                        if (clients[i].rlen == 0) break;
                    }
                }
                if (closed && mora_sock_valid(clients[i].fd)) {
                    mora_http_client_close(&clients[i]);
                }
            }
        }

        // Drop idle and slow-loris sockets so they cannot hold all client slots.
        time_t now = time(NULL);
        for (int i = 0; i < MORA_HTTP_MAX_CLIENTS; i++) {
            if (mora_sock_valid(clients[i].fd) && now - clients[i].last_active > MORA_HTTP_IDLE_SECS) {
                mora_http_client_close(&clients[i]);
            }
        }
    }

    for (int i = 0; i < MORA_HTTP_MAX_CLIENTS; i++) {
        mora_http_client_close(&clients[i]);
    }
}

#define MORA_HTTP_MAX_WORKERS 64

typedef struct {
    mora_sock_t listen_fd;
    MoraHttpHandlerFn handler;
} MoraHttpWorkerArgs;

static void mora_http_worker_main(MoraHttpWorkerArgs *args) {
    MoraArenaPool pool;
    memset(&pool, 0, sizeof(pool));
    mora_http_loop(&pool, args->listen_fd, args->handler);
    mora_pool_free(&pool);
}

#if defined(_WIN32)
static unsigned __stdcall mora_http_worker_entry(void *p) {
    mora_http_worker_main((MoraHttpWorkerArgs *)p);
    return 0;
}
#else
static void *mora_http_worker_entry(void *p) {
    mora_http_worker_main((MoraHttpWorkerArgs *)p);
    return NULL;
}
#endif

// workers > 1 runs that many independent event loops sharing one listener; a connection stays on the loop that accepted it.
static void mora_http_serve_raw(
    MoraArenaPool *pool,
    const char *addr,
    MoraHttpHandlerFn handler,
    int64_t workers
) {
    mora_sock_t listen_fd = mora_http_listen_tcp(addr);
    static MoraHttpWorkerArgs args;
    args.listen_fd = listen_fd;
    args.handler = handler;
    int64_t extra = (workers > MORA_HTTP_MAX_WORKERS ? MORA_HTTP_MAX_WORKERS : workers) - 1;
    for (int64_t i = 0; i < extra; i++) {
#if defined(_WIN32)
        uintptr_t h = _beginthreadex(NULL, 0, mora_http_worker_entry, &args, 0, NULL);
        if (h) CloseHandle((HANDLE)h);
#else
        pthread_t th;
        if (pthread_create(&th, NULL, mora_http_worker_entry, &args) == 0) pthread_detach(th);
#endif
    }
    mora_http_loop(pool, listen_fd, handler);
    mora_sock_close(listen_fd);
}

/* -------- Native AOT HTTP/HTTPS Client -------- */

#define MORA_HTTP_MAX_CLIENT_BODY_BYTES (64u * 1024u * 1024u)

static bool mora_http_starts_with_ci(const char *s, const char *prefix) {
    if (!s || !prefix) return false;
    while (*prefix) {
        unsigned char cs = (unsigned char)*s++;
        unsigned char cp = (unsigned char)*prefix++;
        if (cs >= 'A' && cs <= 'Z') cs += 32u;
        if (cp >= 'A' && cp <= 'Z') cp += 32u;
        if (cs != cp) return false;
    }
    return true;
}

static bool mora_http_looks_like_json(const char *body) {
    if (!body) return false;
    const char *p = body;
    while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
    return *p == '{' || *p == '[';
}

static void mora_http_validate_method(const char *method) {
    if (!method || !*method) {
        fprintf(stderr, "error[E0401]: method HTTP tidak boleh kosong\n");
        exit(1);
    }
    for (const char *p = method; *p; p++) {
        unsigned char c = (unsigned char)*p;
        if (c <= 32u || c >= 127u) {
            fprintf(stderr, "error[E0401]: method HTTP tidak valid: '%s'\n", method);
            exit(1);
        }
    }
}

static void mora_http_validate_headers(MoraMap headers, bool has_headers, bool *out_has_ct) {
    *out_has_ct = false;
    if (!has_headers || !headers.buf) return;
    size_t n = headers.buf->len;
    const char **keys = (const char **)headers.buf->keys;
    const char **vals = (const char **)headers.buf->vals;
    for (size_t i = 0u; i < n; i++) {
        const char *k = keys[i] ? keys[i] : "";
        const char *v = vals[i] ? vals[i] : "";
        if (!*k) {
            fprintf(stderr, "error[E0401]: nama header HTTP tidak boleh kosong\n");
            exit(1);
        }
        for (const char *p = k; *p; p++) {
            unsigned char c = (unsigned char)*p;
            if (c == '\r' || c == '\n' || c == ':' || c <= 32u || c >= 127u) {
                fprintf(stderr, "error[E0401]: nama header HTTP tidak valid: '%s'\n", k);
                exit(1);
            }
        }
        for (const char *p = v; *p; p++) {
            if (*p == '\r' || *p == '\n') {
                fprintf(stderr, "error[E0401]: nilai header HTTP mengandung newline tidak valid\n");
                exit(1);
            }
        }
        if (mora_ascii_ieq(k, "content-type")) {
            *out_has_ct = true;
        }
    }
}

static void mora_http_parse_url(
    const char *url,
    bool *out_is_https,
    char *host_out,
    size_t host_cap,
    char *port_out,
    size_t port_cap,
    char *host_hdr_out,
    size_t host_hdr_cap,
    char *target_out,
    size_t target_cap
) {
    const char *u = url ? url : "";
    const char *rest = NULL;
    if (mora_http_starts_with_ci(u, "https://")) {
        *out_is_https = true;
        rest = u + 8;
    } else if (mora_http_starts_with_ci(u, "http://")) {
        *out_is_https = false;
        rest = u + 7;
    } else {
        fprintf(stderr, "error[E0401]: URL HTTP harus diawali 'http://' atau 'https://': '%s'\n", u);
        exit(1);
    }

    const char *slash = strchr(rest, '/');
    const char *qmark = strchr(rest, '?');
    const char *auth_end = slash;
    if (qmark && (!auth_end || qmark < auth_end)) auth_end = qmark;
    size_t auth_len = auth_end ? (size_t)(auth_end - rest) : strlen(rest);
    if (auth_len == 0u) {
        fprintf(stderr, "error[E0401]: host URL HTTP tidak boleh kosong: '%s'\n", u);
        exit(1);
    }

    /* Strip optional userinfo@ if present inside authority */
    const char *at = (const char *)memchr(rest, '@', auth_len);
    const char *host_part = at ? (at + 1) : rest;
    size_t host_part_len = at ? (auth_len - (size_t)(at + 1 - rest)) : auth_len;

    const char *default_port = *out_is_https ? "443" : "80";
    if (host_part_len > 0u && host_part[0] == '[') {
        const char *rb = (const char *)memchr(host_part, ']', host_part_len);
        if (!rb) {
            fprintf(stderr, "error[E0401]: alamat host IPv6 URL HTTP tidak valid: '%s'\n", u);
            exit(1);
        }
        size_t hlen = (size_t)(rb - (host_part + 1));
        if (hlen == 0u || hlen >= host_cap) {
            fprintf(stderr, "error[E0401]: host IPv6 URL HTTP tidak valid: '%s'\n", u);
            exit(1);
        }
        memcpy(host_out, host_part + 1, hlen);
        host_out[hlen] = '\0';
        size_t rem_len = host_part_len - (size_t)((rb + 1) - host_part);
        if (rem_len > 0u) {
            if (rb[1] != ':' || rem_len <= 1u || rem_len >= port_cap) {
                fprintf(stderr, "error[E0401]: port URL HTTP tidak valid: '%s'\n", u);
                exit(1);
            }
            memcpy(port_out, rb + 2, rem_len - 1u);
            port_out[rem_len - 1u] = '\0';
        } else {
            snprintf(port_out, port_cap, "%s", default_port);
        }
    } else {
        const char *colon = (const char *)memchr(host_part, ':', host_part_len);
        size_t hlen = colon ? (size_t)(colon - host_part) : host_part_len;
        if (hlen == 0u || hlen >= host_cap) {
            fprintf(stderr, "error[E0401]: host URL HTTP tidak valid: '%s'\n", u);
            exit(1);
        }
        memcpy(host_out, host_part, hlen);
        host_out[hlen] = '\0';
        if (colon) {
            size_t plen = host_part_len - hlen - 1u;
            if (plen == 0u || plen >= port_cap) {
                fprintf(stderr, "error[E0401]: port URL HTTP tidak valid: '%s'\n", u);
                exit(1);
            }
            memcpy(port_out, colon + 1, plen);
            port_out[plen] = '\0';
        } else {
            snprintf(port_out, port_cap, "%s", default_port);
        }
    }

    size_t hdr_copy = host_part_len < host_hdr_cap - 1u ? host_part_len : host_hdr_cap - 1u;
    memcpy(host_hdr_out, host_part, hdr_copy);
    host_hdr_out[hdr_copy] = '\0';

    if (!auth_end) {
        snprintf(target_out, target_cap, "/");
    } else if (*auth_end == '?') {
        snprintf(target_out, target_cap, "/%s", auth_end);
    } else {
        snprintf(target_out, target_cap, "%s", auth_end);
    }
}

static mora_sock_t mora_http_client_connect_tcp(
    const char *host,
    const char *port,
    const char *url,
    int64_t deadline_ms
) {
    mora_sock_init_once();
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo *res = NULL;
    int gai = getaddrinfo(host, port, &hints, &res);
    if (gai != 0 || !res) {
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal resolve host HTTP '%s': %s\n", url, gai_strerrorA(gai));
#else
        fprintf(stderr, "error[E0401]: gagal resolve host HTTP '%s': %s\n", url, gai_strerror(gai));
#endif
        exit(1);
    }

    mora_sock_t sock = MORA_INVALID_SOCK;
    for (struct addrinfo *rp = res; rp != NULL; rp = rp->ai_next) {
        mora_sock_t fd = socket(rp->ai_family, rp->ai_socktype, rp->ai_protocol);
        if (!mora_sock_valid(fd)) continue;
        mora_sock_set_nonblock(fd);
#if defined(_WIN32)
        int alen = (int)rp->ai_addrlen;
#else
        socklen_t alen = rp->ai_addrlen;
#endif
        int rc = connect(fd, rp->ai_addr, alen);
        if (rc == 0) {
            sock = fd;
            break;
        }
        bool in_prog = mora_sock_would_block();
#if !defined(_WIN32)
        if (!in_prog && errno == EINPROGRESS) in_prog = true;
#endif
        if (in_prog) {
            int64_t rem = deadline_ms - mora_rt_now_ms();
            if (rem <= 0) {
                mora_sock_close(fd);
                freeaddrinfo(res);
                fprintf(stderr, "error[E0401]: timeout menghubungkan ke %s\n", url);
                exit(1);
            }
            MoraPollFd pfd;
            pfd.fd = fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            int prc = mora_sock_poll(&pfd, 1, (int)(rem > 60000LL ? 60000 : rem));
            if (prc > 0 && (pfd.revents & (POLLOUT | POLLERR | POLLHUP))) {
                int so_err = 0;
#if defined(_WIN32)
                int slen = (int)sizeof(so_err);
                if (getsockopt(fd, SOL_SOCKET, SO_ERROR, (char *)&so_err, &slen) == 0 && so_err == 0) {
                    sock = fd;
                    break;
                }
#else
                socklen_t slen = (socklen_t)sizeof(so_err);
                if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &slen) == 0 && so_err == 0) {
                    sock = fd;
                    break;
                }
#endif
            }
        }
        mora_sock_close(fd);
    }
    freeaddrinfo(res);
    if (!mora_sock_valid(sock)) {
        fprintf(stderr, "error[E0401]: gagal terhubung ke '%s'\n", url);
        exit(1);
    }
    return sock;
}

typedef struct {
    mora_sock_t fd;
    int64_t deadline_ms;
    const char *url;
} MoraPlainIoCtx;

static int mora_plain_io_write(void *ctx_p, const char *data, size_t len) {
    MoraPlainIoCtx *ctx = (MoraPlainIoCtx *)ctx_p;
    size_t sent = 0u;
    while (sent < len) {
        size_t rem_len = len - sent;
        if (rem_len > 65536u) rem_len = 65536u;
#if defined(_WIN32)
        mora_sock_io_t n = send(ctx->fd, data + sent, (int)rem_len, 0);
#else
        mora_sock_io_t n = send(ctx->fd, data + sent, rem_len, 0);
#endif
        if (n > 0) {
            sent += (size_t)n;
            continue;
        }
        if (n < 0 && mora_sock_eintr()) continue;
        if (n < 0 && mora_sock_would_block()) {
            int64_t rem = ctx->deadline_ms - mora_rt_now_ms();
            if (rem <= 0) return -2;
            MoraPollFd pfd;
            pfd.fd = ctx->fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            int prc = mora_sock_poll(&pfd, 1, (int)(rem > 60000LL ? 60000 : rem));
            if (prc == 0) return -2;
            if (prc < 0 && !mora_sock_eintr()) return -1;
            continue;
        }
        return -1;
    }
    return 0;
}

static int mora_plain_io_read(void *ctx_p, char *buf, size_t cap) {
    MoraPlainIoCtx *ctx = (MoraPlainIoCtx *)ctx_p;
    for (;;) {
#if defined(_WIN32)
        mora_sock_io_t n = recv(ctx->fd, buf, (int)cap, 0);
#else
        mora_sock_io_t n = recv(ctx->fd, buf, cap, 0);
#endif
        if (n > 0) return (int)n;
        if (n == 0) return 0;
        if (mora_sock_eintr()) continue;
        if (mora_sock_would_block()) {
            int64_t rem = ctx->deadline_ms - mora_rt_now_ms();
            if (rem <= 0) return -2;
            MoraPollFd pfd;
            pfd.fd = ctx->fd;
            pfd.events = POLLIN;
            pfd.revents = 0;
            int prc = mora_sock_poll(&pfd, 1, (int)(rem > 60000LL ? 60000 : rem));
            if (prc == 0) return -2;
            if (prc < 0 && !mora_sock_eintr()) return -1;
            continue;
        }
        return -1;
    }
}

static bool mora_http_decode_chunked(
    const char *src,
    size_t src_len,
    char **out_buf,
    size_t *out_len
) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    size_t pos = 0u;
    for (;;) {
        const char *crlf = NULL;
        for (size_t i = pos; i + 1u < src_len; i++) {
            if (src[i] == '\r' && src[i + 1u] == '\n') {
                crlf = src + i;
                break;
            }
        }
        if (!crlf) {
            free(sb.buf);
            return false;
        }
        size_t line_len = (size_t)(crlf - (src + pos));
        const char *semi = (const char *)memchr(src + pos, ';', line_len);
        size_t hex_len = semi ? (size_t)(semi - (src + pos)) : line_len;
        if (hex_len == 0u || hex_len > 16u) {
            free(sb.buf);
            return false;
        }
        char hexbuf[24];
        memcpy(hexbuf, src + pos, hex_len);
        hexbuf[hex_len] = '\0';
        char *endptr = NULL;
        unsigned long long chunk_len = strtoull(hexbuf, &endptr, 16);
        while (endptr && (*endptr == ' ' || *endptr == '\t')) endptr++;
        if (!endptr || *endptr != '\0') {
            free(sb.buf);
            return false;
        }
        pos = (size_t)((crlf + 2) - src);
        if (chunk_len == 0ULL) {
            break;
        }
        if (pos > src_len || chunk_len > (unsigned long long)(src_len - pos) || (src_len - pos - (size_t)chunk_len) < 2u || chunk_len > (unsigned long long)MORA_HTTP_MAX_BODY_BYTES) {
            free(sb.buf);
            return false;
        }
        mora_sb_push_bytes(&sb, src + pos, (size_t)chunk_len);
        pos += (size_t)chunk_len + 2u;
    }
    *out_buf = sb.buf;
    *out_len = sb.len;
    return true;
}

static MoraHttpResponse mora_http_client_exchange_io(
    MoraArena *a,
    const char *method,
    const char *url,
    const char *host_hdr,
    const char *target,
    MoraMap headers,
    bool has_headers,
    bool has_ct_header,
    const char *body,
    size_t body_len,
    bool auto_json_ct,
    void *io_ctx,
    int (*io_write)(void *, const char *, size_t),
    int (*io_read)(void *, char *, size_t),
    const char **out_location,
    size_t *out_body_len
) {
    *out_location = NULL;
    if (out_body_len) *out_body_len = 0u;
    MoraStrBuf req;
    mora_sb_init(&req);
    mora_sb_push_str(&req, method);
    mora_sb_push_str(&req, " ");
    mora_sb_push_str(&req, target);
    mora_sb_push_str(&req, " HTTP/1.1\r\nHost: ");
    mora_sb_push_str(&req, host_hdr);
    mora_sb_push_str(&req, "\r\nUser-Agent: mora-native/0.4\r\nAccept: */*\r\nConnection: close\r\n");

    if (has_headers && headers.buf) {
        size_t hn = headers.buf->len;
        const char **hk = (const char **)headers.buf->keys;
        const char **hv = (const char **)headers.buf->vals;
        for (size_t i = 0u; i < hn; i++) {
            const char *k = hk[i] ? hk[i] : "";
            const char *v = hv[i] ? hv[i] : "";
            if (mora_ascii_ieq(k, "host") ||
                mora_ascii_ieq(k, "content-length") ||
                mora_ascii_ieq(k, "connection")) {
                continue;
            }
            mora_sb_push_str(&req, k);
            mora_sb_push_str(&req, ": ");
            mora_sb_push_str(&req, v);
            mora_sb_push_str(&req, "\r\n");
        }
    }

    if (auto_json_ct && !has_ct_header && mora_http_looks_like_json(body)) {
        mora_sb_push_str(&req, "Content-Type: application/json\r\n");
    }
    if (body_len > 0u ||
        mora_ascii_ieq(method, "POST") ||
        mora_ascii_ieq(method, "PUT") ||
        mora_ascii_ieq(method, "PATCH")) {
        char cl[48];
        snprintf(cl, sizeof(cl), "Content-Length: %zu\r\n", body_len);
        mora_sb_push_str(&req, cl);
    }
    mora_sb_push_str(&req, "\r\n");
    if (body_len > 0u && body) {
        mora_sb_push_bytes(&req, body, body_len);
    }

    int wrc = req.buf ? io_write(io_ctx, req.buf, req.len) : -1;
    free(req.buf);
    if (wrc == -2) {
        fprintf(stderr, "error[E0401]: timeout mengirim HTTP request ke %s\n", url);
        exit(1);
    }
    if (wrc != 0) {
        fprintf(stderr, "error[E0401]: gagal mengirim HTTP request ke %s\n", url);
        exit(1);
    }

    MoraStrBuf raw;
    mora_sb_init(&raw);
    char tmp[8192];
    for (;;) {
        int rrc = io_read(io_ctx, tmp, sizeof(tmp));
        if (rrc == 0) break;
        if (rrc == -2) {
            free(raw.buf);
            fprintf(stderr, "error[E0401]: timeout membaca HTTP response dari %s\n", url);
            exit(1);
        }
        if (rrc < 0) {
            free(raw.buf);
            fprintf(stderr, "error[E0401]: gagal membaca HTTP response dari %s\n", url);
            exit(1);
        }
        if (raw.len + (size_t)rrc > MORA_HTTP_MAX_CLIENT_BODY_BYTES) {
            free(raw.buf);
            fprintf(stderr, "error[E0401]: HTTP response melebihi batas ukuran dari %s\n", url);
            exit(1);
        }
        mora_sb_push_bytes(&raw, tmp, (size_t)rrc);
    }

    if (!raw.buf || raw.len == 0u) {
        free(raw.buf);
        fprintf(stderr, "error[E0401]: HTTP response kosong dari %s\n", url);
        exit(1);
    }

    size_t hdr_end = 0u;
    size_t sep_len = 4u;
    if (!mora_http_find_hdr_end(raw.buf, raw.len, &hdr_end)) {
        const char *lflf = NULL;
        for (size_t i = 0u; i + 1u < raw.len; i++) {
            if (raw.buf[i] == '\n' && raw.buf[i + 1u] == '\n') {
                lflf = raw.buf + i;
                break;
            }
        }
        if (!lflf) {
            free(raw.buf);
            fprintf(stderr, "error[E0401]: header HTTP response tidak lengkap dari %s\n", url);
            exit(1);
        }
        hdr_end = (size_t)(lflf - raw.buf) + 2u;
        sep_len = 2u;
    }

    const char *hdr_block = raw.buf;
    size_t hdr_limit = hdr_end - sep_len;
    const char *first_nl = (const char *)memchr(hdr_block, '\n', hdr_limit);
    size_t status_line_len = first_nl ? (size_t)(first_nl - hdr_block) : hdr_limit;
    while (status_line_len > 0u && hdr_block[status_line_len - 1u] == '\r') status_line_len--;

    const char *sp = (const char *)memchr(hdr_block, ' ', status_line_len);
    if (!sp) {
        free(raw.buf);
        fprintf(stderr, "error[E0401]: status line HTTP tidak valid dari %s\n", url);
        exit(1);
    }
    while (*sp == ' ' && (size_t)(sp - hdr_block) < status_line_len) sp++;
    char sbuf[16];
    size_t si = 0u;
    while ((size_t)(sp - hdr_block) < status_line_len && *sp >= '0' && *sp <= '9' && si < 15u) {
        sbuf[si++] = *sp++;
    }
    sbuf[si] = '\0';
    if (si == 0u) {
        free(raw.buf);
        fprintf(stderr, "error[E0401]: status code HTTP tidak valid dari %s\n", url);
        exit(1);
    }
    int64_t status = strtoll(sbuf, NULL, 10);

    MoraMap resp_headers = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    const char *ct_val = "";
    bool is_chunked = false;
    bool has_cl = false;
    size_t cl_val = 0u;

    const char *cur = first_nl ? (first_nl + 1) : (hdr_block + hdr_limit);
    while (cur < hdr_block + hdr_limit) {
        size_t rem_h = (size_t)((hdr_block + hdr_limit) - cur);
        const char *nl = (const char *)memchr(cur, '\n', rem_h);
        size_t llen = nl ? (size_t)(nl - cur) : rem_h;
        size_t trim_llen = llen;
        while (trim_llen > 0u && cur[trim_llen - 1u] == '\r') trim_llen--;
        if (trim_llen > 0u) {
            const char *colon = (const char *)memchr(cur, ':', trim_llen);
            if (colon) {
                const char *k = mora_http_arena_lower_trim(a, cur, (size_t)(colon - cur));
                const char *v = mora_http_arena_trim(a, colon + 1, trim_llen - (size_t)(colon + 1 - cur));
                if (*k) {
                    mora_http_resp_header_put(a, &resp_headers, k, v);
                    if (strcmp(k, "content-type") == 0) ct_val = v;
                    else if (strcmp(k, "location") == 0) *out_location = v;
                    else if (strcmp(k, "transfer-encoding") == 0 && strstr(v, "chunked") != NULL) {
                        is_chunked = true;
                    } else if (strcmp(k, "content-length") == 0) {
                        has_cl = true;
                        cl_val = (size_t)strtoull(v, NULL, 10);
                    }
                }
            }
        }
        cur = nl ? (nl + 1) : (hdr_block + hdr_limit);
    }

    const char *raw_body = raw.buf + hdr_end;
    size_t raw_body_len = raw.len - hdr_end;
    const char *final_body = "";
    size_t final_body_len = 0u;

    if (mora_ascii_ieq(method, "HEAD") || status == 204 || status == 304) {
        final_body = "";
        final_body_len = 0u;
    } else if (is_chunked) {
        char *decoded = NULL;
        size_t dec_len = 0u;
        if (!mora_http_decode_chunked(raw_body, raw_body_len, &decoded, &dec_len)) {
            free(raw.buf);
            fprintf(stderr, "error[E0401]: gagal decode chunked HTTP body dari %s\n", url);
            exit(1);
        }
        final_body = decoded ? mora_http_arena_slice(a, decoded, dec_len) : "";
        final_body_len = decoded ? dec_len : 0u;
        free(decoded);
    } else if (has_cl) {
        size_t take = raw_body_len < cl_val ? raw_body_len : cl_val;
        final_body = mora_http_arena_slice(a, raw_body, take);
        final_body_len = take;
    } else {
        final_body = mora_http_arena_slice(a, raw_body, raw_body_len);
        final_body_len = raw_body_len;
    }

    if (out_body_len) *out_body_len = final_body_len;
    free(raw.buf);
    return mora_http_make_response(status, ct_val, final_body, resp_headers, true);
}

#if defined(_WIN32)
static wchar_t *mora_http_to_wide(const char *utf8) {
    const char *s = utf8 ? utf8 : "";
    int needed = MultiByteToWideChar(CP_UTF8, 0, s, -1, NULL, 0);
    if (needed <= 0) needed = 1;
    wchar_t *w = (wchar_t *)calloc((size_t)needed, sizeof(wchar_t));
    if (!w) { fprintf(stderr, "mora native OOM (wide str)\n"); exit(1); }
    MultiByteToWideChar(CP_UTF8, 0, s, -1, w, needed);
    return w;
}

static MoraHttpResponse mora_http_client_winhttp(
    MoraArena *a,
    const char *method,
    const char *url,
    bool is_https,
    const char *host,
    const char *port_str,
    const char *target,
    MoraMap headers,
    bool has_headers,
    bool has_ct_header,
    const char *body,
    size_t body_len,
    int64_t timeout_ms,
    bool auto_json_ct,
    const char **out_location,
    size_t *out_body_len
) {
    *out_location = NULL;
    if (out_body_len) *out_body_len = 0u;
    HINTERNET hSession = WinHttpOpen(
        L"mora-native/0.4",
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        WINHTTP_NO_PROXY_NAME,
        WINHTTP_NO_PROXY_BYPASS,
        0
    );
    if (!hSession) {
        fprintf(stderr, "error[E0401]: WinHttpOpen gagal (%lu) untuk %s\n", (unsigned long)GetLastError(), url);
        exit(1);
    }
    int to = (int)(timeout_ms > 0 ? timeout_ms : 30000);
    (void)WinHttpSetTimeouts(hSession, to, to, to, to);
    DWORD redir = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    (void)WinHttpSetOption(hSession, WINHTTP_OPTION_REDIRECT_POLICY, &redir, sizeof(redir));

    wchar_t *w_host = mora_http_to_wide(host);
    wchar_t *w_method = mora_http_to_wide(method);
    wchar_t *w_target = mora_http_to_wide(target);
    INTERNET_PORT w_port = (INTERNET_PORT)strtoul(port_str, NULL, 10);

    HINTERNET hConnect = WinHttpConnect(hSession, w_host, w_port, 0);
    free(w_host);
    if (!hConnect) {
        free(w_method);
        free(w_target);
        WinHttpCloseHandle(hSession);
        fprintf(stderr, "error[E0401]: WinHttpConnect gagal (%lu) ke %s\n", (unsigned long)GetLastError(), url);
        exit(1);
    }

    DWORD flags = is_https ? WINHTTP_FLAG_SECURE : 0u;
    HINTERNET hReq = WinHttpOpenRequest(
        hConnect,
        w_method,
        w_target,
        NULL,
        WINHTTP_NO_REFERER,
        WINHTTP_DEFAULT_ACCEPT_TYPES,
        flags
    );
    free(w_method);
    free(w_target);
    if (!hReq) {
        WinHttpCloseHandle(hConnect);
        WinHttpCloseHandle(hSession);
        fprintf(stderr, "error[E0401]: WinHttpOpenRequest gagal (%lu) untuk %s\n", (unsigned long)GetLastError(), url);
        exit(1);
    }

    MoraStrBuf hsb;
    mora_sb_init(&hsb);
    if (has_headers && headers.buf) {
        size_t hn = headers.buf->len;
        const char **hk = (const char **)headers.buf->keys;
        const char **hv = (const char **)headers.buf->vals;
        for (size_t i = 0u; i < hn; i++) {
            const char *k = hk[i] ? hk[i] : "";
            const char *v = hv[i] ? hv[i] : "";
            if (mora_ascii_ieq(k, "host") || mora_ascii_ieq(k, "content-length")) continue;
            mora_sb_push_str(&hsb, k);
            mora_sb_push_str(&hsb, ": ");
            mora_sb_push_str(&hsb, v);
            mora_sb_push_str(&hsb, "\r\n");
        }
    }
    if (auto_json_ct && !has_ct_header && mora_http_looks_like_json(body)) {
        mora_sb_push_str(&hsb, "Content-Type: application/json\r\n");
    }
    if (hsb.buf && hsb.len > 0u) {
        wchar_t *w_hdrs = mora_http_to_wide(hsb.buf);
        (void)WinHttpAddRequestHeaders(hReq, w_hdrs, (DWORD)-1L, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE);
        free(w_hdrs);
    }
    free(hsb.buf);

    BOOL ok = WinHttpSendRequest(
        hReq,
        WINHTTP_NO_ADDITIONAL_HEADERS,
        0,
        body_len > 0u ? (LPVOID)body : WINHTTP_NO_REQUEST_DATA,
        (DWORD)body_len,
        (DWORD)body_len,
        0
    );
    if (!ok || !WinHttpReceiveResponse(hReq, NULL)) {
        DWORD err = GetLastError();
        WinHttpCloseHandle(hReq);
        WinHttpCloseHandle(hConnect);
        WinHttpCloseHandle(hSession);
        fprintf(stderr, "error[E0401]: permintaan HTTP(S) ke %s gagal (WinHTTP %lu)\n", url, (unsigned long)err);
        exit(1);
    }

    DWORD status_dw = 0;
    DWORD status_sz = sizeof(status_dw);
    (void)WinHttpQueryHeaders(
        hReq,
        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_HEADER_NAME_BY_INDEX,
        &status_dw,
        &status_sz,
        WINHTTP_NO_HEADER_INDEX
    );

    MoraMap resp_headers = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    const char *ct_val = "";
    DWORD raw_hdr_sz = 0;
    (void)WinHttpQueryHeaders(
        hReq,
        WINHTTP_QUERY_RAW_HEADERS_CRLF,
        WINHTTP_HEADER_NAME_BY_INDEX,
        NULL,
        &raw_hdr_sz,
        WINHTTP_NO_HEADER_INDEX
    );
    if (raw_hdr_sz > 0u) {
        wchar_t *wh = (wchar_t *)malloc(raw_hdr_sz + sizeof(wchar_t));
        if (wh && WinHttpQueryHeaders(
                hReq,
                WINHTTP_QUERY_RAW_HEADERS_CRLF,
                WINHTTP_HEADER_NAME_BY_INDEX,
                wh,
                &raw_hdr_sz,
                WINHTTP_NO_HEADER_INDEX)) {
            int utf8_n = WideCharToMultiByte(CP_UTF8, 0, wh, -1, NULL, 0, NULL, NULL);
            if (utf8_n > 0) {
                char *uh = (char *)malloc((size_t)utf8_n + 1u);
                if (uh) {
                    WideCharToMultiByte(CP_UTF8, 0, wh, -1, uh, utf8_n, NULL, NULL);
                    const char *first_nl = strchr(uh, '\n');
                    const char *cur = first_nl ? (first_nl + 1) : (uh + strlen(uh));
                    while (*cur) {
                        const char *nl = strchr(cur, '\n');
                        size_t llen = nl ? (size_t)(nl - cur) : strlen(cur);
                        while (llen > 0u && cur[llen - 1u] == '\r') llen--;
                        if (llen > 0u) {
                            const char *colon = (const char *)memchr(cur, ':', llen);
                            if (colon) {
                                const char *k = mora_http_arena_lower_trim(a, cur, (size_t)(colon - cur));
                                const char *v = mora_http_arena_trim(a, colon + 1, llen - (size_t)(colon + 1 - cur));
                                if (*k) {
                                    mora_http_resp_header_put(a, &resp_headers, k, v);
                                    if (strcmp(k, "content-type") == 0) ct_val = v;
                                    else if (strcmp(k, "location") == 0) *out_location = v;
                                }
                            }
                        }
                        cur = nl ? (nl + 1) : (cur + strlen(cur));
                    }
                    free(uh);
                }
            }
        }
        free(wh);
    }

    MoraStrBuf body_sb;
    mora_sb_init(&body_sb);
    for (;;) {
        DWORD avail = 0;
        if (!WinHttpQueryDataAvailable(hReq, &avail) || avail == 0u) break;
        char *chunk = (char *)malloc(avail);
        if (!chunk) { free(body_sb.buf); fprintf(stderr, "mora native OOM (winhttp)\n"); exit(1); }
        DWORD read_n = 0;
        if (WinHttpReadData(hReq, chunk, avail, &read_n) && read_n > 0u) {
            if (body_sb.len + read_n > MORA_HTTP_MAX_CLIENT_BODY_BYTES) {
                free(chunk);
                free(body_sb.buf);
                fprintf(stderr, "error[E0401]: HTTP response melebihi batas ukuran dari %s\n", url);
                exit(1);
            }
            mora_sb_push_bytes(&body_sb, chunk, read_n);
        }
        free(chunk);
        if (read_n == 0u) break;
    }

    const char *final_body = body_sb.buf ? mora_http_arena_slice(a, body_sb.buf, body_sb.len) : "";
    if (out_body_len) *out_body_len = body_sb.buf ? body_sb.len : 0u;
    free(body_sb.buf);
    WinHttpCloseHandle(hReq);
    WinHttpCloseHandle(hConnect);
    WinHttpCloseHandle(hSession);
    return mora_http_make_response((int64_t)status_dw, ct_val, final_body, resp_headers, true);
}
#else
typedef struct {
    bool tried;
    bool loaded;
    const void *(*TLS_client_method)(void);
    void *(*SSL_CTX_new)(const void *);
    void (*SSL_CTX_free)(void *);
    int (*SSL_CTX_set_default_verify_paths)(void *);
    int (*SSL_CTX_load_verify_locations)(void *, const char *, const char *);
    void (*SSL_CTX_set_verify)(void *, int, void *);
    void *(*SSL_new)(void *);
    void (*SSL_free)(void *);
    int (*SSL_set_fd)(void *, int);
    long (*SSL_ctrl)(void *, int, long, void *);
    int (*SSL_set1_host)(void *, const char *);
    int (*SSL_connect)(void *);
    int (*SSL_write)(void *, const void *, int);
    int (*SSL_read)(void *, void *, int);
    int (*SSL_shutdown)(void *);
    int (*SSL_get_error)(const void *, int);
} MoraSslApi;

static MoraRtMutex g_mora_ssl_lock = MORA_RT_MUTEX_INIT;
static MoraSslApi g_mora_ssl = {0};

static bool mora_ssl_ensure_loaded(void) {
    mora_rt_mutex_lock(&g_mora_ssl_lock);
    if (!g_mora_ssl.tried) {
        g_mora_ssl.tried = true;
        const char *cands[] = {
            "libssl.so.3",
            "libssl.so.1.1",
            "libssl.so",
            "libssl.dylib",
            "/opt/homebrew/opt/openssl@3/lib/libssl.dylib",
            "/usr/local/opt/openssl@3/lib/libssl.dylib",
            "/opt/homebrew/opt/openssl/lib/libssl.dylib"
        };
        void *h = NULL;
        for (size_t i = 0u; i < sizeof(cands) / sizeof(cands[0]); i++) {
            h = dlopen(cands[i], RTLD_LAZY | RTLD_LOCAL);
            if (h) break;
        }
        if (h) {
#define MORA_SSL_SYM(field) do { void *_sym = dlsym(h, #field); memcpy(&g_mora_ssl.field, &_sym, sizeof(_sym)); } while (0)
            MORA_SSL_SYM(TLS_client_method);
            MORA_SSL_SYM(SSL_CTX_new);
            MORA_SSL_SYM(SSL_CTX_free);
            MORA_SSL_SYM(SSL_CTX_set_default_verify_paths);
            MORA_SSL_SYM(SSL_CTX_load_verify_locations);
            MORA_SSL_SYM(SSL_CTX_set_verify);
            MORA_SSL_SYM(SSL_new);
            MORA_SSL_SYM(SSL_free);
            MORA_SSL_SYM(SSL_set_fd);
            MORA_SSL_SYM(SSL_ctrl);
            MORA_SSL_SYM(SSL_set1_host);
            MORA_SSL_SYM(SSL_connect);
            MORA_SSL_SYM(SSL_write);
            MORA_SSL_SYM(SSL_read);
            MORA_SSL_SYM(SSL_shutdown);
            MORA_SSL_SYM(SSL_get_error);
#undef MORA_SSL_SYM
            g_mora_ssl.loaded =
                g_mora_ssl.TLS_client_method &&
                g_mora_ssl.SSL_CTX_new &&
                g_mora_ssl.SSL_CTX_free &&
                g_mora_ssl.SSL_new &&
                g_mora_ssl.SSL_free &&
                g_mora_ssl.SSL_set_fd &&
                g_mora_ssl.SSL_connect &&
                g_mora_ssl.SSL_write &&
                g_mora_ssl.SSL_read;
        }
    }
    bool ok = g_mora_ssl.loaded;
    mora_rt_mutex_unlock(&g_mora_ssl_lock);
    return ok;
}

typedef struct {
    void *ssl;
    mora_sock_t fd;
    int64_t deadline_ms;
} MoraSslIoCtx;

static int mora_ssl_wait_fd(mora_sock_t fd, int want_err, int64_t deadline_ms) {
    int64_t rem = deadline_ms - mora_rt_now_ms();
    if (rem <= 0) return -2;
    struct pollfd pfd;
    pfd.fd = fd;
    pfd.events = (want_err == 3) ? POLLOUT : POLLIN;
    pfd.revents = 0;
    int prc = poll(&pfd, 1, (int)(rem > 60000LL ? 60000 : rem));
    if (prc == 0) return -2;
    if (prc < 0 && errno != EINTR) return -1;
    return 0;
}

static int mora_ssl_io_write(void *ctx_p, const char *data, size_t len) {
    MoraSslIoCtx *ctx = (MoraSslIoCtx *)ctx_p;
    size_t sent = 0u;
    while (sent < len) {
        size_t chunk = len - sent;
        if (chunk > 65536u) chunk = 65536u;
        int rc = g_mora_ssl.SSL_write(ctx->ssl, data + sent, (int)chunk);
        if (rc > 0) {
            sent += (size_t)rc;
            continue;
        }
        int err = g_mora_ssl.SSL_get_error ? g_mora_ssl.SSL_get_error(ctx->ssl, rc) : 0;
        if (err == 2 || err == 3) {
            int wrc = mora_ssl_wait_fd(ctx->fd, err, ctx->deadline_ms);
            if (wrc != 0) return wrc;
            continue;
        }
        return -1;
    }
    return 0;
}

static int mora_ssl_io_read(void *ctx_p, char *buf, size_t cap) {
    MoraSslIoCtx *ctx = (MoraSslIoCtx *)ctx_p;
    for (;;) {
        int rc = g_mora_ssl.SSL_read(ctx->ssl, buf, (int)cap);
        if (rc > 0) return rc;
        int err = g_mora_ssl.SSL_get_error ? g_mora_ssl.SSL_get_error(ctx->ssl, rc) : 0;
        if (rc == 0 || err == 6) return 0; /* SSL_ERROR_ZERO_RETURN */
        if (err == 2 || err == 3) {
            int wrc = mora_ssl_wait_fd(ctx->fd, err, ctx->deadline_ms);
            if (wrc != 0) return wrc;
            continue;
        }
        return -1;
    }
}
#endif

static void mora_http_socks5_handshake(
    mora_sock_t fd,
    int64_t deadline,
    const char *url,
    const char *target_host,
    uint16_t target_port
) {
    MoraPlainIoCtx pctx = {fd, deadline, url};
    uint8_t greet[3] = {0x05u, 0x01u, 0x00u};
    if (mora_plain_io_write(&pctx, greet, sizeof(greet)) != 0) {
        mora_sock_close(fd);
        fprintf(stderr, "error[E0401]: gagal mengirim SOCKS5 greeting untuk '%s'\n", url);
        exit(1);
    }
    uint8_t grep[2] = {0u, 0u};
    size_t got = 0u;
    while (got < 2u) {
        int r = mora_plain_io_read(&pctx, grep + got, 2u - got);
        if (r <= 0) break;
        got += (size_t)r;
    }
    if (got < 2u || grep[0] != 0x05u || grep[1] != 0x00u) {
        mora_sock_close(fd);
        fprintf(stderr, "error[E0401]: SOCKS5 auth ditolak untuk '%s'\n", url);
        exit(1);
    }
    size_t hlen = strlen(target_host);
    if (hlen == 0u || hlen > 255u) {
        mora_sock_close(fd);
        fprintf(stderr, "error[E0401]: panjang host SOCKS5 tidak valid untuk '%s'\n", url);
        exit(1);
    }
    uint8_t req[262];
    req[0] = 0x05u;
    req[1] = 0x01u;
    req[2] = 0x00u;
    req[3] = 0x03u;
    req[4] = (uint8_t)hlen;
    memcpy(req + 5u, target_host, hlen);
    req[5u + hlen] = (uint8_t)((target_port >> 8u) & 0xffu);
    req[6u + hlen] = (uint8_t)(target_port & 0xffu);
    if (mora_plain_io_write(&pctx, req, 7u + hlen) != 0) {
        mora_sock_close(fd);
        fprintf(stderr, "error[E0401]: gagal mengirim SOCKS5 CONNECT untuk '%s'\n", url);
        exit(1);
    }
    uint8_t rep[4] = {0u, 0u, 0u, 0u};
    got = 0u;
    while (got < 4u) {
        int r = mora_plain_io_read(&pctx, rep + got, 4u - got);
        if (r <= 0) break;
        got += (size_t)r;
    }
    if (got < 4u || rep[0] != 0x05u || rep[1] != 0x00u) {
        mora_sock_close(fd);
        fprintf(stderr, "error[E0401]: SOCKS5 CONNECT ditolak (%u) untuk '%s'\n", (unsigned)rep[1], url);
        exit(1);
    }
    size_t drain = 0u;
    if (rep[3] == 0x01u) drain = 6u;
    else if (rep[3] == 0x04u) drain = 18u;
    else if (rep[3] == 0x03u) {
        uint8_t dlen = 0u;
        if (mora_plain_io_read(&pctx, &dlen, 1u) != 1) {
            mora_sock_close(fd);
            fprintf(stderr, "error[E0401]: SOCKS5 bind domain gagal untuk '%s'\n", url);
            exit(1);
        }
        drain = (size_t)dlen + 2u;
    }
    uint8_t tmp[260];
    size_t dgot = 0u;
    while (dgot < drain) {
        int r = mora_plain_io_read(&pctx, tmp, drain - dgot);
        if (r <= 0) {
            mora_sock_close(fd);
            fprintf(stderr, "error[E0401]: SOCKS5 bind reply terpotong untuk '%s'\n", url);
            exit(1);
        }
        dgot += (size_t)r;
    }
}

static MoraHttpResponse mora_http_client_request_ex2(
    MoraArena *a,
    const char *method,
    const char *url,
    MoraMap headers,
    bool has_headers,
    const char *body,
    size_t body_len,
    bool has_body,
    bool has_timeout,
    int64_t timeout_ms,
    bool auto_json_ct,
    bool follow_redirects,
    const char *proxy_url,
    const char *ca_bundle,
    size_t *out_body_len
) {
    mora_http_validate_method(method);
    if (has_timeout && timeout_ms < 0) {
        fprintf(stderr, "error[E0401]: timeout_ms 'http.request' harus >= 0, ditemukan %lld\n", (long long)timeout_ms);
        exit(1);
    }
    bool has_ct_header = false;
    mora_http_validate_headers(headers, has_headers, &has_ct_header);

    bool has_proxy = (proxy_url != NULL && proxy_url[0] != '\0');
    bool is_socks5 = false;
    char proxy_host[256];
    char proxy_port[32];
    if (has_proxy) {
        if (strncmp(proxy_url, "socks5://", 9) == 0 || strncmp(proxy_url, "socks5h://", 10) == 0) {
            is_socks5 = true;
            const char *hp = (proxy_url[6] == 'h') ? (proxy_url + 10) : (proxy_url + 9);
            const char *slash = strchr(hp, '/');
            size_t hplen = slash ? (size_t)(slash - hp) : strlen(hp);
            if (hp[0] == '[') {
                const char *rb = (const char *)memchr(hp, ']', hplen);
                if (!rb) {
                    fprintf(stderr, "error[E0401]: proxy SOCKS5 IPv6 tidak valid '%s'\n", proxy_url);
                    exit(1);
                }
                size_t hl = (size_t)(rb - (hp + 1));
                if (hl >= sizeof(proxy_host)) hl = sizeof(proxy_host) - 1u;
                memcpy(proxy_host, hp + 1, hl);
                proxy_host[hl] = '\0';
                if (rb + 1 < hp + hplen && rb[1] == ':') {
                    size_t pl = (size_t)((hp + hplen) - (rb + 2));
                    if (pl >= sizeof(proxy_port)) pl = sizeof(proxy_port) - 1u;
                    memcpy(proxy_port, rb + 2, pl);
                    proxy_port[pl] = '\0';
                } else {
                    snprintf(proxy_port, sizeof(proxy_port), "1080");
                }
            } else {
                const char *colon = NULL;
                for (size_t i = 0u; i < hplen; i++) {
                    if (hp[i] == ':') colon = hp + i;
                }
                if (colon) {
                    size_t hl = (size_t)(colon - hp);
                    if (hl >= sizeof(proxy_host)) hl = sizeof(proxy_host) - 1u;
                    memcpy(proxy_host, hp, hl);
                    proxy_host[hl] = '\0';
                    size_t pl = (size_t)((hp + hplen) - (colon + 1));
                    if (pl >= sizeof(proxy_port)) pl = sizeof(proxy_port) - 1u;
                    memcpy(proxy_port, colon + 1, pl);
                    proxy_port[pl] = '\0';
                } else {
                    size_t hl = hplen;
                    if (hl >= sizeof(proxy_host)) hl = sizeof(proxy_host) - 1u;
                    memcpy(proxy_host, hp, hl);
                    proxy_host[hl] = '\0';
                    snprintf(proxy_port, sizeof(proxy_port), "1080");
                }
            }
        } else {
            bool proxy_is_https = false;
            char proxy_host_hdr[300];
            char proxy_target[2048];
            mora_http_parse_url(
                proxy_url,
                &proxy_is_https,
                proxy_host,
                sizeof(proxy_host),
                proxy_port,
                sizeof(proxy_port),
                proxy_host_hdr,
                sizeof(proxy_host_hdr),
                proxy_target,
                sizeof(proxy_target)
            );
            if (proxy_is_https) {
                fprintf(stderr, "error[E0401]: proxy HTTPS tidak didukung, gunakan http://host:port atau socks5://host:port\n");
                exit(1);
            }
        }
    }

    int64_t eff_timeout = has_timeout ? (timeout_ms == 0 ? 30000LL : timeout_ms) : 30000LL;
    const char *cur_method = method;
    const char *cur_url = url ? url : "";
    const char *cur_body = has_body && body ? body : "";
    size_t cur_body_len = has_body && body ? body_len : 0u;

    for (int hop = 0; hop < 6; hop++) {
        bool is_https = false;
        char host[256];
        char port[32];
        char host_hdr[300];
        char target[2048];
        mora_http_parse_url(
            cur_url,
            &is_https,
            host,
            sizeof(host),
            port,
            sizeof(port),
            host_hdr,
            sizeof(host_hdr),
            target,
            sizeof(target)
        );

        const char *eff_target = (!is_https && has_proxy && !is_socks5) ? cur_url : target;
        const char *conn_host = has_proxy ? proxy_host : host;
        const char *conn_port = has_proxy ? proxy_port : port;

        const char *location = NULL;
        MoraHttpResponse resp;
#if defined(_WIN32)
        if (is_https) {
            resp = mora_http_client_winhttp(
                a,
                cur_method,
                cur_url,
                true,
                host,
                port,
                target,
                headers,
                has_headers,
                has_ct_header,
                cur_body,
                cur_body_len,
                eff_timeout,
                auto_json_ct,
                &location,
                out_body_len
            );
        } else {
            int64_t deadline = mora_rt_now_ms() + eff_timeout;
            mora_sock_t fd = mora_http_client_connect_tcp(conn_host, conn_port, cur_url, deadline);
            if (is_socks5) {
                mora_http_socks5_handshake(fd, deadline, cur_url, host, (uint16_t)atoi(port));
            }
            MoraPlainIoCtx ctx = {fd, deadline, cur_url};
            resp = mora_http_client_exchange_io(
                a,
                cur_method,
                cur_url,
                host_hdr,
                eff_target,
                headers,
                has_headers,
                has_ct_header,
                cur_body,
                cur_body_len,
                auto_json_ct,
                &ctx,
                mora_plain_io_write,
                mora_plain_io_read,
                &location,
                out_body_len
            );
            mora_sock_close(fd);
        }
#else
        int64_t deadline = mora_rt_now_ms() + eff_timeout;
        mora_sock_t fd = mora_http_client_connect_tcp(conn_host, conn_port, cur_url, deadline);
        if (is_socks5) {
            mora_http_socks5_handshake(fd, deadline, cur_url, host, (uint16_t)atoi(port));
        }
        if (is_https) {
            if (has_proxy && !is_socks5) {
                char connect_req[512];
                int cn = snprintf(
                    connect_req,
                    sizeof(connect_req),
                    "CONNECT %s:%s HTTP/1.1\r\nHost: %s:%s\r\n\r\n",
                    host,
                    port,
                    host,
                    port
                );
                MoraPlainIoCtx pctx = {fd, deadline, cur_url};
                if (cn <= 0 || mora_plain_io_write(&pctx, connect_req, (size_t)cn) != 0) {
                    mora_sock_close(fd);
                    fprintf(stderr, "error[E0401]: gagal mengirim CONNECT ke proxy untuk '%s'\n", cur_url);
                    exit(1);
                }
                char cbuf[1024];
                size_t clen = 0u;
                bool got_hdr = false;
                while (clen + 1u < sizeof(cbuf)) {
                    int r = mora_plain_io_read(&pctx, cbuf + clen, sizeof(cbuf) - 1u - clen);
                    if (r <= 0) break;
                    clen += (size_t)r;
                    cbuf[clen] = '\0';
                    if (strstr(cbuf, "\r\n\r\n") != NULL) {
                        got_hdr = true;
                        break;
                    }
                }
                if (!got_hdr || strstr(cbuf, " 200") == NULL) {
                    mora_sock_close(fd);
                    fprintf(stderr, "error[E0401]: proxy CONNECT ditolak untuk '%s'\n", cur_url);
                    exit(1);
                }
            }
            if (!mora_ssl_ensure_loaded()) {
                mora_sock_close(fd);
                fprintf(stderr, "error[E0401]: OpenSSL (libssl) tidak ditemukan untuk HTTPS '%s'\n", cur_url);
                exit(1);
            }
            void *ssl_ctx = g_mora_ssl.SSL_CTX_new(g_mora_ssl.TLS_client_method());
            if (!ssl_ctx) {
                mora_sock_close(fd);
                fprintf(stderr, "error[E0401]: gagal membuat SSL_CTX untuk '%s'\n", cur_url);
                exit(1);
            }
            if (ca_bundle && ca_bundle[0]) {
                if (!g_mora_ssl.SSL_CTX_load_verify_locations ||
                    g_mora_ssl.SSL_CTX_load_verify_locations(ssl_ctx, ca_bundle, NULL) != 1) {
                    g_mora_ssl.SSL_CTX_free(ssl_ctx);
                    mora_sock_close(fd);
                    fprintf(stderr, "error[E0401]: gagal memuat ca_bundle '%s' untuk '%s'\n", ca_bundle, cur_url);
                    exit(1);
                }
            } else if (g_mora_ssl.SSL_CTX_set_default_verify_paths) {
                (void)g_mora_ssl.SSL_CTX_set_default_verify_paths(ssl_ctx);
            }
            if (g_mora_ssl.SSL_CTX_set_verify) {
                g_mora_ssl.SSL_CTX_set_verify(ssl_ctx, 1 /* SSL_VERIFY_PEER */, NULL);
            }
            void *ssl = g_mora_ssl.SSL_new(ssl_ctx);
            if (!ssl) {
                g_mora_ssl.SSL_CTX_free(ssl_ctx);
                mora_sock_close(fd);
                fprintf(stderr, "error[E0401]: gagal membuat SSL handle untuk '%s'\n", cur_url);
                exit(1);
            }
            (void)g_mora_ssl.SSL_set_fd(ssl, fd);
            if (g_mora_ssl.SSL_ctrl) {
                (void)g_mora_ssl.SSL_ctrl(ssl, 55 /* SSL_CTRL_SET_TLSEXT_HOSTNAME */, 0, (void *)host);
            }
            if (g_mora_ssl.SSL_set1_host) {
                (void)g_mora_ssl.SSL_set1_host(ssl, host);
            }
            for (;;) {
                int crc = g_mora_ssl.SSL_connect(ssl);
                if (crc == 1) break;
                int err = g_mora_ssl.SSL_get_error ? g_mora_ssl.SSL_get_error(ssl, crc) : 0;
                if (err == 2 || err == 3) {
                    int wrc = mora_ssl_wait_fd(fd, err, deadline);
                    if (wrc == 0) continue;
                }
                g_mora_ssl.SSL_free(ssl);
                g_mora_ssl.SSL_CTX_free(ssl_ctx);
                mora_sock_close(fd);
                fprintf(stderr, "error[E0401]: TLS handshake gagal untuk '%s'\n", cur_url);
                exit(1);
            }
            MoraSslIoCtx sctx = {ssl, fd, deadline};
            resp = mora_http_client_exchange_io(
                a,
                cur_method,
                cur_url,
                host_hdr,
                target,
                headers,
                has_headers,
                has_ct_header,
                cur_body,
                cur_body_len,
                auto_json_ct,
                &sctx,
                mora_ssl_io_write,
                mora_ssl_io_read,
                &location,
                out_body_len
            );
            if (g_mora_ssl.SSL_shutdown) (void)g_mora_ssl.SSL_shutdown(ssl);
            g_mora_ssl.SSL_free(ssl);
            g_mora_ssl.SSL_CTX_free(ssl_ctx);
            mora_sock_close(fd);
        } else {
            MoraPlainIoCtx ctx = {fd, deadline, cur_url};
            resp = mora_http_client_exchange_io(
                a,
                cur_method,
                cur_url,
                host_hdr,
                eff_target,
                headers,
                has_headers,
                has_ct_header,
                cur_body,
                cur_body_len,
                auto_json_ct,
                &ctx,
                mora_plain_io_write,
                mora_plain_io_read,
                &location,
                out_body_len
            );
            mora_sock_close(fd);
        }
#endif

        if (follow_redirects &&
            (resp.f_status == 301 || resp.f_status == 302 || resp.f_status == 303 ||
             resp.f_status == 307 || resp.f_status == 308) &&
            location && *location && hop < 5) {
            if (mora_http_starts_with_ci(location, "http://") ||
                mora_http_starts_with_ci(location, "https://")) {
                cur_url = location;
            } else if (location[0] == '/') {
                size_t ulen = strlen(is_https ? "https://" : "http://") + strlen(host_hdr) + strlen(location) + 1u;
                char *next_u = (char *)mora_arena_alloc(a, ulen);
                snprintf(next_u, ulen, "%s%s%s", is_https ? "https://" : "http://", host_hdr, location);
                cur_url = next_u;
            } else {
                return resp;
            }
            if (resp.f_status == 303 ||
                ((resp.f_status == 301 || resp.f_status == 302) && !mora_ascii_ieq(cur_method, "HEAD"))) {
                cur_method = "GET";
                cur_body = "";
                cur_body_len = 0u;
            }
            continue;
        }
        return resp;
    }

    fprintf(stderr, "error[E0401]: terlalu banyak HTTP redirect untuk '%s'\n", url ? url : "");
    exit(1);
}

static MoraHttpResponse mora_http_client_request_ex(
    MoraArena *a,
    const char *method,
    const char *url,
    MoraMap headers,
    bool has_headers,
    const char *body,
    size_t body_len,
    bool has_body,
    bool has_timeout,
    int64_t timeout_ms,
    bool auto_json_ct,
    size_t *out_body_len
) {
    return mora_http_client_request_ex2(
        a,
        method,
        url,
        headers,
        has_headers,
        body,
        body_len,
        has_body,
        has_timeout,
        timeout_ms,
        auto_json_ct,
        true,
        NULL,
        NULL,
        out_body_len
    );
}

static MoraHttpResponse mora_http_client_request(
    MoraArena *a,
    const char *method,
    const char *url,
    MoraMap headers,
    bool has_headers,
    const char *body,
    bool has_body,
    bool has_timeout,
    int64_t timeout_ms,
    bool auto_json_ct
) {
    size_t blen = (has_body && body) ? strlen(body) : 0u;
    return mora_http_client_request_ex(
        a, method, url, headers, has_headers,
        body, blen, has_body, has_timeout, timeout_ms, auto_json_ct, NULL
    );
}

static const char *mora_http_client_text(
    MoraArena *a,
    const char *method,
    const char *url,
    const char *body,
    bool has_body,
    bool auto_json_ct
) {
    MoraMap empty_hdrs = {NULL};
    MoraHttpResponse resp = mora_http_client_request(
        a,
        method,
        url,
        empty_hdrs,
        false,
        body,
        has_body,
        false,
        0,
        auto_json_ct
    );
    if (resp.f_status < 200 || resp.f_status >= 300) {
        fprintf(
            stderr,
            "error[E0401]: HTTP %s %s mengembalikan status %lld: %s\n",
            method ? method : "GET",
            url ? url : "",
            (long long)resp.f_status,
            resp.f_body ? resp.f_body : ""
        );
        exit(1);
    }
    return resp.f_body ? resp.f_body : "";
}

static void mora_http_mkdir_parent(const char *path) {
    if (!path || !*path) return;
    size_t n = strlen(path);
    char *tmp = (char *)malloc(n + 1u);
    if (!tmp) return;
    memcpy(tmp, path, n + 1u);
    char *last_sep = NULL;
    for (size_t i = 0; i < n; i++) {
        if (tmp[i] == '/' || tmp[i] == '\\') last_sep = tmp + i;
    }
    if (!last_sep) {
        free(tmp);
        return;
    }
    *last_sep = '\0';
    for (char *p = tmp + 1; *p; p++) {
        if (*p == '/' || *p == '\\') {
            char saved = *p;
            *p = '\0';
#if defined(_WIN32)
            _mkdir(tmp);
#else
            mkdir(tmp, 0755);
#endif
            *p = saved;
        }
    }
    if (tmp[0]) {
#if defined(_WIN32)
        _mkdir(tmp);
#else
        mkdir(tmp, 0755);
#endif
    }
    free(tmp);
}

static MoraMap mora_http_copy_str_map(MoraMap src) {
    MoraMap out = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    if (src.buf) {
        for (size_t i = 0; i < src.buf->len; i++) {
            const char *k = *(const char **)(src.buf->keys + i * src.buf->key_size);
            const char *v = *(const char **)(src.buf->vals + i * src.buf->val_size);
            mora_map_set_raw(&out, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k, &v, NULL);
        }
    }
    return out;
}

static int64_t mora_http_download(
    MoraArena *a,
    const char *url,
    const char *dest_path,
    MoraMap headers,
    bool resume
) {
    if (!dest_path || !dest_path[0]) {
        fprintf(stderr, "error[E0401]: dest_path http.download kosong\n");
        exit(1);
    }
    mora_http_mkdir_parent(dest_path);

    size_t existing = 0u;
    if (resume) {
        struct stat st;
        if (stat(dest_path, &st) == 0 && st.st_size > 0) {
            existing = (size_t)st.st_size;
        }
    }

    MoraMap hdrs = mora_http_copy_str_map(headers);
    if (existing > 0u) {
        char rng_buf[64];
        snprintf(rng_buf, sizeof(rng_buf), "bytes=%llu-", (unsigned long long)existing);
        const char *rk = "Range";
        const char *rv = mora_http_arena_slice(a, rng_buf, strlen(rng_buf));
        mora_map_set_raw(&hdrs, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &rk, &rv, NULL);
    }

    size_t resp_len = 0u;
    MoraHttpResponse resp = mora_http_client_request_ex(
        a, "GET", url, hdrs, true, NULL, 0u, false, false, 0, false, &resp_len
    );
    if (resp.f_status == 416 && existing > 0u) {
        return (int64_t)existing;
    }
    if (resp.f_status == 206 && existing > 0u) {
        FILE *f = fopen(dest_path, "ab");
        if (!f) {
            fprintf(stderr, "error[E0401]: gagal membuka '%s' untuk append\n", dest_path);
            exit(1);
        }
        if (resp_len > 0u && resp.f_body) {
            if (fwrite(resp.f_body, 1u, resp_len, f) != resp_len) {
                fclose(f);
                fprintf(stderr, "error[E0401]: gagal menulis '%s'\n", dest_path);
                exit(1);
            }
        }
        fclose(f);
        return (int64_t)(existing + resp_len);
    }
    if (resp.f_status < 200 || resp.f_status >= 300) {
        fprintf(stderr, "error[E0401]: http.download %s status %lld\n", url ? url : "", (long long)resp.f_status);
        exit(1);
    }
    FILE *f = fopen(dest_path, "wb");
    if (!f) {
        fprintf(stderr, "error[E0401]: gagal menulis '%s'\n", dest_path);
        exit(1);
    }
    if (resp_len > 0u && resp.f_body) {
        if (fwrite(resp.f_body, 1u, resp_len, f) != resp_len) {
            fclose(f);
            fprintf(stderr, "error[E0401]: gagal menulis '%s'\n", dest_path);
            exit(1);
        }
    }
    fclose(f);
    return (int64_t)resp_len;
}

static MoraBytes mora_http_get_bytes(MoraArena *a, const char *url, MoraMap headers) {
    size_t resp_len = 0u;
    bool has_hdrs = headers.buf != NULL && headers.buf->len > 0u;
    MoraHttpResponse resp = mora_http_client_request_ex(
        a, "GET", url, headers, has_hdrs, NULL, 0u, false, false, 0, false, &resp_len
    );
    if (resp.f_status < 200 || resp.f_status >= 300) {
        fprintf(stderr, "error[E0401]: http.get_bytes %s status %lld\n", url ? url : "", (long long)resp.f_status);
        exit(1);
    }
    return mora_bytes_from_raw((const uint8_t *)resp.f_body, resp_len);
}

static MoraBytes mora_http_post_bytes(
    MoraArena *a,
    const char *url,
    MoraBytes body,
    const char *content_type,
    MoraMap headers
) {
    MoraMap hdrs = mora_http_copy_str_map(headers);
    if (content_type && content_type[0] != '\0') {
        bool has_ct = false;
        if (hdrs.buf) {
            for (size_t i = 0; i < hdrs.buf->len; i++) {
                const char *k = *(const char **)(hdrs.buf->keys + i * hdrs.buf->key_size);
                if (mora_ascii_ieq(k, "content-type")) {
                    has_ct = true;
                    break;
                }
            }
        }
        if (!has_ct) {
            const char *ck = "Content-Type";
            mora_map_set_raw(&hdrs, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &ck, &content_type, NULL);
        }
    }
    const char *bptr = (body.buf && body.buf->data) ? (const char *)(body.buf->data + body.off) : "";
    size_t resp_len = 0u;
    MoraHttpResponse resp = mora_http_client_request_ex(
        a, "POST", url, hdrs, true, bptr, body.len, true, false, 0, false, &resp_len
    );
    if (resp.f_status < 200 || resp.f_status >= 300) {
        fprintf(stderr, "error[E0401]: http.post_bytes %s status %lld\n", url ? url : "", (long long)resp.f_status);
        exit(1);
    }
    return mora_bytes_from_raw((const uint8_t *)resp.f_body, resp_len);
}

static MoraBytes mora_http_multipart_encode(
    MoraArena *a,
    const char *boundary,
    MoraMap fields,
    MoraMap files
) {
    (void)a;
    const char *b = boundary ? boundary : "";
    MoraStrBuf sb;
    mora_sb_init(&sb);

    if (fields.buf) {
        for (size_t i = 0; i < fields.buf->len; i++) {
            const char *k = *(const char **)(fields.buf->keys + i * fields.buf->key_size);
            const char *v = *(const char **)(fields.buf->vals + i * fields.buf->val_size);
            mora_sb_push_str(&sb, "--");
            mora_sb_push_str(&sb, b);
            mora_sb_push_str(&sb, "\r\nContent-Disposition: form-data; name=\"");
            mora_sb_push_str(&sb, k ? k : "");
            mora_sb_push_str(&sb, "\"\r\n\r\n");
            mora_sb_push_str(&sb, v ? v : "");
            mora_sb_push_str(&sb, "\r\n");
        }
    }
    if (files.buf) {
        for (size_t i = 0; i < files.buf->len; i++) {
            const char *k = *(const char **)(files.buf->keys + i * files.buf->key_size);
            MoraBytes fb = *(MoraBytes *)(files.buf->vals + i * files.buf->val_size);
            mora_sb_push_str(&sb, "--");
            mora_sb_push_str(&sb, b);
            mora_sb_push_str(&sb, "\r\nContent-Disposition: form-data; name=\"");
            mora_sb_push_str(&sb, k ? k : "");
            mora_sb_push_str(&sb, "\"; filename=\"");
            mora_sb_push_str(&sb, k ? k : "");
            mora_sb_push_str(&sb, "\"\r\nContent-Type: application/octet-stream\r\n\r\n");
            if (fb.buf && fb.buf->data && fb.len > 0u) {
                mora_sb_push_bytes(&sb, (const char *)(fb.buf->data + fb.off), fb.len);
            }
            mora_sb_push_str(&sb, "\r\n");
        }
    }
    mora_sb_push_str(&sb, "--");
    mora_sb_push_str(&sb, b);
    mora_sb_push_str(&sb, "--\r\n");

    MoraBytes out = mora_bytes_from_raw((const uint8_t *)sb.buf, sb.len);
    free(sb.buf);
    return out;
}

static size_t mora_http_find_bytes(const uint8_t *hay, size_t hay_len, const uint8_t *needle, size_t needle_len) {
    if (needle_len == 0u || hay_len < needle_len) return (size_t)-1;
    for (size_t i = 0; i + needle_len <= hay_len; i++) {
        if (memcmp(hay + i, needle, needle_len) == 0) return i;
    }
    return (size_t)-1;
}

static MoraMap mora_http_multipart_parse(MoraArena *a, const char *boundary, MoraBytes body) {
    MoraMap out = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(MoraBytes));
    if (!boundary || !boundary[0] || !body.buf || !body.buf->data || body.len == 0u) {
        return out;
    }
    size_t blen = strlen(boundary);
    char *marker = (char *)malloc(blen + 3u);
    if (!marker) { fprintf(stderr, "mora native OOM (multipart)\n"); exit(1); }
    marker[0] = '-';
    marker[1] = '-';
    memcpy(marker + 2, boundary, blen);
    marker[blen + 2] = '\0';
    size_t mlen = blen + 2u;

    const uint8_t *data = body.buf->data + body.off;
    size_t total = body.len;
    size_t pos = mora_http_find_bytes(data, total, (const uint8_t *)marker, mlen);
    if (pos == (size_t)-1) {
        free(marker);
        return out;
    }
    pos += mlen;
    while (pos < total) {
        size_t next = mora_http_find_bytes(data + pos, total - pos, (const uint8_t *)marker, mlen);
        size_t part_end = (next == (size_t)-1) ? total : (pos + next);
        const uint8_t *part = data + pos;
        size_t plen = part_end - pos;

        if (plen >= 2u && part[0] == '-' && part[1] == '-') {
            break;
        }
        if (plen >= 2u && part[0] == '\r' && part[1] == '\n') {
            part += 2u;
            plen -= 2u;
        } else if (plen >= 1u && part[0] == '\n') {
            part += 1u;
            plen -= 1u;
        }

        const uint8_t crlfcrlf[4] = {'\r', '\n', '\r', '\n'};
        const uint8_t lflf[2] = {'\n', '\n'};
        size_t sep = mora_http_find_bytes(part, plen, crlfcrlf, 4u);
        size_t sep_len = 4u;
        if (sep == (size_t)-1) {
            sep = mora_http_find_bytes(part, plen, lflf, 2u);
            sep_len = 2u;
        }
        if (sep != (size_t)-1) {
            const char *hdrs = (const char *)part;
            const uint8_t *val = part + sep + sep_len;
            size_t vlen = plen - sep - sep_len;
            if (vlen >= 2u && val[vlen - 2u] == '\r' && val[vlen - 1u] == '\n') {
                vlen -= 2u;
            } else if (vlen >= 1u && val[vlen - 1u] == '\n') {
                vlen -= 1u;
            }

            /* Extract name="..." from headers */
            const char *name_found = NULL;
            size_t hpos = 0u;
            while (hpos < sep) {
                const char *nl = (const char *)memchr(hdrs + hpos, '\n', sep - hpos);
                size_t line_len = nl ? (size_t)(nl - (hdrs + hpos)) : (sep - hpos);
                if (line_len >= 19u && mora_http_starts_with_ci(hdrs + hpos, "content-disposition")) {
                    const char *line = hdrs + hpos;
                    for (size_t j = 0; j + 6u <= line_len; j++) {
                        if (memcmp(line + j, "name=\"", 6u) == 0) {
                            size_t ns = j + 6u;
                            size_t ne = ns;
                            while (ne < line_len && line[ne] != '"') ne++;
                            name_found = mora_http_arena_slice(a, line + ns, ne - ns);
                            break;
                        }
                    }
                    if (name_found) break;
                }
                hpos += nl ? (line_len + 1u) : line_len;
            }
            if (name_found) {
                MoraBytes vb = mora_bytes_from_raw(val, vlen);
                mora_map_set_raw(&out, MORA_KEY_STR, sizeof(const char *), sizeof(MoraBytes), &name_found, &vb, NULL);
            }
        }
        if (next == (size_t)-1) break;
        pos = part_end + mlen;
    }

    free(marker);
    return out;
}

#ifdef MORA_HAS_CONC
typedef struct {
    MoraArena *a;
    MoraChan *ch;
    MoraStrBuf raw_buf;
    bool bom_checked;
    bool has_event;
    MoraStrBuf cur_event;
    bool has_data;
    MoraStrBuf data_buf;
    MoraStrBuf last_id;
    bool has_retry;
    MoraStrBuf cur_retry;
    /* incremental chunked decoder */
    bool is_chunked;
    int chunk_phase; /* 0 = reading size line, 1 = reading data, 2 = reading CRLF, 3 = done */
    size_t chunk_rem;
    MoraStrBuf chunk_line;
} MoraSseParser;

static void mora_sse_parser_init(MoraSseParser *p, MoraArena *a, MoraChan *ch, bool is_chunked) {
    memset(p, 0, sizeof(*p));
    p->a = a;
    p->ch = ch;
    mora_sb_init(&p->raw_buf);
    mora_sb_init(&p->cur_event);
    mora_sb_init(&p->data_buf);
    mora_sb_init(&p->last_id);
    mora_sb_init(&p->cur_retry);
    mora_sb_init(&p->chunk_line);
    p->is_chunked = is_chunked;
}

static void mora_sse_parser_free(MoraSseParser *p) {
    free(p->raw_buf.buf);
    free(p->cur_event.buf);
    free(p->data_buf.buf);
    free(p->last_id.buf);
    free(p->cur_retry.buf);
    free(p->chunk_line.buf);
}

static bool mora_sse_flush_event(MoraSseParser *p) {
    bool had_event = p->has_event;
    bool had_retry = p->has_retry;
    p->has_event = false;
    p->has_retry = false;
    if (!p->has_data) {
        p->cur_event.len = 0u;
        p->cur_retry.len = 0u;
        return true;
    }
    const char *ev_name = had_event
        ? mora_http_arena_slice(p->a, p->cur_event.buf ? p->cur_event.buf : "", p->cur_event.len)
        : "message";
    const char *data_str = mora_http_arena_slice(p->a, p->data_buf.buf ? p->data_buf.buf : "", p->data_buf.len);
    const char *id_str = mora_http_arena_slice(p->a, p->last_id.buf ? p->last_id.buf : "", p->last_id.len);

    MoraMap m = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    const char *k_ev = "event";
    const char *k_data = "data";
    const char *k_id = "id";
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k_ev, &ev_name, NULL);
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k_data, &data_str, NULL);
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k_id, &id_str, NULL);
    if (had_retry) {
        const char *k_ret = "retry";
        const char *ret_str = mora_http_arena_slice(p->a, p->cur_retry.buf ? p->cur_retry.buf : "", p->cur_retry.len);
        mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k_ret, &ret_str, NULL);
    }

    p->cur_event.len = 0u;
    p->cur_retry.len = 0u;
    p->data_buf.len = 0u;
    p->has_data = false;

    return mora_chan_send(p->ch, &m, false);
}

static bool mora_sse_process_line(MoraSseParser *p, const char *line, size_t len) {
    if (len == 0u) {
        return mora_sse_flush_event(p);
    }
    if (line[0] == ':') {
        return true;
    }
    const char *colon = (const char *)memchr(line, ':', len);
    const char *field = line;
    size_t flen = colon ? (size_t)(colon - line) : len;
    const char *val = colon ? (colon + 1) : "";
    size_t vlen = colon ? (len - flen - 1u) : 0u;
    if (vlen > 0u && val[0] == ' ') {
        val++;
        vlen--;
    }
    if (flen == 5u && memcmp(field, "event", 5u) == 0) {
        p->cur_event.len = 0u;
        if (vlen > 0u) mora_sb_push_bytes(&p->cur_event, val, vlen);
        p->has_event = true;
    } else if (flen == 4u && memcmp(field, "data", 4u) == 0) {
        if (p->has_data) {
            mora_sb_push_bytes(&p->data_buf, "\n", 1u);
        }
        if (vlen > 0u) mora_sb_push_bytes(&p->data_buf, val, vlen);
        p->has_data = true;
    } else if (flen == 2u && memcmp(field, "id", 2u) == 0) {
        if (memchr(val, '\0', vlen) == NULL) {
            p->last_id.len = 0u;
            if (vlen > 0u) mora_sb_push_bytes(&p->last_id, val, vlen);
        }
    } else if (flen == 5u && memcmp(field, "retry", 5u) == 0 && vlen > 0u) {
        bool all_digits = true;
        for (size_t i = 0u; i < vlen; i++) {
            if (val[i] < '0' || val[i] > '9') {
                all_digits = false;
                break;
            }
        }
        if (all_digits) {
            p->cur_retry.len = 0u;
            mora_sb_push_bytes(&p->cur_retry, val, vlen);
            p->has_retry = true;
        }
    }
    return true;
}

static bool mora_sse_drain_lines(MoraSseParser *p, bool eof) {
    if (!p->bom_checked && (p->raw_buf.len >= 3u || eof)) {
        if (p->raw_buf.len >= 3u &&
            (unsigned char)p->raw_buf.buf[0] == 0xEFu &&
            (unsigned char)p->raw_buf.buf[1] == 0xBBu &&
            (unsigned char)p->raw_buf.buf[2] == 0xBFu) {
            memmove(p->raw_buf.buf, p->raw_buf.buf + 3u, p->raw_buf.len - 3u);
            p->raw_buf.len -= 3u;
        }
        p->bom_checked = true;
    }
    size_t start = 0u;
    while (start < p->raw_buf.len) {
        size_t pos = start;
        bool found = false;
        while (pos < p->raw_buf.len) {
            if (p->raw_buf.buf[pos] == '\n' || p->raw_buf.buf[pos] == '\r') {
                found = true;
                break;
            }
            pos++;
        }
        if (!found) break;
        size_t consume_end;
        if (p->raw_buf.buf[pos] == '\r') {
            if (pos + 1u < p->raw_buf.len) {
                consume_end = (p->raw_buf.buf[pos + 1u] == '\n') ? (pos + 2u) : (pos + 1u);
            } else if (eof) {
                consume_end = pos + 1u;
            } else {
                break;
            }
        } else {
            consume_end = pos + 1u;
        }
        if (!mora_sse_process_line(p, p->raw_buf.buf + start, pos - start)) {
            return false;
        }
        start = consume_end;
    }
    if (start > 0u) {
        size_t rem = p->raw_buf.len - start;
        if (rem > 0u) memmove(p->raw_buf.buf, p->raw_buf.buf + start, rem);
        p->raw_buf.len = rem;
    }
    return true;
}

static bool mora_sse_feed_decoded(MoraSseParser *p, const char *data, size_t len) {
    if (len > 0u) mora_sb_push_bytes(&p->raw_buf, data, len);
    return mora_sse_drain_lines(p, false);
}

static bool mora_sse_feed_wire(MoraSseParser *p, const char *data, size_t len) {
    if (!p->is_chunked) {
        return mora_sse_feed_decoded(p, data, len);
    }
    size_t i = 0u;
    while (i < len && p->chunk_phase != 3) {
        if (p->chunk_phase == 0) {
            char c = data[i++];
            if (c == '\n') {
                size_t llen = p->chunk_line.len;
                while (llen > 0u && (p->chunk_line.buf[llen - 1u] == '\r' || p->chunk_line.buf[llen - 1u] == ' ')) {
                    llen--;
                }
                p->chunk_line.buf[llen] = '\0';
                char *semi = strchr(p->chunk_line.buf, ';');
                if (semi) *semi = '\0';
                size_t csz = (size_t)strtoull(p->chunk_line.buf, NULL, 16);
                p->chunk_line.len = 0u;
                if (csz == 0u) {
                    p->chunk_phase = 3;
                } else {
                    p->chunk_rem = csz;
                    p->chunk_phase = 1;
                }
            } else {
                mora_sb_push_bytes(&p->chunk_line, &c, 1u);
            }
        } else if (p->chunk_phase == 1) {
            size_t avail = len - i;
            size_t take = avail < p->chunk_rem ? avail : p->chunk_rem;
            if (!mora_sse_feed_decoded(p, data + i, take)) return false;
            i += take;
            p->chunk_rem -= take;
            if (p->chunk_rem == 0u) {
                p->chunk_phase = 2;
            }
        } else if (p->chunk_phase == 2) {
            char c = data[i++];
            if (c == '\n') {
                p->chunk_phase = 0;
            }
        }
    }
    return true;
}

static bool mora_sse_finish(MoraSseParser *p) {
    if (!mora_sse_drain_lines(p, true)) return false;
    if (p->raw_buf.len > 0u) {
        if (!mora_sse_process_line(p, p->raw_buf.buf, p->raw_buf.len)) return false;
        p->raw_buf.len = 0u;
    }
    if (p->has_data) {
        if (!mora_sse_flush_event(p)) return false;
    }
    return true;
}

typedef struct {
    MoraArena *a;
    MoraChan *ch;
    bool is_https;
    bool is_chunked;
    mora_sock_t fd;
#if !defined(_WIN32)
    void *ssl;
    void *ssl_ctx;
#else
    HINTERNET hSession;
    HINTERNET hConnect;
    HINTERNET hReq;
#endif
    char *init_data;
    size_t init_len;
} MoraSseThreadCtx;

static int mora_sse_read_some(MoraSseThreadCtx *ctx, char *buf, size_t cap, int timeout_ms) {
#if !defined(_WIN32)
    struct pollfd pfd;
    pfd.fd = ctx->fd;
    pfd.events = POLLIN;
    pfd.revents = 0;
    int pr = poll(&pfd, 1, timeout_ms);
    if (pr == 0) return -2; /* timeout, retry */
    if (pr < 0) {
        if (errno == EINTR) return -2;
        return -1;
    }
    if (ctx->is_https) {
        int n = g_mora_ssl.SSL_read(ctx->ssl, buf, (int)cap);
        if (n <= 0) {
            int err = g_mora_ssl.SSL_get_error ? g_mora_ssl.SSL_get_error(ctx->ssl, n) : 0;
            if (err == 2 || err == 3) return -2;
            return -1;
        }
        return n;
    }
    ssize_t rn = recv(ctx->fd, buf, cap, 0);
    if (rn < 0 && (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR)) return -2;
    return rn <= 0 ? -1 : (int)rn;
#else
    (void)timeout_ms;
    int rn = recv(ctx->fd, buf, (int)cap, 0);
    if (rn < 0 && WSAGetLastError() == WSAEWOULDBLOCK) {
        Sleep(10);
        return -2;
    }
    return rn <= 0 ? -1 : rn;
#endif
}

static void mora_sse_worker_run(MoraSseThreadCtx *ctx) {
    MoraSseParser parser;
    mora_sse_parser_init(&parser, ctx->a, ctx->ch, ctx->is_chunked);
    bool keep_going = true;
    if (ctx->init_data && ctx->init_len > 0u) {
        keep_going = mora_sse_feed_wire(&parser, ctx->init_data, ctx->init_len);
    }
    free(ctx->init_data);
    ctx->init_data = NULL;

    char buf[4096];
    while (keep_going && !(ctx->is_chunked && parser.chunk_phase == 3)) {
#if defined(_WIN32)
        if (ctx->is_https) {
            DWORD avail = 0;
            if (!WinHttpQueryDataAvailable(ctx->hReq, &avail) || avail == 0u) break;
            DWORD to_read = avail > (DWORD)sizeof(buf) ? (DWORD)sizeof(buf) : avail;
            DWORD read_n = 0;
            if (!WinHttpReadData(ctx->hReq, buf, to_read, &read_n) || read_n == 0u) break;
            keep_going = mora_sse_feed_decoded(&parser, buf, (size_t)read_n);
            continue;
        }
#endif
        int n = mora_sse_read_some(ctx, buf, sizeof(buf), 100);
        if (n == -2) {
            bool closed = false;
#if defined(_WIN32)
            EnterCriticalSection(&ctx->ch->cs);
            closed = ctx->ch->closed;
            LeaveCriticalSection(&ctx->ch->cs);
#else
            pthread_mutex_lock(&ctx->ch->mu);
            closed = ctx->ch->closed;
            pthread_mutex_unlock(&ctx->ch->mu);
#endif
            if (closed) break;
            continue;
        }
        if (n <= 0) break;
        keep_going = mora_sse_feed_wire(&parser, buf, (size_t)n);
    }

    if (keep_going) {
        (void)mora_sse_finish(&parser);
    }
    mora_sse_parser_free(&parser);
    mora_chan_close(ctx->ch);

#if defined(_WIN32)
    if (ctx->is_https) {
        WinHttpCloseHandle(ctx->hReq);
        WinHttpCloseHandle(ctx->hConnect);
        WinHttpCloseHandle(ctx->hSession);
    } else {
        mora_sock_close(ctx->fd);
    }
#else
    if (ctx->is_https) {
        if (g_mora_ssl.SSL_shutdown) (void)g_mora_ssl.SSL_shutdown(ctx->ssl);
        g_mora_ssl.SSL_free(ctx->ssl);
        g_mora_ssl.SSL_CTX_free(ctx->ssl_ctx);
    }
    mora_sock_close(ctx->fd);
#endif
    free(ctx);
}

#if defined(_WIN32)
static unsigned __stdcall mora_sse_win_entry(void *arg) {
    mora_sse_worker_run((MoraSseThreadCtx *)arg);
    return 0u;
}
#else
static void *mora_sse_posix_entry(void *arg) {
    mora_sse_worker_run((MoraSseThreadCtx *)arg);
    return NULL;
}
#endif

static MoraChan *mora_http_sse(
    MoraArena *a,
    const char *url,
    MoraMap headers,
    const char *body,
    bool has_body,
    const char *method
) {
    const char *eff_method = (method && method[0]) ? method : "GET";
    mora_http_validate_method(eff_method);
    bool has_ct_header = false;
    bool has_hdrs = headers.buf != NULL && headers.buf->len > 0u;
    mora_http_validate_headers(headers, has_hdrs, &has_ct_header);

    bool is_https = false;
    char host[256];
    char port[32];
    char host_hdr[300];
    char target[2048];
    mora_http_parse_url(
        url ? url : "",
        &is_https,
        host,
        sizeof(host),
        port,
        sizeof(port),
        host_hdr,
        sizeof(host_hdr),
        target,
        sizeof(target)
    );

    MoraChan *ch = mora_chan_new(sizeof(MoraMap), true, 64LL);
    MoraSseThreadCtx *ctx = (MoraSseThreadCtx *)calloc(1u, sizeof(MoraSseThreadCtx));
    if (!ctx) { fprintf(stderr, "mora native OOM (sse ctx)\n"); exit(1); }
    ctx->a = a;
    ctx->ch = ch;
    ctx->is_https = is_https;

#if defined(_WIN32)
    if (is_https) {
        HINTERNET hSession = WinHttpOpen(L"mora-native/0.4", WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
        if (!hSession) { fprintf(stderr, "error[E0401]: WinHttpOpen gagal untuk %s\n", url); exit(1); }
        wchar_t *w_host = mora_http_to_wide(host);
        wchar_t *w_method = mora_http_to_wide(eff_method);
        wchar_t *w_target = mora_http_to_wide(target);
        INTERNET_PORT w_port = (INTERNET_PORT)strtoul(port, NULL, 10);
        HINTERNET hConnect = WinHttpConnect(hSession, w_host, w_port, 0);
        free(w_host);
        if (!hConnect) { fprintf(stderr, "error[E0401]: WinHttpConnect gagal untuk %s\n", url); exit(1); }
        HINTERNET hReq = WinHttpOpenRequest(hConnect, w_method, w_target, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
        free(w_method);
        free(w_target);
        if (!hReq) { fprintf(stderr, "error[E0401]: WinHttpOpenRequest gagal untuk %s\n", url); exit(1); }
        (void)WinHttpAddRequestHeaders(hReq, L"Accept: text/event-stream\r\n", (DWORD)-1L, WINHTTP_ADDREQ_FLAG_ADD);
        if (has_hdrs && headers.buf) {
            MoraStrBuf hsb;
            mora_sb_init(&hsb);
            for (size_t i = 0u; i < headers.buf->len; i++) {
                const char *k = *(const char **)(headers.buf->keys + i * headers.buf->key_size);
                const char *v = *(const char **)(headers.buf->vals + i * headers.buf->val_size);
                mora_sb_push_str(&hsb, k);
                mora_sb_push_str(&hsb, ": ");
                mora_sb_push_str(&hsb, v);
                mora_sb_push_str(&hsb, "\r\n");
            }
            wchar_t *wh = mora_http_to_wide(hsb.buf ? hsb.buf : "");
            (void)WinHttpAddRequestHeaders(hReq, wh, (DWORD)-1L, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE);
            free(wh);
            free(hsb.buf);
        }
        const char *bptr = (has_body && body) ? body : NULL;
        DWORD blen = (has_body && body) ? (DWORD)strlen(body) : 0u;
        if (!WinHttpSendRequest(hReq, WINHTTP_NO_ADDITIONAL_HEADERS, 0, (LPVOID)bptr, blen, blen, 0) ||
            !WinHttpReceiveResponse(hReq, NULL)) {
            fprintf(stderr, "error[E0401]: koneksi SSE gagal untuk %s\n", url);
            exit(1);
        }
        DWORD status_dw = 0, st_sz = sizeof(status_dw);
        (void)WinHttpQueryHeaders(hReq, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &status_dw, &st_sz, WINHTTP_NO_HEADER_INDEX);
        if (status_dw < 200 || status_dw >= 300) {
            fprintf(stderr, "error[E0401]: http.sse %s status %lu\n", url, (unsigned long)status_dw);
            exit(1);
        }
        ctx->hSession = hSession;
        ctx->hConnect = hConnect;
        ctx->hReq = hReq;
        uintptr_t h = _beginthreadex(NULL, 0, mora_sse_win_entry, ctx, 0, NULL);
        if (h) CloseHandle((HANDLE)h);
        return ch;
    }
#endif

    int64_t deadline = mora_rt_now_ms() + 30000LL;
    mora_sock_t fd = mora_http_client_connect_tcp(host, port, url, deadline);
    ctx->fd = fd;

#if !defined(_WIN32)
    if (is_https) {
        if (!mora_ssl_ensure_loaded()) {
            mora_sock_close(fd);
            fprintf(stderr, "error[E0401]: OpenSSL (libssl) tidak ditemukan untuk HTTPS '%s'\n", url);
            exit(1);
        }
        void *ssl_ctx = g_mora_ssl.SSL_CTX_new(g_mora_ssl.TLS_client_method());
        if (!ssl_ctx) {
            mora_sock_close(fd);
            fprintf(stderr, "error[E0401]: gagal membuat SSL_CTX untuk '%s'\n", url);
            exit(1);
        }
        if (g_mora_ssl.SSL_CTX_set_default_verify_paths) {
            (void)g_mora_ssl.SSL_CTX_set_default_verify_paths(ssl_ctx);
        }
        if (g_mora_ssl.SSL_CTX_set_verify) {
            g_mora_ssl.SSL_CTX_set_verify(ssl_ctx, 1, NULL);
        }
        void *ssl = g_mora_ssl.SSL_new(ssl_ctx);
        g_mora_ssl.SSL_set_fd(ssl, fd);
        if (g_mora_ssl.SSL_connect(ssl) <= 0) {
            fprintf(stderr, "error[E0401]: TLS handshake SSE gagal untuk %s\n", url);
            exit(1);
        }
        ctx->ssl_ctx = ssl_ctx;
        ctx->ssl = ssl;
    }
#endif

    MoraStrBuf req;
    mora_sb_init(&req);
    mora_sb_push_str(&req, eff_method);
    mora_sb_push_str(&req, " ");
    mora_sb_push_str(&req, target);
    mora_sb_push_str(&req, " HTTP/1.1\r\nHost: ");
    mora_sb_push_str(&req, host_hdr);
    mora_sb_push_str(&req, "\r\nUser-Agent: mora-native/0.4\r\nConnection: close\r\n");
    bool has_accept = false;
    if (has_hdrs && headers.buf) {
        for (size_t i = 0u; i < headers.buf->len; i++) {
            const char *k = *(const char **)(headers.buf->keys + i * headers.buf->key_size);
            const char *v = *(const char **)(headers.buf->vals + i * headers.buf->val_size);
            if (mora_ascii_ieq(k, "accept")) has_accept = true;
            mora_sb_push_str(&req, k);
            mora_sb_push_str(&req, ": ");
            mora_sb_push_str(&req, v);
            mora_sb_push_str(&req, "\r\n");
        }
    }
    if (!has_accept) {
        mora_sb_push_str(&req, "Accept: text/event-stream\r\n");
    }
    size_t blen = (has_body && body) ? strlen(body) : 0u;
    if (has_body && blen > 0u) {
        if (!has_ct_header) {
            mora_sb_push_str(&req, "Content-Type: application/json\r\n");
        }
        char cl_buf[64];
        snprintf(cl_buf, sizeof(cl_buf), "Content-Length: %llu\r\n", (unsigned long long)blen);
        mora_sb_push_str(&req, cl_buf);
    }
    mora_sb_push_str(&req, "\r\n");
    if (has_body && blen > 0u && body) {
        mora_sb_push_bytes(&req, body, blen);
    }

    MoraPlainIoCtx pctx = {fd, deadline, url};
#if !defined(_WIN32)
    MoraSslIoCtx sctx = {ctx->ssl, fd, deadline};
    int wrc = is_https ? mora_ssl_io_write(&sctx, req.buf, req.len)
                       : mora_plain_io_write(&pctx, req.buf, req.len);
#else
    int wrc = mora_plain_io_write(&pctx, req.buf, req.len);
#endif
    free(req.buf);
    if (wrc != 0) {
        fprintf(stderr, "error[E0401]: gagal mengirim request SSE ke %s\n", url);
        exit(1);
    }

    MoraStrBuf hdr_raw;
    mora_sb_init(&hdr_raw);
    size_t hdr_end = 0u;
    char tmp[1024];
    for (;;) {
        int rn = 0;
#if !defined(_WIN32)
        if (is_https) rn = mora_ssl_io_read(&sctx, tmp, sizeof(tmp));
        else
#endif
        rn = mora_plain_io_read(&pctx, tmp, sizeof(tmp));
        if (rn <= 0) break;
        mora_sb_push_bytes(&hdr_raw, tmp, (size_t)rn);
        if (mora_http_find_hdr_end(hdr_raw.buf, hdr_raw.len, &hdr_end)) {
            break;
        }
        if (hdr_raw.len > 65536u) {
            free(hdr_raw.buf);
            fprintf(stderr, "error[E0401]: header SSE terlalu besar dari %s\n", url);
            exit(1);
        }
    }
    if (hdr_end == 0u) {
        free(hdr_raw.buf);
        fprintf(stderr, "error[E0401]: response SSE tidak valid dari %s\n", url);
        exit(1);
    }

    const char *sp1 = (const char *)memchr(hdr_raw.buf, ' ', hdr_end);
    int64_t status = sp1 ? (int64_t)strtoll(sp1 + 1, NULL, 10) : 0;
    if (status < 200 || status >= 300) {
        free(hdr_raw.buf);
        fprintf(stderr, "error[E0401]: http.sse %s status %lld\n", url, (long long)status);
        exit(1);
    }

    size_t hdr_limit = hdr_end;
    const char *cur = hdr_raw.buf;
    const char *end_hdr = hdr_raw.buf + hdr_limit;
    const char *first_nl = (const char *)memchr(cur, '\n', (size_t)(end_hdr - cur));
    cur = first_nl ? (first_nl + 1) : end_hdr;
    while (cur < end_hdr) {
        const char *nl = (const char *)memchr(cur, '\n', (size_t)(end_hdr - cur));
        size_t llen = nl ? (size_t)(nl - cur) : (size_t)(end_hdr - cur);
        if (llen >= 17u && mora_http_starts_with_ci(cur, "transfer-encoding")) {
            for (size_t k = 0u; k + 7u <= llen; k++) {
                if (mora_http_starts_with_ci(cur + k, "chunked")) {
                    ctx->is_chunked = true;
                    break;
                }
            }
        }
        cur = nl ? (nl + 1) : end_hdr;
    }

    if (hdr_raw.len > hdr_end) {
        ctx->init_len = hdr_raw.len - hdr_end;
        ctx->init_data = (char *)malloc(ctx->init_len);
        if (ctx->init_data) memcpy(ctx->init_data, hdr_raw.buf + hdr_end, ctx->init_len);
    }
    free(hdr_raw.buf);

#if defined(_WIN32)
    uintptr_t h = _beginthreadex(NULL, 0, mora_sse_win_entry, ctx, 0, NULL);
    if (h) CloseHandle((HANDLE)h);
#else
    pthread_t th;
    if (pthread_create(&th, NULL, mora_sse_posix_entry, ctx) == 0) {
        pthread_detach(th);
    } else {
        mora_chan_close(ch);
        free(ctx->init_data);
        free(ctx);
    }
#endif
    return ch;
}
#endif

static MoraHttpResponse mora_http_request_ex(
    MoraArena *a,
    const char *method,
    const char *url,
    MoraMap headers,
    const char *body,
    MoraMap opts
) {
    bool follow_redirects = true;
    const char *proxy_url = NULL;
    const char *ca_bundle = NULL;
    bool has_timeout = false;
    int64_t timeout_ms = 30000;

    if (opts.buf) {
        for (size_t i = 0; i < opts.buf->len; i++) {
            const char *k = *(const char **)(opts.buf->keys + i * opts.buf->key_size);
            const char *v = *(const char **)(opts.buf->vals + i * opts.buf->val_size);
            if (!k || !v) continue;
            if (strcmp(k, "follow_redirects") == 0) {
                if (strcmp(v, "false") == 0 || strcmp(v, "0") == 0) follow_redirects = false;
                else if (strcmp(v, "true") == 0 || strcmp(v, "1") == 0) follow_redirects = true;
            } else if (strcmp(k, "proxy") == 0) {
                if (v[0] != '\0') proxy_url = v;
            } else if (strcmp(k, "ca_bundle") == 0) {
                if (v[0] != '\0') ca_bundle = v;
            } else if (strcmp(k, "timeout_ms") == 0) {
                char *endp = NULL;
                long long tv = strtoll(v, &endp, 10);
                if (endp && endp != v) {
                    has_timeout = true;
                    timeout_ms = (int64_t)tv;
                }
            }
        }
    }

    size_t blen = body ? strlen(body) : 0u;
    return mora_http_client_request_ex2(
        a,
        method,
        url,
        headers,
        true,
        body,
        blen,
        blen > 0u,
        has_timeout,
        timeout_ms,
        false,
        follow_redirects,
        proxy_url,
        ca_bundle,
        NULL
    );
}

static MoraMap mora_http_parse_cookies(MoraArena *a, const char *header_val) {
    MoraMap out = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    if (!header_val) return out;
    const char *p = header_val;
    while (*p) {
        const char *semi = strchr(p, ';');
        size_t seg_len = semi ? (size_t)(semi - p) : strlen(p);
        const char *eq = (const char *)memchr(p, '=', seg_len);
        if (eq) {
            const char *k = mora_http_arena_trim(a, p, (size_t)(eq - p));
            const char *v = mora_http_arena_trim(a, eq + 1, seg_len - (size_t)(eq - p) - 1u);
            if (k[0] != '\0') {
                mora_map_set_raw(&out, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k, &v, NULL);
            }
        }
        if (!semi) break;
        p = semi + 1;
    }
    return out;
}

static const char *mora_http_cookie_header(MoraArena *a, MoraMap cookies) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    if (cookies.buf) {
        for (size_t i = 0; i < cookies.buf->len; i++) {
            const char *k = *(const char **)(cookies.buf->keys + i * cookies.buf->key_size);
            const char *v = *(const char **)(cookies.buf->vals + i * cookies.buf->val_size);
            if (i > 0u) mora_sb_push_str(&sb, "; ");
            if (k) mora_sb_push_str(&sb, k);
            mora_sb_push_str(&sb, "=");
            if (v) mora_sb_push_str(&sb, v);
        }
    }
    char *res = (char *)mora_arena_alloc(a, sb.len + 1u);
    if (sb.len > 0u && sb.buf) memcpy(res, sb.buf, sb.len);
    res[sb.len] = '\0';
    free(sb.buf);
    return res;
}
