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
#if !defined(_WIN32)
    int close_pipe[2];
#endif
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

static void mora_net_tcp_close_stream(MoraTcpStream *s) {
    if (!s) return;
    s->closed = true;
    mora_rt_mutex_lock(&s->rd_lock);
    mora_rt_mutex_lock(&s->wr_lock);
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
    char tmp[1024];
    for (;;) {
#if defined(_WIN32)
        int rn = recv(s->fd, tmp, (int)sizeof(tmp), 0);
#else
        ssize_t rn = recv(s->fd, tmp, sizeof(tmp), 0);
#endif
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
    for (;;) {
#if defined(_WIN32)
        int rn = recv(s->fd, (char *)buf, (int)want, 0);
#else
        ssize_t rn = recv(s->fd, buf, want, 0);
#endif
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
        (void)poll(&pfd, 1, 50);
#endif
        mora_rt_mutex_lock(&s->rd_lock);
        if (s->closed || !mora_net_fd_valid(s->fd)) {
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
#if defined(_WIN32)
        int rn = recv(s->fd, (char *)(buf + got), (int)(want - got), 0);
#else
        ssize_t rn = recv(s->fd, buf + got, want - got, 0);
#endif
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
        (void)poll(&pfd, 1, 50);
#endif
        mora_rt_mutex_lock(&s->rd_lock);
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
#if defined(_WIN32)
        int wn = send(s->fd, (const char *)(ptr + sent), (int)(len - sent), 0);
#else
        ssize_t wn = send(s->fd, ptr + sent, len - sent, 0);
#endif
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
