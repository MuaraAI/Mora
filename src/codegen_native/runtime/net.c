#include <errno.h>
#if defined(_WIN32)
typedef SOCKET mora_net_fd_t;
#define MORA_NET_INVALID_FD INVALID_SOCKET
#define mora_net_fd_valid(s) ((s) != INVALID_SOCKET)
#define mora_net_fd_close(s) closesocket(s)
#else
#include <arpa/inet.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <unistd.h>
typedef int mora_net_fd_t;
#define MORA_NET_INVALID_FD (-1)
#define mora_net_fd_valid(s) ((s) >= 0)
#define mora_net_fd_close(s) close(s)
#endif

typedef struct MoraTcpStream {
    mora_net_fd_t fd;
    char *local_addr;
    char *peer_addr;
    bool closed;
    MoraRtMutex rd_lock;
    MoraRtMutex wr_lock;
    char *rbuf;
    size_t rlen;
    size_t rcap;
    bool eof;
    int64_t timeout_ms;
#if !defined(_WIN32)
    int close_pipe[2];
#endif
    void *ssl;
    MoraRtMutex ssl_lock;
    struct MoraTcpStream *alloc_next;
} MoraTcpStream;

typedef struct MoraTcpListener {
    mora_net_fd_t fd;
    char *local_addr;
    bool closed;
    MoraRtMutex lock;
#if !defined(_WIN32)
    int close_pipe[2];
#endif
    struct MoraTcpListener *alloc_next;
} MoraTcpListener;

typedef struct MoraUdpSocket {
    mora_net_fd_t fd;
    char *local_addr;
    char *last_peer;
    bool closed;
    MoraRtMutex lock;
    struct MoraUdpSocket *alloc_next;
} MoraUdpSocket;

static MoraRtMutex g_mora_net_alloc_lock = MORA_RT_MUTEX_INIT;
static MoraTcpListener *g_mora_all_tcp_listeners = NULL;
static MoraTcpStream *g_mora_all_tcp_streams = NULL;
static MoraUdpSocket *g_mora_all_udp_sockets = NULL;
static bool g_mora_net_initialized = false;

static void mora_net_init_once(void) {
    mora_rt_mutex_lock(&g_mora_net_alloc_lock);
    if (!g_mora_net_initialized) {
#if defined(_WIN32)
        WSADATA wsa;
        if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
            mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
            fprintf(stderr, "error[E0401]: WSAStartup net gagal: %d\n", WSAGetLastError());
            exit(1);
        }
#else
        signal(SIGPIPE, SIG_IGN);
#endif
        g_mora_net_initialized = true;
    }
    mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
}

static char *mora_net_strdup(const char *s) {
    const char *src = s ? s : "";
    size_t n = strlen(src);
    char *copy = (char *)malloc(n + 1u);
    if (!copy) { fprintf(stderr, "mora native OOM (net strdup)\n"); exit(1); }
    memcpy(copy, src, n + 1u);
    return copy;
}

static void mora_net_set_nonblock(mora_net_fd_t fd) {
#if defined(_WIN32)
    u_long nb = 1u;
    (void)ioctlsocket(fd, FIONBIO, &nb);
#else
    int fl = fcntl(fd, F_GETFL, 0);
    if (fl >= 0) (void)fcntl(fd, F_SETFL, fl | O_NONBLOCK);
#endif
}

static void mora_net_set_blocking(mora_net_fd_t fd) {
#if defined(_WIN32)
    u_long nb = 0u;
    (void)ioctlsocket(fd, FIONBIO, &nb);
#else
    int fl = fcntl(fd, F_GETFL, 0);
    if (fl >= 0) (void)fcntl(fd, F_SETFL, fl & ~O_NONBLOCK);
#endif
}

static bool mora_net_would_block(void) {
#if defined(_WIN32)
    int e = WSAGetLastError();
    return e == WSAEWOULDBLOCK || e == WSAEINPROGRESS;
#else
    return errno == EAGAIN || errno == EWOULDBLOCK || errno == EINPROGRESS;
#endif
}

static void mora_net_split_host_port(const char *addr, char *host_out, size_t host_cap, char *port_out, size_t port_cap) {
    const char *s = addr ? addr : "";
    if (s[0] == '[') {
        const char *rb = strchr(s + 1, ']');
        if (rb && rb[1] == ':') {
            size_t hlen = (size_t)(rb - (s + 1));
            if (hlen >= host_cap) hlen = host_cap - 1u;
            memcpy(host_out, s + 1, hlen);
            host_out[hlen] = '\0';
            snprintf(port_out, port_cap, "%s", rb + 2);
            return;
        }
    }
    const char *colon = strrchr(s, ':');
    if (colon) {
        size_t hlen = (size_t)(colon - s);
        if (hlen >= host_cap) hlen = host_cap - 1u;
        memcpy(host_out, s, hlen);
        host_out[hlen] = '\0';
        snprintf(port_out, port_cap, "%s", colon + 1);
        return;
    }
    fprintf(stderr, "error[E0401]: format alamat net tidak valid (harapkan host:port): '%s'\n", s);
    exit(1);
}

static void mora_net_format_sa(const struct sockaddr *sa, char *out, size_t cap) {
    if (!sa || cap == 0u) {
        if (cap > 0u) out[0] = '\0';
        return;
    }
    if (sa->sa_family == AF_INET) {
        const struct sockaddr_in *sin = (const struct sockaddr_in *)sa;
        char ip[64];
        if (inet_ntop(AF_INET, &sin->sin_addr, ip, (socklen_t)sizeof(ip))) {
            snprintf(out, cap, "%s:%u", ip, (unsigned)ntohs(sin->sin_port));
            return;
        }
    } else if (sa->sa_family == AF_INET6) {
        const struct sockaddr_in6 *sin6 = (const struct sockaddr_in6 *)sa;
        char ip[128];
        if (inet_ntop(AF_INET6, &sin6->sin6_addr, ip, (socklen_t)sizeof(ip))) {
            snprintf(out, cap, "[%s]:%u", ip, (unsigned)ntohs(sin6->sin6_port));
            return;
        }
    }
    out[0] = '\0';
}

static char *mora_net_query_local_addr(mora_net_fd_t fd) {
    struct sockaddr_storage ss;
    socklen_t slen = (socklen_t)sizeof(ss);
    char buf[160];
    if (getsockname(fd, (struct sockaddr *)&ss, &slen) == 0) {
        mora_net_format_sa((struct sockaddr *)&ss, buf, sizeof(buf));
        return mora_net_strdup(buf);
    }
    return mora_net_strdup("");
}

static char *mora_net_query_peer_addr(mora_net_fd_t fd) {
    struct sockaddr_storage ss;
    socklen_t slen = (socklen_t)sizeof(ss);
    char buf[160];
    if (getpeername(fd, (struct sockaddr *)&ss, &slen) == 0) {
        mora_net_format_sa((struct sockaddr *)&ss, buf, sizeof(buf));
        return mora_net_strdup(buf);
    }
    return mora_net_strdup("");
}

static MoraTcpStream *mora_net_alloc_stream(mora_net_fd_t fd, const char *local_addr, const char *peer_addr) {
    mora_net_set_nonblock(fd);
    MoraTcpStream *s = (MoraTcpStream *)calloc(1u, sizeof(MoraTcpStream));
    if (!s) { fprintf(stderr, "mora native OOM (tcp stream)\n"); exit(1); }
    s->fd = fd;
    s->local_addr = mora_net_strdup(local_addr);
    s->peer_addr = mora_net_strdup(peer_addr);
    s->closed = false;
    s->rd_lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
    s->wr_lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
    s->ssl_lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
#if !defined(_WIN32)
    s->close_pipe[0] = -1;
    s->close_pipe[1] = -1;
    if (pipe(s->close_pipe) == 0) {
        mora_net_set_nonblock(s->close_pipe[0]);
        mora_net_set_nonblock(s->close_pipe[1]);
    }
#endif
    mora_rt_mutex_lock(&g_mora_net_alloc_lock);
    s->alloc_next = g_mora_all_tcp_streams;
    g_mora_all_tcp_streams = s;
    mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
    return s;
}

static MoraTcpListener *mora_net_tcp_listen(const char *addr) {
    mora_net_init_once();
    char host[256], port[32];
    mora_net_split_host_port(addr, host, sizeof(host), port, sizeof(port));

    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_PASSIVE;
    int gai = getaddrinfo(host[0] ? host : NULL, port, &hints, &res);
    if (gai != 0 || !res) {
        fprintf(stderr, "error[E0401]: gagal resolve addr tcp_listen '%s'\n", addr ? addr : "");
        exit(1);
    }

    mora_net_fd_t fd = MORA_NET_INVALID_FD;
    for (struct addrinfo *ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (!mora_net_fd_valid(fd)) continue;
        int yes = 1;
        (void)setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, (const char *)&yes, sizeof(yes));
        if (bind(fd, ai->ai_addr, (socklen_t)ai->ai_addrlen) == 0 && listen(fd, 128) == 0) {
            break;
        }
        mora_net_fd_close(fd);
        fd = MORA_NET_INVALID_FD;
    }
    freeaddrinfo(res);
    if (!mora_net_fd_valid(fd)) {
        fprintf(stderr, "error[E0401]: gagal bind/listen TCP '%s'\n", addr ? addr : "");
        exit(1);
    }
    mora_net_set_nonblock(fd);

    MoraTcpListener *tl = (MoraTcpListener *)calloc(1u, sizeof(MoraTcpListener));
    if (!tl) { fprintf(stderr, "mora native OOM (tcp listener)\n"); exit(1); }
    tl->fd = fd;
    tl->local_addr = mora_net_query_local_addr(fd);
    tl->closed = false;
    tl->lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
