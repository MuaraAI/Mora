#if defined(_WIN32)
#define MORA_SOCK_WIN 1
#else
#define MORA_SOCK_WIN 0
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <signal.h>
#include <sys/socket.h>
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
static void mora_sock_init_once(void) {
    static bool initialized = false;
    if (!initialized) {
        WSADATA wsa;
        if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
            fprintf(stderr, "error[E0401]: WSAStartup gagal: %d\n", WSAGetLastError());
            exit(1);
        }
        initialized = true;
    }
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
static void mora_sock_init_once(void) {
    signal(SIGPIPE, SIG_IGN);
}
#endif

typedef struct {
    mora_sock_t fd;
    char *rbuf;
    size_t rlen;
    size_t rcap;
} MoraHttpClient;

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
static int mora_http_try_dispatch_client(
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
                if (strcmp(k, "content-length") == 0) {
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

    MoraHttpResponse resp = handler(pool, req);

    const char *resp_body = resp.f_body ? resp.f_body : "";
    size_t body_len = strlen(resp_body);
    const char *ct = (resp.f_content_type && resp.f_content_type[0])
        ? resp.f_content_type
        : "text/plain; charset=utf-8";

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
            mora_sb_push_str(&sb, k);
            mora_sb_push_str(&sb, ": ");
            mora_sb_push_str(&sb, v);
            mora_sb_push_str(&sb, "\r\n");
        }
    }
    mora_sb_push_str(&sb, "\r\n");
    if (body_len > 0) mora_sb_push_bytes(&sb, resp_body, body_len);

    bool ok = sb.buf ? mora_http_write_all(c->fd, sb.buf, sb.len) : false;
    free(sb.buf);
    return ok ? 1 : -1;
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

static void mora_http_serve_raw(
    MoraArenaPool *pool,
    const char *addr,
    MoraHttpHandlerFn handler,
    int64_t workers
) {
    (void)workers;
    mora_sock_t listen_fd = mora_http_listen_tcp(addr);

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

        int prc = mora_sock_poll(pfds, nfds, -1);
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
    }

    for (int i = 0; i < MORA_HTTP_MAX_CLIENTS; i++) {
        mora_http_client_close(&clients[i]);
    }
    mora_sock_close(listen_fd);
}