#if !defined(_WIN32)
    tl->close_pipe[0] = -1;
    tl->close_pipe[1] = -1;
    if (pipe(tl->close_pipe) == 0) {
        mora_net_set_nonblock(tl->close_pipe[0]);
        mora_net_set_nonblock(tl->close_pipe[1]);
    }
#endif
    mora_rt_mutex_lock(&g_mora_net_alloc_lock);
    tl->alloc_next = g_mora_all_tcp_listeners;
    g_mora_all_tcp_listeners = tl;
    mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
    return tl;
}

static MoraTcpStream *mora_net_tcp_connect(const char *addr) {
    mora_net_init_once();
    char host[256], port[32];
    mora_net_split_host_port(addr, host, sizeof(host), port, sizeof(port));

    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    int gai = getaddrinfo(host, port, &hints, &res);
    if (gai != 0 || !res) {
        fprintf(stderr, "error[E0401]: gagal resolve addr tcp_connect '%s'\n", addr ? addr : "");
        exit(1);
    }
    mora_net_fd_t fd = MORA_NET_INVALID_FD;
    for (struct addrinfo *ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (!mora_net_fd_valid(fd)) continue;
        if (connect(fd, ai->ai_addr, (socklen_t)ai->ai_addrlen) == 0) {
            break;
        }
        mora_net_fd_close(fd);
        fd = MORA_NET_INVALID_FD;
    }
    freeaddrinfo(res);
    if (!mora_net_fd_valid(fd)) {
        fprintf(stderr, "error[E0401]: gagal terhubung TCP '%s'\n", addr ? addr : "");
        exit(1);
    }
    char *la = mora_net_query_local_addr(fd);
    char *pa = mora_net_query_peer_addr(fd);
    MoraTcpStream *s = mora_net_alloc_stream(fd, la, pa);
    free(la);
    free(pa);
    return s;
}

static MoraTcpStream *mora_net_tcp_connect_timeout(const char *addr, int64_t ms) {
    mora_net_init_once();
    char host[256], port[32];
    mora_net_split_host_port(addr, host, sizeof(host), port, sizeof(port));

    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, port, &hints, &res) != 0 || !res) return NULL;
    int64_t deadline = (ms > 0) ? (mora_rt_now_ms() + ms) : -1LL;
    mora_net_fd_t fd = MORA_NET_INVALID_FD;
    for (struct addrinfo *ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (!mora_net_fd_valid(fd)) continue;
        mora_net_set_nonblock(fd);
        bool ok = connect(fd, ai->ai_addr, (socklen_t)ai->ai_addrlen) == 0;
        if (!ok && mora_net_would_block()) {
            int wait = -1;
            if (deadline >= 0) {
                int64_t rem = deadline - mora_rt_now_ms();
                wait = rem < 0 ? 0 : (int)rem;
            }
#if defined(_WIN32)
            fd_set wset, eset;
            FD_ZERO(&wset); FD_ZERO(&eset);
            FD_SET(fd, &wset); FD_SET(fd, &eset);
            struct timeval tv, *tvp = NULL;
            if (wait >= 0) { tv.tv_sec = wait / 1000; tv.tv_usec = (wait % 1000) * 1000; tvp = &tv; }
            if (select(0, NULL, &wset, &eset, tvp) > 0 && FD_ISSET(fd, &wset)) {
                int err = 0; int len = (int)sizeof(err);
                ok = getsockopt(fd, SOL_SOCKET, SO_ERROR, (char *)&err, &len) == 0 && err == 0;
            }
#else
            struct pollfd pfd;
            pfd.fd = fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            if (poll(&pfd, 1, wait) > 0) {
                int err = 0; socklen_t len = (socklen_t)sizeof(err);
                ok = getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len) == 0 && err == 0;
            }
#endif
        }
        if (ok) break;
        mora_net_fd_close(fd);
        fd = MORA_NET_INVALID_FD;
        if (deadline >= 0 && mora_rt_now_ms() >= deadline) break;
    }
    freeaddrinfo(res);
    if (!mora_net_fd_valid(fd)) return NULL;
    char *la = mora_net_query_local_addr(fd);
    char *pa = mora_net_query_peer_addr(fd);
    MoraTcpStream *st = mora_net_alloc_stream(fd, la, pa);
    free(la);
    free(pa);
    st->timeout_ms = ms > 0 ? ms : 0;
    return st;
}

static void mora_net_tcp_close_listener(MoraTcpListener *tl) {
    if (!tl) return;
    mora_rt_mutex_lock(&tl->lock);
    if (!tl->closed) {
        tl->closed = true;
        if (mora_net_fd_valid(tl->fd)) {
            mora_net_fd_close(tl->fd);
            tl->fd = MORA_NET_INVALID_FD;
        }
#if !defined(_WIN32)
        if (tl->close_pipe[1] >= 0) {
            char b = 1;
            ssize_t wr = write(tl->close_pipe[1], &b, 1u);
            (void)wr;
        }
#endif
    }
    mora_rt_mutex_unlock(&tl->lock);
}

static int mora_tcp_clamp_len(size_t n) {
    return n > 0x40000000u ? 0x40000000 : (int)n;
}

/* One read from the socket or, after net.tls_upgrade, from the TLS session. Same contract as recv(). */
static int64_t mora_tcp_raw_recv(MoraTcpStream *s, void *buf, size_t n) {
#if !defined(_WIN32)
    if (s->ssl) {
        mora_rt_mutex_lock(&s->ssl_lock);
        int rc = g_mora_ssl.SSL_read(s->ssl, buf, mora_tcp_clamp_len(n));
        int err = rc > 0 ? 0 : g_mora_ssl.SSL_get_error(s->ssl, rc);
        mora_rt_mutex_unlock(&s->ssl_lock);
        if (rc > 0) return rc;
        if (err == 2 || err == 3) { errno = EAGAIN; return -1; }
        if (err == 6 || (err == 5 && rc == 0)) return 0;
        errno = EIO;
        return -1;
    }
    return (int64_t)recv(s->fd, buf, n, 0);
#else
    return (int64_t)recv(s->fd, (char *)buf, mora_tcp_clamp_len(n), 0);
#endif
}

/* Appends whatever the socket has to rbuf. Returns bytes added, 0 on EOF, -1 on error or would-block. */
static int64_t mora_tcp_pull(MoraTcpStream *s) {
    char tmp[16384];
    int64_t rn = mora_tcp_raw_recv(s, tmp, sizeof(tmp));
    if (rn > 0) {
        if (s->rlen + (size_t)rn > s->rcap) {
            size_t ncap = s->rcap == 0u ? 2048u : s->rcap * 2u;
            while (ncap < s->rlen + (size_t)rn) ncap *= 2u;
            char *nb = (char *)realloc(s->rbuf, ncap);
            if (!nb) { fprintf(stderr, "mora native OOM (tcp rbuf)\n"); exit(1); }
            s->rbuf = nb;
            s->rcap = ncap;
        }
        memcpy(s->rbuf + s->rlen, tmp, (size_t)rn);
        s->rlen += (size_t)rn;
    }
    return rn;
}

/* TLS records are larger than most reads, so a TLS stream always goes through rbuf: leftover plaintext
   must not sit inside OpenSSL where poll() on the fd cannot see it. Caller holds rd_lock. */
static int64_t mora_tcp_recv(MoraTcpStream *s, void *buf, size_t n) {
    if (!s->ssl) return mora_tcp_raw_recv(s, buf, n);
    if (s->rlen == 0u) {
        int64_t r = mora_tcp_pull(s);
        if (r <= 0) return r;
    }
    size_t take = s->rlen < n ? s->rlen : n;
    memcpy(buf, s->rbuf, take);
    size_t rem = s->rlen - take;
    if (rem > 0u) memmove(s->rbuf, s->rbuf + take, rem);
    s->rlen = rem;
    return (int64_t)take;
}

static int64_t mora_tcp_send(MoraTcpStream *s, const uint8_t *p, size_t n) {
#if !defined(_WIN32)
    if (s->ssl) {
        mora_rt_mutex_lock(&s->ssl_lock);
        int rc = g_mora_ssl.SSL_write(s->ssl, p, mora_tcp_clamp_len(n));
        int err = rc > 0 ? 0 : g_mora_ssl.SSL_get_error(s->ssl, rc);
        mora_rt_mutex_unlock(&s->ssl_lock);
        if (rc > 0) return rc;
        if (err == 2 || err == 3) { errno = EAGAIN; return -1; }
        errno = EIO;
        return -1;
    }
    return (int64_t)send(s->fd, p, n, 0);
#else
    return (int64_t)send(s->fd, (const char *)p, mora_tcp_clamp_len(n), 0);
#endif
}

static void mora_tcp_ssl_free(MoraTcpStream *s) {
#if !defined(_WIN32)
    if (!s->ssl) return;
    mora_rt_mutex_lock(&s->ssl_lock);
    if (g_mora_ssl.SSL_shutdown) (void)g_mora_ssl.SSL_shutdown(s->ssl);
    g_mora_ssl.SSL_free(s->ssl);
    s->ssl = NULL;
    mora_rt_mutex_unlock(&s->ssl_lock);
#else
    (void)s;
#endif
}

/* In-place TLS client handshake on an open stream (after a plaintext "start TLS" exchange such as
   Postgres SSLRequest). Always verifies the chain and the host name. Returns NULL or an error message. */
static const char *mora_net_tcp_tls_upgrade(MoraTcpStream *s, const char *host, const char *ca_file) {
#if defined(_WIN32)
    (void)s; (void)host; (void)ca_file;
    return "net.tls_upgrade is not supported by the Windows native runtime";
#else
    const char *err = NULL;
    void *ctx = NULL;
    void *ssl = NULL;
    struct in_addr a4;
    struct in6_addr a6;
    if (!s) return "stream is null";
    if (!host || !*host) return "server name is empty";
    if (inet_pton(AF_INET, host, &a4) == 1 || inet_pton(AF_INET6, host, &a6) == 1) {
        return "server name must be a DNS name, not an IP address";
    }
    if (!mora_ssl_ensure_loaded()) return "OpenSSL (libssl) was not found";
    if (!g_mora_ssl.SSL_CTX_set_verify || !g_mora_ssl.SSL_set1_host || !g_mora_ssl.SSL_ctrl ||
        !g_mora_ssl.SSL_get_error || !g_mora_ssl.SSL_CTX_set_default_verify_paths) {
        return "this OpenSSL build cannot verify certificates";
    }
    mora_rt_mutex_lock(&s->rd_lock);
    mora_rt_mutex_lock(&s->wr_lock);
    if (s->closed || !mora_net_fd_valid(s->fd)) { err = "stream is closed"; goto done; }
    if (s->ssl) { err = "stream already uses TLS"; goto done; }
    if (s->rlen > 0u) { err = "unread plaintext is buffered, refusing to start TLS"; goto done; }
    ctx = g_mora_ssl.SSL_CTX_new(g_mora_ssl.TLS_client_method());
    if (!ctx) { err = "SSL_CTX_new failed"; goto done; }
    int have_ca = (ca_file && *ca_file) ? 1 : 0;
    int loaded = have_ca
        ? (g_mora_ssl.SSL_CTX_load_verify_locations && g_mora_ssl.SSL_CTX_load_verify_locations(ctx, ca_file, NULL) == 1)
        : (g_mora_ssl.SSL_CTX_set_default_verify_paths(ctx) == 1);
    if (!loaded) { err = "could not load CA certificates"; goto done; }
    g_mora_ssl.SSL_CTX_set_verify(ctx, 1 /* SSL_VERIFY_PEER */, NULL);
    ssl = g_mora_ssl.SSL_new(ctx);
    if (!ssl) { err = "SSL_new failed"; goto done; }
    (void)g_mora_ssl.SSL_set_fd(ssl, s->fd);
    (void)g_mora_ssl.SSL_ctrl(ssl, 55 /* SSL_CTRL_SET_TLSEXT_HOSTNAME */, 0, (void *)host);
    if (g_mora_ssl.SSL_set1_host(ssl, host) != 1) { err = "could not set the host name to verify"; goto done; }
    int64_t deadline = mora_rt_now_ms() + (s->timeout_ms > 0 ? s->timeout_ms : 30000);
    for (;;) {
        int rc = g_mora_ssl.SSL_connect(ssl);
        if (rc == 1) break;
        int e = g_mora_ssl.SSL_get_error(ssl, rc);
        int64_t rem = deadline - mora_rt_now_ms();
        if ((e == 2 || e == 3) && rem > 0) {
            struct pollfd pfd;
            pfd.fd = s->fd;
            pfd.events = (e == 3) ? POLLOUT : POLLIN;
            pfd.revents = 0;
            (void)poll(&pfd, 1, (int)(rem > 1000 ? 1000 : rem));
            continue;
        }
        err = "TLS handshake failed (certificate, host name or protocol error)";
        goto done;
    }
    s->ssl = ssl;
    ssl = NULL;
done:
    if (ssl) g_mora_ssl.SSL_free(ssl);
    if (ctx) g_mora_ssl.SSL_CTX_free(ctx);
    mora_rt_mutex_unlock(&s->wr_lock);
    mora_rt_mutex_unlock(&s->rd_lock);
    return err;
#endif
}

static void mora_net_tcp_close_stream(MoraTcpStream *s) {
    if (!s) return;
    s->closed = true;
    mora_rt_mutex_lock(&s->rd_lock);
    mora_rt_mutex_lock(&s->wr_lock);
    mora_tcp_ssl_free(s);
    if (mora_net_fd_valid(s->fd)) {
        mora_net_fd_close(s->fd);
        s->fd = MORA_NET_INVALID_FD;
    }
#if !defined(_WIN32)
    if (s->close_pipe[1] >= 0) {
        char b = 1;
        ssize_t wr = write(s->close_pipe[1], &b, 1u);
        (void)wr;
    }
#endif
    mora_rt_mutex_unlock(&s->wr_lock);
    mora_rt_mutex_unlock(&s->rd_lock);
}

static bool mora_tcp_try_accept_nonblock(MoraTcpListener *tl, MoraTcpStream **out_stream, bool *out_is_some) {
    if (!tl) {
        *out_is_some = false;
        *out_stream = NULL;
        return true;
    }
    mora_rt_mutex_lock(&tl->lock);
    if (tl->closed || !mora_net_fd_valid(tl->fd)) {
        mora_rt_mutex_unlock(&tl->lock);
        *out_is_some = false;
        *out_stream = NULL;
        return true;
    }
    struct sockaddr_storage ss;
    socklen_t slen = (socklen_t)sizeof(ss);
    mora_net_fd_t cfd = accept(tl->fd, (struct sockaddr *)&ss, &slen);
    mora_rt_mutex_unlock(&tl->lock);
    if (mora_net_fd_valid(cfd)) {
        char peer[160];
        mora_net_format_sa((struct sockaddr *)&ss, peer, sizeof(peer));
        char *la = mora_net_query_local_addr(cfd);
        *out_stream = mora_net_alloc_stream(cfd, la, peer);
        free(la);
        *out_is_some = true;
        return true;
    }
    if (mora_net_would_block()) {
        return false;
    }
    *out_is_some = false;
    *out_stream = NULL;
    return true;
}

static MoraTcpStream *mora_net_tcp_accept_raw(MoraTcpListener *tl, int64_t timeout_ms, bool *out_ok) {
    int64_t deadline = (timeout_ms >= 0) ? (mora_rt_now_ms() + timeout_ms) : -1LL;
    for (;;) {
        MoraTcpStream *s = NULL;
        bool is_some = false;
        if (mora_tcp_try_accept_nonblock(tl, &s, &is_some)) {
            *out_ok = is_some;
            return s;
        }
        int wait_ms = 50;
        if (deadline >= 0) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                fprintf(stderr, "error[E0401]: timeout pada '.accept()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            if (rem < wait_ms) wait_ms = (int)rem;
        }
#if defined(_WIN32)
        Sleep((DWORD)wait_ms);
#else
        struct pollfd pfds[2];
        nfds_t nfds = 0;
        mora_rt_mutex_lock(&tl->lock);
        if (mora_net_fd_valid(tl->fd)) {
            pfds[nfds].fd = tl->fd;
            pfds[nfds].events = POLLIN;
            pfds[nfds].revents = 0;
            nfds++;
        }
        if (tl->close_pipe[0] >= 0) {
            pfds[nfds].fd = tl->close_pipe[0];
            pfds[nfds].events = POLLIN;
            pfds[nfds].revents = 0;
            nfds++;
        }
        mora_rt_mutex_unlock(&tl->lock);
        if (nfds > 0) (void)poll(pfds, nfds, wait_ms);
#endif
    }
}

static bool mora_tcp_extract_line_locked(MoraArena *a, MoraTcpStream *s, const char **out_line, bool *out_is_some) {
    for (size_t i = 0u; i < s->rlen; i++) {
        if (s->rbuf[i] == '\n') {
            size_t line_len = i;
            if (line_len > 0u && s->rbuf[line_len - 1u] == '\r') {
                line_len--;
            }
            char *copy = (char *)mora_arena_alloc(a, line_len + 1u);
            if (line_len > 0u) memcpy(copy, s->rbuf, line_len);
            copy[line_len] = '\0';
            size_t rem = s->rlen - (i + 1u);
            if (rem > 0u) memmove(s->rbuf, s->rbuf + i + 1u, rem);
            s->rlen = rem;
            *out_line = copy;
            *out_is_some = true;
            return true;
        }
    }
    if (s->eof) {
        if (s->rlen > 0u) {
            size_t line_len = s->rlen;
            if (s->rbuf[line_len - 1u] == '\r') line_len--;
            char *copy = (char *)mora_arena_alloc(a, line_len + 1u);
            if (line_len > 0u) memcpy(copy, s->rbuf, line_len);
            copy[line_len] = '\0';
            s->rlen = 0u;
            *out_line = copy;
            *out_is_some = true;
            return true;
        }
        *out_line = "";
        *out_is_some = false;
        return true;
    }
    return false;
}

static bool mora_tcp_try_read_line_nonblock(MoraTcpStream *s, const char **out_line, bool *out_is_some) {
    if (!s) {
        *out_line = "";
        *out_is_some = false;
        return true;
    }
    mora_rt_mutex_lock(&s->rd_lock);
    if (mora_tcp_extract_line_locked(&g_mora_sys_arena, s, out_line, out_is_some)) {
        mora_rt_mutex_unlock(&s->rd_lock);
        return true;
    }
    if (s->closed || !mora_net_fd_valid(s->fd)) {
        s->eof = true;
        bool ok = mora_tcp_extract_line_locked(&g_mora_sys_arena, s, out_line, out_is_some);
        mora_rt_mutex_unlock(&s->rd_lock);
        if (!ok) {
            *out_line = "";
            *out_is_some = false;
        }
        return true;
    }
    for (;;) {
        int64_t rn = mora_tcp_pull(s);
        if (rn > 0) {
            if (mora_tcp_extract_line_locked(&g_mora_sys_arena, s, out_line, out_is_some)) {
                mora_rt_mutex_unlock(&s->rd_lock);
                return true;
            }
            continue;
        }
        if (rn == 0) {
            s->eof = true;
            (void)mora_tcp_extract_line_locked(&g_mora_sys_arena, s, out_line, out_is_some);
            mora_rt_mutex_unlock(&s->rd_lock);
            return true;
        }
        if (mora_net_would_block()) {
            mora_rt_mutex_unlock(&s->rd_lock);
            return false;
        }
        s->eof = true;
        (void)mora_tcp_extract_line_locked(&g_mora_sys_arena, s, out_line, out_is_some);
        mora_rt_mutex_unlock(&s->rd_lock);
        return true;
    }
}

static const char *mora_net_tcp_read_line_raw(MoraTcpStream *s, int64_t timeout_ms, bool *out_ok) {
    int64_t deadline = (timeout_ms >= 0) ? (mora_rt_now_ms() + timeout_ms) : -1LL;
    for (;;) {
        const char *line = "";
        bool is_some = false;
        if (mora_tcp_try_read_line_nonblock(s, &line, &is_some)) {
            *out_ok = is_some;
            return line;
        }
        int wait_ms = 50;
        if (deadline >= 0) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                fprintf(stderr, "error[E0401]: timeout pada '.read_line()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            if (rem < wait_ms) wait_ms = (int)rem;
        }
#if defined(_WIN32)
        Sleep((DWORD)wait_ms);
#else
        struct pollfd pfds[2];
        nfds_t nfds = 0;
        if (mora_net_fd_valid(s->fd)) {
            pfds[nfds].fd = s->fd;
            pfds[nfds].events = POLLIN;
            pfds[nfds].revents = 0;
            nfds++;
        }
        if (s->close_pipe[0] >= 0) {
            pfds[nfds].fd = s->close_pipe[0];
            pfds[nfds].events = POLLIN;
            pfds[nfds].revents = 0;
            nfds++;
        }
        if (nfds > 0) (void)poll(pfds, nfds, wait_ms);
#endif
    }
}

static int mora_net_wait_ms(int64_t deadline) {
    if (deadline < 0) return 50;
    int64_t rem = deadline - mora_rt_now_ms();
    if (rem < 1) return 1;
    return rem < 50 ? (int)rem : 50;
}

static MoraBytes mora_net_tcp_read_raw(MoraTcpStream *s, int64_t max_bytes, bool *out_ok) {
    if (max_bytes < 0) {
        fprintf(stderr, "error[E0401]: max_bytes '.read()' harus >= 0\n");
        exit(1);
    }
    if (!s) { *out_ok = false; return mora_bytes_from_raw(NULL, 0u); }
    size_t want = (size_t)max_bytes;
    if (want == 0u) { *out_ok = true; return mora_bytes_from_raw(NULL, 0u); }

    mora_rt_mutex_lock(&s->rd_lock);
    if (s->rlen > 0u) {
        size_t take = s->rlen < want ? s->rlen : want;
        MoraBytes out = mora_bytes_from_raw((const uint8_t *)s->rbuf, take);
        size_t rem = s->rlen - take;
        if (rem > 0u) memmove(s->rbuf, s->rbuf + take, rem);
        s->rlen = rem;
        mora_rt_mutex_unlock(&s->rd_lock);
        *out_ok = true;
        return out;
    }
    if (s->closed || !mora_net_fd_valid(s->fd) || s->eof) {
        mora_rt_mutex_unlock(&s->rd_lock);
        *out_ok = false;
        return mora_bytes_from_raw(NULL, 0u);
    }
    uint8_t *buf = (uint8_t *)malloc(want);
    if (!buf) { fprintf(stderr, "mora native OOM (tcp read)\n"); exit(1); }
    int64_t deadline = (s->timeout_ms > 0) ? (mora_rt_now_ms() + s->timeout_ms) : -1LL;
    for (;;) {
        int64_t rn = mora_tcp_recv(s, buf, want);
        if (rn > 0) {
            MoraBytes out = mora_bytes_from_raw(buf, (size_t)rn);
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = true;
            return out;
        }
        if (rn == 0) {
            s->eof = true;
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
        if (!mora_net_would_block()) {
            s->eof = true;
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
        mora_rt_mutex_unlock(&s->rd_lock);
#if defined(_WIN32)
        Sleep(10);
#else
        struct pollfd pfd;
        pfd.fd = s->fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        (void)poll(&pfd, 1, mora_net_wait_ms(deadline));
#endif
        mora_rt_mutex_lock(&s->rd_lock);
        if (s->closed || !mora_net_fd_valid(s->fd) || (deadline >= 0 && mora_rt_now_ms() >= deadline)) {
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
    }
}

static MoraBytes mora_net_tcp_read_exact_raw(MoraTcpStream *s, int64_t n_i, bool *out_ok) {
    if (n_i < 0) {
        fprintf(stderr, "error[E0401]: n '.read_exact()' harus >= 0\n");
        exit(1);
    }
    if (!s) { *out_ok = false; return mora_bytes_from_raw(NULL, 0u); }
    size_t want = (size_t)n_i;
    if (want == 0u) { *out_ok = true; return mora_bytes_from_raw(NULL, 0u); }

    uint8_t *buf = (uint8_t *)malloc(want);
    if (!buf) { fprintf(stderr, "mora native OOM (tcp read_exact)\n"); exit(1); }
    size_t got = 0u;
    int64_t deadline = (s->timeout_ms > 0) ? (mora_rt_now_ms() + s->timeout_ms) : -1LL;
    mora_rt_mutex_lock(&s->rd_lock);
    if (s->rlen > 0u) {
        size_t take = s->rlen < want ? s->rlen : want;
        memcpy(buf, s->rbuf, take);
        size_t rem = s->rlen - take;
        if (rem > 0u) memmove(s->rbuf, s->rbuf + take, rem);
        s->rlen = rem;
        got += take;
    }
    while (got < want) {
        if (s->closed || !mora_net_fd_valid(s->fd) || s->eof) {
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
        int64_t rn = mora_tcp_recv(s, buf + got, want - got);
        if (rn > 0) {
            got += (size_t)rn;
            continue;
        }
        if (rn == 0 || !mora_net_would_block()) {
            s->eof = true;
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
        mora_rt_mutex_unlock(&s->rd_lock);
#if defined(_WIN32)
        Sleep(10);
#else
        struct pollfd pfd;
        pfd.fd = s->fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        (void)poll(&pfd, 1, mora_net_wait_ms(deadline));
#endif
        mora_rt_mutex_lock(&s->rd_lock);
        if (deadline >= 0 && mora_rt_now_ms() >= deadline) {
            free(buf);
            mora_rt_mutex_unlock(&s->rd_lock);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
    }
    mora_rt_mutex_unlock(&s->rd_lock);
    MoraBytes out = mora_bytes_from_raw(buf, want);
    free(buf);
    *out_ok = true;
    return out;
}

static int64_t mora_net_tcp_write_raw(MoraTcpStream *s, const uint8_t *ptr, size_t len) {
    if (!s || s->closed || !mora_net_fd_valid(s->fd)) {
        fprintf(stderr, "error[E0401]: TcpStream sudah ditutup\n");
        exit(1);
    }
    mora_rt_mutex_lock(&s->wr_lock);
    size_t sent = 0u;
    while (sent < len) {
        int64_t wn = mora_tcp_send(s, ptr + sent, len - sent);
        if (wn > 0) {
            sent += (size_t)wn;
            continue;
        }
        if (mora_net_would_block()) {
#if defined(_WIN32)
            Sleep(5);
#else
            struct pollfd pfd;
            pfd.fd = s->fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            (void)poll(&pfd, 1, 50);
#endif
            continue;
        }
        mora_rt_mutex_unlock(&s->wr_lock);
        fprintf(stderr, "error[E0401]: gagal menulis ke TcpStream '%s'\n", s->peer_addr ? s->peer_addr : "");
        exit(1);
    }
    mora_rt_mutex_unlock(&s->wr_lock);
    return (int64_t)len;
}

static int64_t mora_net_tcp_write_str(MoraTcpStream *s, const char *data) {
    const char *p = data ? data : "";
    return mora_net_tcp_write_raw(s, (const uint8_t *)p, strlen(p));
}

static int64_t mora_net_tcp_write_bytes(MoraTcpStream *s, MoraBytes data) {
    const uint8_t *p = (data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    return mora_net_tcp_write_raw(s, p, data.len);
}

static const char *mora_net_tcp_listener_local_addr(MoraArena *a, MoraTcpListener *tl) {
    const char *s = (tl && tl->local_addr) ? tl->local_addr : "";
    size_t n = strlen(s);
    char *copy = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(copy, s, n + 1u);
    return copy;
}

static const char *mora_net_tcp_stream_local_addr(MoraArena *a, MoraTcpStream *s) {
    const char *p = (s && s->local_addr) ? s->local_addr : "";
    size_t n = strlen(p);
    char *copy = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(copy, p, n + 1u);
    return copy;
}

static const char *mora_net_tcp_stream_peer_addr(MoraArena *a, MoraTcpStream *s) {
    const char *p = (s && s->peer_addr) ? s->peer_addr : "";
    size_t n = strlen(p);
    char *copy = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(copy, p, n + 1u);
    return copy;
}

static MoraUdpSocket *mora_net_udp_bind(const char *addr) {
    mora_net_init_once();
    char host[256], port[32];
    mora_net_split_host_port(addr, host, sizeof(host), port, sizeof(port));

    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    hints.ai_flags = AI_PASSIVE;
    int gai = getaddrinfo(host[0] ? host : NULL, port, &hints, &res);
    if (gai != 0 || !res) {
        fprintf(stderr, "error[E0401]: gagal resolve addr udp_bind '%s'\n", addr ? addr : "");
        exit(1);
    }
    mora_net_fd_t fd = MORA_NET_INVALID_FD;
    for (struct addrinfo *ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (!mora_net_fd_valid(fd)) continue;
        if (bind(fd, ai->ai_addr, (socklen_t)ai->ai_addrlen) == 0) {
            break;
        }
        mora_net_fd_close(fd);
        fd = MORA_NET_INVALID_FD;
    }
    freeaddrinfo(res);
    if (!mora_net_fd_valid(fd)) {
        fprintf(stderr, "error[E0401]: gagal bind UDP '%s'\n", addr ? addr : "");
        exit(1);
    }

    MoraUdpSocket *u = (MoraUdpSocket *)calloc(1u, sizeof(MoraUdpSocket));
    if (!u) { fprintf(stderr, "mora native OOM (udp socket)\n"); exit(1); }
    u->fd = fd;
    u->local_addr = mora_net_query_local_addr(fd);
    u->last_peer = mora_net_strdup("");
    u->closed = false;
    u->lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
    mora_rt_mutex_lock(&g_mora_net_alloc_lock);
    u->alloc_next = g_mora_all_udp_sockets;
    g_mora_all_udp_sockets = u;
    mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
    return u;
}

static int64_t mora_net_udp_send_to(MoraUdpSocket *u, MoraBytes data, const char *addr) {
    if (!u || u->closed || !mora_net_fd_valid(u->fd)) {
        fprintf(stderr, "error[E0401]: UdpSocket sudah ditutup\n");
        exit(1);
    }
    char host[256], port[32];
    mora_net_split_host_port(addr, host, sizeof(host), port, sizeof(port));
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    int gai = getaddrinfo(host, port, &hints, &res);
    if (gai != 0 || !res) {
        fprintf(stderr, "error[E0401]: gagal resolve addr send_to '%s'\n", addr ? addr : "");
        exit(1);
    }
    const char *ptr = (data.buf && data.buf->data) ? (const char *)(data.buf->data + data.off) : "";
#if defined(_WIN32)
    int sn = sendto(u->fd, ptr, (int)data.len, 0, res->ai_addr, (int)res->ai_addrlen);
#else
    ssize_t sn = sendto(u->fd, ptr, data.len, 0, res->ai_addr, (socklen_t)res->ai_addrlen);
#endif
    freeaddrinfo(res);
    if (sn < 0) {
        fprintf(stderr, "error[E0401]: gagal send_to '%s'\n", addr ? addr : "");
        exit(1);
    }
    return (int64_t)sn;
}

static MoraBytes mora_net_udp_recv_raw(MoraUdpSocket *u, int64_t max_bytes, bool *out_ok) {
    if (max_bytes < 0) {
        fprintf(stderr, "error[E0401]: max_bytes '.recv()' harus >= 0\n");
        exit(1);
    }
    if (!u || u->closed || !mora_net_fd_valid(u->fd)) {
        *out_ok = false;
        return mora_bytes_from_raw(NULL, 0u);
    }
    size_t want = (size_t)max_bytes;
    uint8_t *buf = want > 0u ? (uint8_t *)malloc(want) : NULL;
    if (want > 0u && !buf) { fprintf(stderr, "mora native OOM (udp recv)\n"); exit(1); }
    struct sockaddr_storage ss;
    socklen_t slen = (socklen_t)sizeof(ss);
#if defined(_WIN32)
    int rn = recvfrom(u->fd, (char *)(buf ? buf : (uint8_t *)""), (int)want, 0, (struct sockaddr *)&ss, &slen);
#else
    ssize_t rn = recvfrom(u->fd, buf ? buf : (void *)"", want, 0, (struct sockaddr *)&ss, &slen);
#endif
    if (rn < 0) {
        free(buf);
        *out_ok = false;
        return mora_bytes_from_raw(NULL, 0u);
    }
    char peer[160];
    mora_net_format_sa((struct sockaddr *)&ss, peer, sizeof(peer));
    mora_rt_mutex_lock(&u->lock);
    free(u->last_peer);
    u->last_peer = mora_net_strdup(peer);
    mora_rt_mutex_unlock(&u->lock);
    MoraBytes out = mora_bytes_from_raw(buf, (size_t)rn);
    free(buf);
    *out_ok = true;
    return out;
}

static const char *mora_net_udp_last_peer(MoraArena *a, MoraUdpSocket *u) {
    mora_rt_mutex_lock(&u->lock);
    const char *p = (u && u->last_peer) ? u->last_peer : "";
    size_t n = strlen(p);
    char *copy = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(copy, p, n + 1u);
    mora_rt_mutex_unlock(&u->lock);
    return copy;
}

static const char *mora_net_udp_local_addr(MoraArena *a, MoraUdpSocket *u) {
    const char *p = (u && u->local_addr) ? u->local_addr : "";
    size_t n = strlen(p);
    char *copy = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(copy, p, n + 1u);
    return copy;
}

static void mora_net_udp_close(MoraUdpSocket *u) {
    if (!u) return;
    mora_rt_mutex_lock(&u->lock);
    if (!u->closed) {
        u->closed = true;
        if (mora_net_fd_valid(u->fd)) {
            mora_net_fd_close(u->fd);
            u->fd = MORA_NET_INVALID_FD;
        }
    }
    mora_rt_mutex_unlock(&u->lock);
}

/* ==== RFC 6455 WebSocket Client & Server (ws.*) ==== */

typedef struct MoraWsConn {
    mora_net_fd_t fd;
    char *peer_addr;
    bool is_client;
    bool closed;
    bool eof;
    MoraRtMutex rd_lock;
    MoraRtMutex wr_lock;
    uint8_t *rbuf;
    size_t rlen;
    size_t rcap;
#if !defined(_WIN32)
    int close_pipe[2];
#endif
    struct MoraWsConn *alloc_next;
} MoraWsConn;

typedef struct MoraWsListener {
    mora_net_fd_t fd;
    char *local_addr;
    bool closed;
    MoraRtMutex lock;
#if !defined(_WIN32)
    int close_pipe[2];
#endif
    struct MoraWsListener *alloc_next;
} MoraWsListener;

static MoraWsListener *g_mora_all_ws_listeners = NULL;
static MoraWsConn *g_mora_all_ws_conns = NULL;

static uint32_t mora_ws_rotl32(uint32_t v, int s) {
    return (v << s) | (v >> (32 - s));
}

static void mora_ws_sha1(const uint8_t *msg, size_t len, uint8_t out[20]) {
    uint32_t h0 = 0x67452301u, h1 = 0xEFCDAB89u, h2 = 0x98BADCFEu, h3 = 0x10325476u, h4 = 0xC3D2E1F0u;
    size_t rem = (len + 1u) % 64u;
    size_t pad = (rem <= 56u) ? (56u - rem) : (64u + 56u - rem);
    size_t total = len + 1u + pad + 8u;
    uint8_t *buf = (uint8_t *)calloc(total, 1u);
    if (!buf) { fprintf(stderr, "mora native OOM (ws sha1)\n"); exit(1); }
    if (len > 0u && msg) memcpy(buf, msg, len);
    buf[len] = 0x80u;
    uint64_t bits = (uint64_t)len * 8ULL;
    for (int i = 0; i < 8; i++) {
        buf[total - 8u + (size_t)i] = (uint8_t)(bits >> (56 - i * 8));
    }
    for (size_t off = 0u; off < total; off += 64u) {
        uint32_t w[80];
        for (int i = 0; i < 16; i++) {
            size_t o = off + (size_t)i * 4u;
            w[i] = ((uint32_t)buf[o] << 24) | ((uint32_t)buf[o + 1u] << 16) |
                   ((uint32_t)buf[o + 2u] << 8) | (uint32_t)buf[o + 3u];
        }
        for (int i = 16; i < 80; i++) {
            w[i] = mora_ws_rotl32(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
        }
        uint32_t a = h0, b = h1, c = h2, d = h3, e = h4;
        for (int i = 0; i < 80; i++) {
            uint32_t f, k;
            if (i < 20) { f = (b & c) | ((~b) & d); k = 0x5A827999u; }
            else if (i < 40) { f = b ^ c ^ d; k = 0x6ED9EBA1u; }
            else if (i < 60) { f = (b & c) | (b & d) | (c & d); k = 0x8F1BBCDCu; }
            else { f = b ^ c ^ d; k = 0xCA62C1D6u; }
            uint32_t tmp = mora_ws_rotl32(a, 5) + f + e + k + w[i];
            e = d; d = c; c = mora_ws_rotl32(b, 30); b = a; a = tmp;
        }
        h0 += a; h1 += b; h2 += c; h3 += d; h4 += e;
    }
    free(buf);
    uint32_t hs[5] = {h0, h1, h2, h3, h4};
    for (int i = 0; i < 5; i++) {
        out[i * 4] = (uint8_t)(hs[i] >> 24);
        out[i * 4 + 1] = (uint8_t)(hs[i] >> 16);
        out[i * 4 + 2] = (uint8_t)(hs[i] >> 8);
        out[i * 4 + 3] = (uint8_t)hs[i];
    }
}

static void mora_ws_b64_encode(const uint8_t *in, size_t len, char *out) {
    static const char TBL[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t oi = 0u, i = 0u;
    while (i + 3u <= len) {
        uint32_t n = ((uint32_t)in[i] << 16) | ((uint32_t)in[i + 1u] << 8) | (uint32_t)in[i + 2u];
        out[oi++] = TBL[(n >> 18) & 63u];
        out[oi++] = TBL[(n >> 12) & 63u];
        out[oi++] = TBL[(n >> 6) & 63u];
        out[oi++] = TBL[n & 63u];
        i += 3u;
    }
    if (len - i == 1u) {
        uint32_t n = (uint32_t)in[i] << 16;
        out[oi++] = TBL[(n >> 18) & 63u];
        out[oi++] = TBL[(n >> 12) & 63u];
        out[oi++] = '=';
        out[oi++] = '=';
    } else if (len - i == 2u) {
        uint32_t n = ((uint32_t)in[i] << 16) | ((uint32_t)in[i + 1u] << 8);
        out[oi++] = TBL[(n >> 18) & 63u];
        out[oi++] = TBL[(n >> 12) & 63u];
        out[oi++] = TBL[(n >> 6) & 63u];
        out[oi++] = '=';
    }
    out[oi] = '\0';
}

static void mora_ws_compute_accept(const char *client_key, char out[32]) {
    const char *guid = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    size_t klen = strlen(client_key);
    size_t glen = strlen(guid);
    char *comb = (char *)malloc(klen + glen + 1u);
    if (!comb) { fprintf(stderr, "mora native OOM (ws accept)\n"); exit(1); }
    memcpy(comb, client_key, klen);
    memcpy(comb + klen, guid, glen + 1u);
    uint8_t digest[20];
    mora_ws_sha1((const uint8_t *)comb, klen + glen, digest);
    free(comb);
    mora_ws_b64_encode(digest, 20u, out);
}

static int mora_ws_ci_find_hdr(const char *hdr, size_t len, const char *name, char *val_out, size_t val_cap) {
    size_t nlen = strlen(name);
    size_t pos = 0u;
    while (pos < len) {
        const char *nl = (const char *)memchr(hdr + pos, '\n', len - pos);
        size_t llen = nl ? (size_t)(nl - (hdr + pos)) : (len - pos);
        const char *line = hdr + pos;
        if (llen > nlen + 1u) {
            bool match = true;
            for (size_t i = 0u; i < nlen; i++) {
                char a = line[i];
                char b = name[i];
                if (a >= 'A' && a <= 'Z') a = (char)(a - 'A' + 'a');
                if (b >= 'A' && b <= 'Z') b = (char)(b - 'A' + 'a');
                if (a != b) { match = false; break; }
            }
            if (match && line[nlen] == ':') {
                size_t vs = nlen + 1u;
                while (vs < llen && (line[vs] == ' ' || line[vs] == '\t')) vs++;
                size_t ve = llen;
                while (ve > vs && (line[ve - 1u] == '\r' || line[ve - 1u] == ' ')) ve--;
                size_t cp = (ve - vs < val_cap - 1u) ? (ve - vs) : (val_cap - 1u);
                memcpy(val_out, line + vs, cp);
                val_out[cp] = '\0';
                return 1;
            }
        }
        pos += nl ? (llen + 1u) : llen;
    }
    return 0;
}

static bool mora_ws_send_all_blocking(mora_net_fd_t fd, const uint8_t *ptr, size_t len) {
    size_t sent = 0u;
    while (sent < len) {
#if defined(_WIN32)
        int wn = send(fd, (const char *)(ptr + sent), (int)(len - sent), 0);
#else
        ssize_t wn = send(fd, ptr + sent, len - sent, 0);
#endif
        if (wn > 0) { sent += (size_t)wn; continue; }
        if (mora_net_would_block()) {
#if defined(_WIN32)
            Sleep(5);
#else
            struct pollfd pfd;
            pfd.fd = fd; pfd.events = POLLOUT; pfd.revents = 0;
            (void)poll(&pfd, 1, 50);
#endif
            continue;
        }
        return false;
    }
    return true;
}

static MoraWsConn *mora_ws_alloc_conn(mora_net_fd_t fd, const char *peer, bool is_client, const uint8_t *init, size_t init_len) {
    mora_net_set_nonblock(fd);
    MoraWsConn *wc = (MoraWsConn *)calloc(1u, sizeof(MoraWsConn));
    if (!wc) { fprintf(stderr, "mora native OOM (ws conn)\n"); exit(1); }
    wc->fd = fd;
    wc->peer_addr = mora_net_strdup(peer);
    wc->is_client = is_client;
    wc->closed = false;
    wc->rd_lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
    wc->wr_lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
    if (init && init_len > 0u) {
        wc->rcap = init_len > 2048u ? init_len : 2048u;
        wc->rbuf = (uint8_t *)malloc(wc->rcap);
        if (!wc->rbuf) { fprintf(stderr, "mora native OOM (ws rbuf)\n"); exit(1); }
        memcpy(wc->rbuf, init, init_len);
        wc->rlen = init_len;
    }
#if !defined(_WIN32)
    wc->close_pipe[0] = -1;
    wc->close_pipe[1] = -1;
    if (pipe(wc->close_pipe) == 0) {
        mora_net_set_nonblock(wc->close_pipe[0]);
        mora_net_set_nonblock(wc->close_pipe[1]);
    }
#endif
    mora_rt_mutex_lock(&g_mora_net_alloc_lock);
    wc->alloc_next = g_mora_all_ws_conns;
    g_mora_all_ws_conns = wc;
    mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
    return wc;
}

static MoraWsListener *mora_ws_listen(const char *addr) {
    MoraTcpListener *tl = mora_net_tcp_listen(addr);
    MoraWsListener *wl = (MoraWsListener *)calloc(1u, sizeof(MoraWsListener));
    if (!wl) { fprintf(stderr, "mora native OOM (ws listener)\n"); exit(1); }
    wl->fd = tl->fd;
    wl->local_addr = mora_net_strdup(tl->local_addr);
    wl->closed = false;
    wl->lock = (MoraRtMutex)MORA_RT_MUTEX_INIT;
#if !defined(_WIN32)
    wl->close_pipe[0] = tl->close_pipe[0];
    wl->close_pipe[1] = tl->close_pipe[1];
    tl->close_pipe[0] = -1;
    tl->close_pipe[1] = -1;
#endif
    tl->fd = MORA_NET_INVALID_FD;
    tl->closed = true;
    mora_rt_mutex_lock(&g_mora_net_alloc_lock);
    wl->alloc_next = g_mora_all_ws_listeners;
    g_mora_all_ws_listeners = wl;
    mora_rt_mutex_unlock(&g_mora_net_alloc_lock);
    return wl;
}

static MoraWsConn *mora_ws_connect(const char *url, MoraMap headers) {
    mora_net_init_once();
    const char *u = url ? url : "";
    if (strncmp(u, "ws://", 5) != 0) {
        fprintf(stderr, "error[E0401]: URL WebSocket harus diawali 'ws://': '%s'\n", u);
        exit(1);
    }
    const char *rest = u + 5;
    const char *slash = strchr(rest, '/');
    char host_port[300];
    const char *path = slash ? slash : "/";
    size_t hplen = slash ? (size_t)(slash - rest) : strlen(rest);
    if (hplen >= sizeof(host_port)) hplen = sizeof(host_port) - 1u;
    memcpy(host_port, rest, hplen);
    host_port[hplen] = '\0';

    char addr[320];
    if (strchr(host_port, ':') != NULL) {
        snprintf(addr, sizeof(addr), "%s", host_port);
    } else {
        snprintf(addr, sizeof(addr), "%s:80", host_port);
    }

    char host[256], port[32];
    mora_net_split_host_port(addr, host, sizeof(host), port, sizeof(port));
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, port, &hints, &res) != 0 || !res) {
        fprintf(stderr, "error[E0401]: gagal resolve addr ws.connect '%s'\n", addr);
        exit(1);
    }
    mora_net_fd_t fd = MORA_NET_INVALID_FD;
    for (struct addrinfo *ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (!mora_net_fd_valid(fd)) continue;
        if (connect(fd, ai->ai_addr, (socklen_t)ai->ai_addrlen) == 0) break;
        mora_net_fd_close(fd);
        fd = MORA_NET_INVALID_FD;
    }
    freeaddrinfo(res);
    if (!mora_net_fd_valid(fd)) {
        fprintf(stderr, "error[E0401]: gagal terhubung WS '%s'\n", u);
        exit(1);
    }

    uint8_t raw_key[16];
    int64_t ts = mora_rt_now_ms();
    for (int i = 0; i < 16; i++) raw_key[i] = (uint8_t)((ts >> ((i % 8) * 8)) ^ (i * 37));
    char key_b64[32];
    mora_ws_b64_encode(raw_key, 16u, key_b64);
    char expected_accept[32];
    mora_ws_compute_accept(key_b64, expected_accept);

    MoraStrBuf req;
    mora_sb_init(&req);
    mora_sb_push_str(&req, "GET ");
    mora_sb_push_str(&req, path);
    mora_sb_push_str(&req, " HTTP/1.1\r\nHost: ");
    mora_sb_push_str(&req, addr);
    mora_sb_push_str(&req, "\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ");
    mora_sb_push_str(&req, key_b64);
    mora_sb_push_str(&req, "\r\nSec-WebSocket-Version: 13\r\n");
    if (headers.buf) {
        for (size_t i = 0u; i < headers.buf->len; i++) {
            const char *k = *(const char **)(headers.buf->keys + i * headers.buf->key_size);
            const char *v = *(const char **)(headers.buf->vals + i * headers.buf->val_size);
            mora_sb_push_str(&req, k ? k : "");
            mora_sb_push_str(&req, ": ");
            mora_sb_push_str(&req, v ? v : "");
            mora_sb_push_str(&req, "\r\n");
        }
    }
    mora_sb_push_str(&req, "\r\n");

    if (!mora_ws_send_all_blocking(fd, (const uint8_t *)req.buf, req.len)) {
        free(req.buf);
        mora_net_fd_close(fd);
        fprintf(stderr, "error[E0401]: gagal mengirim handshake WS ke '%s'\n", u);
        exit(1);
    }
    free(req.buf);

    uint8_t hbuf[4096];
    size_t hlen = 0u;
    size_t hend = 0u;
    while (hlen < sizeof(hbuf)) {
#if defined(_WIN32)
        int rn = recv(fd, (char *)(hbuf + hlen), (int)(sizeof(hbuf) - hlen), 0);
#else
        ssize_t rn = recv(fd, hbuf + hlen, sizeof(hbuf) - hlen, 0);
#endif
        if (rn <= 0) break;
        hlen += (size_t)rn;
        for (size_t i = 0u; i + 4u <= hlen; i++) {
            if (hbuf[i] == '\r' && hbuf[i + 1u] == '\n' && hbuf[i + 2u] == '\r' && hbuf[i + 3u] == '\n') {
                hend = i + 4u;
                break;
            }
        }
        if (hend > 0u) break;
    }
    bool has_101 = false;
    for (size_t i = 0u; i + 5u <= hend; i++) {
        if (memcmp(hbuf + i, " 101 ", 5u) == 0) { has_101 = true; break; }
    }
    if (hend == 0u || !has_101) {
        mora_net_fd_close(fd);
        fprintf(stderr, "error[E0401]: handshake WS ditolak oleh '%s'\n", u);
        exit(1);
    }
    char got_accept[64];
    if (!mora_ws_ci_find_hdr((const char *)hbuf, hend, "sec-websocket-accept", got_accept, sizeof(got_accept)) ||
        strcmp(got_accept, expected_accept) != 0) {
        mora_net_fd_close(fd);
        fprintf(stderr, "error[E0401]: Sec-WebSocket-Accept tidak cocok dari '%s'\n", u);
        exit(1);
    }
    char *pa = mora_net_query_peer_addr(fd);
    MoraWsConn *wc = mora_ws_alloc_conn(fd, pa, true, hbuf + hend, hlen - hend);
    free(pa);
    return wc;
}

static bool mora_ws_try_accept_nonblock(MoraWsListener *wl, MoraWsConn **out_conn, bool *out_is_some) {
    if (!wl) {
        *out_is_some = false;
        *out_conn = NULL;
        return true;
    }
    mora_rt_mutex_lock(&wl->lock);
    if (wl->closed || !mora_net_fd_valid(wl->fd)) {
        mora_rt_mutex_unlock(&wl->lock);
        *out_is_some = false;
        *out_conn = NULL;
        return true;
    }
    struct sockaddr_storage ss;
    socklen_t slen = (socklen_t)sizeof(ss);
    mora_net_fd_t cfd = accept(wl->fd, (struct sockaddr *)&ss, &slen);
    mora_rt_mutex_unlock(&wl->lock);
    if (!mora_net_fd_valid(cfd)) {
        if (mora_net_would_block()) return false;
        *out_is_some = false;
        *out_conn = NULL;
        return true;
    }
    mora_net_set_blocking(cfd);

    uint8_t hbuf[4096];
    size_t hlen = 0u;
    size_t hend = 0u;
    while (hlen < sizeof(hbuf)) {
#if defined(_WIN32)
        int rn = recv(cfd, (char *)(hbuf + hlen), (int)(sizeof(hbuf) - hlen), 0);
#else
        ssize_t rn = recv(cfd, hbuf + hlen, sizeof(hbuf) - hlen, 0);
#endif
        if (rn <= 0) break;
        hlen += (size_t)rn;
        for (size_t i = 0u; i + 4u <= hlen; i++) {
            if (hbuf[i] == '\r' && hbuf[i + 1u] == '\n' && hbuf[i + 2u] == '\r' && hbuf[i + 3u] == '\n') {
                hend = i + 4u;
                break;
            }
        }
        if (hend > 0u) break;
    }
    char key[128];
    if (hend == 0u || !mora_ws_ci_find_hdr((const char *)hbuf, hend, "sec-websocket-key", key, sizeof(key))) {
        mora_net_fd_close(cfd);
        fprintf(stderr, "error[E0401]: handshake WS client tidak valid\n");
        exit(1);
    }
    char accept_key[32];
    mora_ws_compute_accept(key, accept_key);
    char resp[256];
    int rlen = snprintf(
        resp, sizeof(resp),
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: %s\r\n\r\n",
        accept_key
    );
    if (!mora_ws_send_all_blocking(cfd, (const uint8_t *)resp, (size_t)rlen)) {
        mora_net_fd_close(cfd);
        *out_is_some = false;
        *out_conn = NULL;
        return true;
    }
    char peer[160];
    mora_net_format_sa((struct sockaddr *)&ss, peer, sizeof(peer));
    *out_conn = mora_ws_alloc_conn(cfd, peer, false, hbuf + hend, hlen - hend);
    *out_is_some = true;
    return true;
}

static MoraWsConn *mora_ws_accept_raw(MoraWsListener *wl, int64_t timeout_ms, bool *out_ok) {
    int64_t deadline = (timeout_ms >= 0) ? (mora_rt_now_ms() + timeout_ms) : -1LL;
    for (;;) {
        MoraWsConn *wc = NULL;
        bool is_some = false;
        if (mora_ws_try_accept_nonblock(wl, &wc, &is_some)) {
            *out_ok = is_some;
            return wc;
        }
        int wait_ms = 50;
        if (deadline >= 0) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                fprintf(stderr, "error[E0401]: timeout pada '.accept()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            if (rem < wait_ms) wait_ms = (int)rem;
        }
#if defined(_WIN32)
        Sleep((DWORD)wait_ms);
#else
        struct pollfd pfds[2];
        nfds_t nfds = 0;
        mora_rt_mutex_lock(&wl->lock);
        if (mora_net_fd_valid(wl->fd)) {
            pfds[nfds].fd = wl->fd; pfds[nfds].events = POLLIN; pfds[nfds].revents = 0; nfds++;
        }
        if (wl->close_pipe[0] >= 0) {
            pfds[nfds].fd = wl->close_pipe[0]; pfds[nfds].events = POLLIN; pfds[nfds].revents = 0; nfds++;
        }
        mora_rt_mutex_unlock(&wl->lock);
        if (nfds > 0) (void)poll(pfds, nfds, wait_ms);
#endif
    }
}

static void mora_ws_send_frame_raw(MoraWsConn *wc, uint8_t opcode, const uint8_t *payload, size_t len) {
    if (!wc || wc->closed || !mora_net_fd_valid(wc->fd)) {
        fprintf(stderr, "error[E0401]: WsConn sudah ditutup\n");
        exit(1);
    }
    uint8_t hdr[14];
    size_t hlen = 2u;
    hdr[0] = (uint8_t)(0x80u | (opcode & 0x0Fu));
    uint8_t mask_bit = wc->is_client ? 0x80u : 0x00u;
    if (len <= 125u) {
        hdr[1] = mask_bit | (uint8_t)len;
    } else if (len <= 65535u) {
        hdr[1] = mask_bit | 126u;
        hdr[2] = (uint8_t)(len >> 8);
        hdr[3] = (uint8_t)len;
        hlen = 4u;
    } else {
        hdr[1] = mask_bit | 127u;
        uint64_t l64 = (uint64_t)len;
        for (int i = 0; i < 8; i++) hdr[2 + i] = (uint8_t)(l64 >> (56 - i * 8));
        hlen = 10u;
    }
    const uint8_t mask[4] = {0x11u, 0x22u, 0x33u, 0x44u};
    if (wc->is_client) {
        memcpy(hdr + hlen, mask, 4u);
        hlen += 4u;
    }

    mora_rt_mutex_lock(&wc->wr_lock);
    bool ok = mora_ws_send_all_blocking(wc->fd, hdr, hlen);
    if (ok && len > 0u && payload) {
        if (wc->is_client) {
            uint8_t *masked = (uint8_t *)malloc(len);
            if (!masked) { fprintf(stderr, "mora native OOM (ws send)\n"); exit(1); }
            for (size_t i = 0u; i < len; i++) masked[i] = payload[i] ^ mask[i % 4u];
            ok = mora_ws_send_all_blocking(wc->fd, masked, len);
            free(masked);
        } else {
            ok = mora_ws_send_all_blocking(wc->fd, payload, len);
        }
    }
    mora_rt_mutex_unlock(&wc->wr_lock);
    if (!ok) {
        fprintf(stderr, "error[E0401]: gagal mengirim frame WS ke '%s'\n", wc->peer_addr ? wc->peer_addr : "");
        exit(1);
    }
}

static void mora_ws_send_text(MoraWsConn *wc, const char *msg) {
    const char *p = msg ? msg : "";
    mora_ws_send_frame_raw(wc, 0x1u, (const uint8_t *)p, strlen(p));
}

static void mora_ws_send_bytes(MoraWsConn *wc, MoraBytes data) {
    const uint8_t *p = (data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    mora_ws_send_frame_raw(wc, 0x2u, p, data.len);
}

static void mora_ws_ping(MoraWsConn *wc, MoraBytes payload) {
    const uint8_t *p = (payload.buf && payload.buf->data) ? (payload.buf->data + payload.off) : (const uint8_t *)"";
    mora_ws_send_frame_raw(wc, 0x9u, p, payload.len);
}

static void mora_ws_close_listener(MoraWsListener *wl) {
    if (!wl) return;
    mora_rt_mutex_lock(&wl->lock);
    if (!wl->closed) {
        wl->closed = true;
        if (mora_net_fd_valid(wl->fd)) {
            mora_net_fd_close(wl->fd);
            wl->fd = MORA_NET_INVALID_FD;
        }
#if !defined(_WIN32)
        if (wl->close_pipe[1] >= 0) {
            char b = 1;
            ssize_t wr = write(wl->close_pipe[1], &b, 1u);
            (void)wr;
        }
#endif
    }
    mora_rt_mutex_unlock(&wl->lock);
}

static void mora_ws_close_conn(MoraWsConn *wc) {
    if (!wc) return;
    if (!wc->closed && mora_net_fd_valid(wc->fd)) {
        uint8_t close_frame[6] = {0x88u, wc->is_client ? 0x80u : 0x00u, 0x11u, 0x22u, 0x33u, 0x44u};
        mora_rt_mutex_lock(&wc->wr_lock);
        (void)mora_ws_send_all_blocking(wc->fd, close_frame, wc->is_client ? 6u : 2u);
        mora_rt_mutex_unlock(&wc->wr_lock);
    }
    wc->closed = true;
    mora_rt_mutex_lock(&wc->rd_lock);
    mora_rt_mutex_lock(&wc->wr_lock);
    if (mora_net_fd_valid(wc->fd)) {
        mora_net_fd_close(wc->fd);
        wc->fd = MORA_NET_INVALID_FD;
    }
#if !defined(_WIN32)
    if (wc->close_pipe[1] >= 0) {
        char b = 1;
        ssize_t wr = write(wc->close_pipe[1], &b, 1u);
        (void)wr;
    }
#endif
    mora_rt_mutex_unlock(&wc->wr_lock);
    mora_rt_mutex_unlock(&wc->rd_lock);
}

static const char *mora_ws_listener_local_addr(MoraArena *a, MoraWsListener *wl) {
    const char *s = (wl && wl->local_addr) ? wl->local_addr : "";
    size_t n = strlen(s);
    char *copy = (char *)mora_arena_alloc(a, n + 1u);
    memcpy(copy, s, n + 1u);
    return copy;
}

static bool mora_ws_try_pop_frame_locked(MoraWsConn *wc, MoraBytes *out_bytes, bool *out_is_some) {
    for (;;) {
        if (wc->rlen < 2u) return false;
        uint8_t op = wc->rbuf[0] & 0x0Fu;
        bool masked = (wc->rbuf[1] & 0x80u) != 0;
        size_t len7 = wc->rbuf[1] & 0x7Fu;
        size_t pos = 2u;
        size_t plen = 0u;
        if (len7 <= 125u) {
            plen = len7;
        } else if (len7 == 126u) {
            if (wc->rlen < 4u) return false;
            plen = ((size_t)wc->rbuf[2] << 8) | (size_t)wc->rbuf[3];
            pos = 4u;
        } else {
            if (wc->rlen < 10u) return false;
            uint64_t l64 = 0u;
            for (int i = 0; i < 8; i++) l64 = (l64 << 8) | (uint64_t)wc->rbuf[2 + i];
            plen = (size_t)l64;
            pos = 10u;
        }
        size_t mask_off = pos;
        if (masked) pos += 4u;
        if (wc->rlen < pos + plen) return false;

        uint8_t *payload = wc->rbuf + pos;
        if (masked) {
            const uint8_t *mk = wc->rbuf + mask_off;
            for (size_t i = 0u; i < plen; i++) payload[i] ^= mk[i % 4u];
        }

        if (op == 0x8u) {
            size_t rem = wc->rlen - (pos + plen);
            if (rem > 0u) memmove(wc->rbuf, wc->rbuf + pos + plen, rem);
            wc->rlen = rem;
            wc->closed = true;
            *out_is_some = false;
            *out_bytes = mora_bytes_from_raw(NULL, 0u);
            return true;
        }
        if (op == 0x9u) {
            uint8_t *copy = plen > 0u ? (uint8_t *)malloc(plen) : NULL;
            if (plen > 0u && copy) memcpy(copy, payload, plen);
            size_t rem = wc->rlen - (pos + plen);
            if (rem > 0u) memmove(wc->rbuf, wc->rbuf + pos + plen, rem);
            wc->rlen = rem;
            if (!wc->closed && mora_net_fd_valid(wc->fd)) {
                mora_ws_send_frame_raw(wc, 0xAu, copy, plen);
            }
            free(copy);
            continue;
        }
        if (op == 0xAu) {
            size_t rem = wc->rlen - (pos + plen);
            if (rem > 0u) memmove(wc->rbuf, wc->rbuf + pos + plen, rem);
            wc->rlen = rem;
            continue;
        }

        *out_bytes = mora_bytes_from_raw(payload, plen);
        size_t rem = wc->rlen - (pos + plen);
        if (rem > 0u) memmove(wc->rbuf, wc->rbuf + pos + plen, rem);
        wc->rlen = rem;
        *out_is_some = true;
        return true;
    }
}

static bool mora_ws_try_recv_nonblock(MoraWsConn *wc, MoraBytes *out_bytes, bool *out_is_some) {
    if (!wc) {
        *out_is_some = false;
        *out_bytes = mora_bytes_from_raw(NULL, 0u);
        return true;
    }
    mora_rt_mutex_lock(&wc->rd_lock);
    if (mora_ws_try_pop_frame_locked(wc, out_bytes, out_is_some)) {
        mora_rt_mutex_unlock(&wc->rd_lock);
        return true;
    }
    if (wc->closed || !mora_net_fd_valid(wc->fd) || wc->eof) {
        mora_rt_mutex_unlock(&wc->rd_lock);
        *out_is_some = false;
        *out_bytes = mora_bytes_from_raw(NULL, 0u);
        return true;
    }
    uint8_t tmp[2048];
    for (;;) {
#if defined(_WIN32)
        int rn = recv(wc->fd, (char *)tmp, (int)sizeof(tmp), 0);
#else
        ssize_t rn = recv(wc->fd, tmp, sizeof(tmp), 0);
#endif
        if (rn > 0) {
            if (wc->rlen + (size_t)rn > wc->rcap) {
                size_t ncap = wc->rcap == 0u ? 4096u : wc->rcap * 2u;
                while (ncap < wc->rlen + (size_t)rn) ncap *= 2u;
                uint8_t *nb = (uint8_t *)realloc(wc->rbuf, ncap);
                if (!nb) { fprintf(stderr, "mora native OOM (ws rbuf)\n"); exit(1); }
                wc->rbuf = nb;
                wc->rcap = ncap;
            }
            memcpy(wc->rbuf + wc->rlen, tmp, (size_t)rn);
            wc->rlen += (size_t)rn;
            if (mora_ws_try_pop_frame_locked(wc, out_bytes, out_is_some)) {
                mora_rt_mutex_unlock(&wc->rd_lock);
                return true;
            }
            continue;
        }
        if (rn == 0 || !mora_net_would_block()) {
            wc->eof = true;
            mora_rt_mutex_unlock(&wc->rd_lock);
            *out_is_some = false;
            *out_bytes = mora_bytes_from_raw(NULL, 0u);
            return true;
        }
        mora_rt_mutex_unlock(&wc->rd_lock);
        return false;
    }
}

static MoraBytes mora_ws_recv_raw(MoraWsConn *wc, int64_t timeout_ms, bool *out_ok) {
    int64_t deadline = (timeout_ms >= 0) ? (mora_rt_now_ms() + timeout_ms) : -1LL;
    for (;;) {
        MoraBytes b = mora_bytes_from_raw(NULL, 0u);
        bool is_some = false;
        if (mora_ws_try_recv_nonblock(wc, &b, &is_some)) {
            *out_ok = is_some;
            return b;
        }
        int wait_ms = 50;
        if (deadline >= 0) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                fprintf(stderr, "error[E0401]: timeout pada '.recv()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            if (rem < wait_ms) wait_ms = (int)rem;
        }
#if defined(_WIN32)
        Sleep((DWORD)wait_ms);
#else
        struct pollfd pfds[2];
        nfds_t nfds = 0;
        if (mora_net_fd_valid(wc->fd)) {
            pfds[nfds].fd = wc->fd; pfds[nfds].events = POLLIN; pfds[nfds].revents = 0; nfds++;
        }
        if (wc->close_pipe[0] >= 0) {
            pfds[nfds].fd = wc->close_pipe[0]; pfds[nfds].events = POLLIN; pfds[nfds].revents = 0; nfds++;
        }
        if (nfds > 0) (void)poll(pfds, nfds, wait_ms);
#endif
    }
}

static const char *mora_ws_recv_text_raw(MoraArena *a, MoraWsConn *wc, int64_t timeout_ms, bool *out_ok) {
    MoraBytes b = mora_ws_recv_raw(wc, timeout_ms, out_ok);
    if (!*out_ok) return "";
    char *copy = (char *)mora_arena_alloc(a, b.len + 1u);
    if (b.len > 0u && b.buf && b.buf->data) memcpy(copy, b.buf->data + b.off, b.len);
    copy[b.len] = '\0';
    return copy;
}
