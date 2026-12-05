#include <errno.h>
#if defined(_WIN32)
typedef SOCKET mora_unix_fd_t;
#define MORA_UNIX_INVALID_FD INVALID_SOCKET
#define mora_unix_fd_valid(s) ((s) != INVALID_SOCKET)
#define mora_unix_fd_close(s) closesocket(s)
typedef struct {
    unsigned short sun_family;
    char sun_path[108];
} MoraSockAddrUn;
#else
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <unistd.h>
typedef int mora_unix_fd_t;
#define MORA_UNIX_INVALID_FD (-1)
#define mora_unix_fd_valid(s) ((s) >= 0)
#define mora_unix_fd_close(s) close(s)
#endif

typedef struct MoraUnixStream {
    mora_unix_fd_t fd;
    char *path;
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
    struct MoraUnixStream *alloc_next;
} MoraUnixStream;

typedef struct MoraUnixListener {
    mora_unix_fd_t fd;
    char *path;
    bool closed;
    MoraRtMutex lock;
#if !defined(_WIN32)
    int close_pipe[2];
#endif
    struct MoraUnixListener *alloc_next;
} MoraUnixListener;

static MoraRtMutex g_mora_unix_alloc_lock = MORA_RT_MUTEX_INIT;
static MoraUnixListener *g_mora_all_unix_listeners = NULL;
static MoraUnixStream *g_mora_all_unix_streams = NULL;
static bool g_mora_unix_initialized = false;

static void mora_unix_init_once(void) {
    mora_rt_mutex_lock(&g_mora_unix_alloc_lock);
    if (!g_mora_unix_initialized) {
#if defined(_WIN32)
        WSADATA wsa;
        if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
            mora_rt_mutex_unlock(&g_mora_unix_alloc_lock);
            fprintf(stderr, "error[E0401]: WSAStartup unix socket gagal: %d\n", WSAGetLastError());
            exit(1);
        }
#else
        signal(SIGPIPE, SIG_IGN);
#endif
        g_mora_unix_initialized = true;
    }
    mora_rt_mutex_unlock(&g_mora_unix_alloc_lock);
}

static char *mora_unix_strdup(const char *s) {
    const char *src = s ? s : "";
    size_t n = strlen(src);
    char *copy = (char *)malloc(n + 1u);
    if (!copy) { fprintf(stderr, "mora native OOM (unix strdup)\n"); exit(1); }
    memcpy(copy, src, n + 1u);
    return copy;
}

static void mora_unix_set_nonblock(mora_unix_fd_t fd) {
#if defined(_WIN32)
    u_long nb = 1u;
    (void)ioctlsocket(fd, FIONBIO, &nb);
#else
    int fl = fcntl(fd, F_GETFL, 0);
    if (fl >= 0) (void)fcntl(fd, F_SETFL, fl | O_NONBLOCK);
#endif
}

static bool mora_unix_would_block(void) {
#if defined(_WIN32)
    int e = WSAGetLastError();
    return e == WSAEWOULDBLOCK || e == WSAEINPROGRESS;
#else
    return errno == EAGAIN || errno == EWOULDBLOCK || errno == EINPROGRESS;
#endif
}

static bool mora_unix_eintr(void) {
#if defined(_WIN32)
    return WSAGetLastError() == WSAEINTR;
#else
    return errno == EINTR;
#endif
}

static int mora_unix_fill_addr(
#if defined(_WIN32)
    MoraSockAddrUn *addr,
#else
    struct sockaddr_un *addr,
#endif
    const char *path
) {
    if (!path || !*path) return -1;
    size_t n = strlen(path);
    if (n >= sizeof(addr->sun_path)) return -1;
    memset(addr, 0, sizeof(*addr));
    addr->sun_family = AF_UNIX;
    memcpy(addr->sun_path, path, n + 1u);
    return 0;
}

static MoraUnixStream *mora_unix_stream_alloc(mora_unix_fd_t fd, const char *path) {
    MoraUnixStream *s = (MoraUnixStream *)calloc(1u, sizeof(MoraUnixStream));
    if (!s) { fprintf(stderr, "mora native OOM (unix stream)\n"); exit(1); }
    s->fd = fd;
    s->path = mora_unix_strdup(path);
    s->closed = false;
    s->eof = false;
#if defined(_WIN32)
    s->rd_lock = MORA_RT_MUTEX_INIT;
    s->wr_lock = MORA_RT_MUTEX_INIT;
#else
    pthread_mutex_init(&s->rd_lock, NULL);
    pthread_mutex_init(&s->wr_lock, NULL);
    if (pipe(s->close_pipe) != 0) {
        s->close_pipe[0] = -1;
        s->close_pipe[1] = -1;
    } else {
        mora_unix_set_nonblock(s->close_pipe[0]);
        mora_unix_set_nonblock(s->close_pipe[1]);
    }
#endif
    mora_unix_set_nonblock(fd);
    mora_rt_mutex_lock(&g_mora_unix_alloc_lock);
    s->alloc_next = g_mora_all_unix_streams;
    g_mora_all_unix_streams = s;
    mora_rt_mutex_unlock(&g_mora_unix_alloc_lock);
    return s;
}

static MoraUnixListener *mora_unix_listen(const char *path, bool has_mode, int64_t mode_val) {
    mora_unix_init_once();
    const char *p = path ? path : "";
    int64_t mode = has_mode ? mode_val : 0600LL;
    if (mode < 0 || mode > 07777LL) {
        fprintf(stderr, "error[E0401]: mode 'unix.listen' harus dalam rentang 0..=0o7777, ditemukan %lld\n", (long long)mode);
        exit(1);
    }

#if defined(_WIN32)
    MoraSockAddrUn addr;
#else
    struct sockaddr_un addr;
#endif
    if (mora_unix_fill_addr(&addr, p) != 0) {
        fprintf(stderr, "error[E0401]: path Unix socket tidak valid atau terlalu panjang: '%s'\n", p);
        exit(1);
    }

#if defined(_WIN32)
    DWORD attr = GetFileAttributesA(p);
    if (attr != INVALID_FILE_ATTRIBUTES) {
        if (attr & FILE_ATTRIBUTE_DIRECTORY) {
            fprintf(stderr, "error[E0401]: path '%s' sudah ada dan bukan Unix domain socket\n", p);
            exit(1);
        }
        mora_unix_fd_t probe = socket(AF_UNIX, SOCK_STREAM, 0);
        if (mora_unix_fd_valid(probe)) {
            if (connect(probe, (const struct sockaddr *)&addr, (int)sizeof(addr)) == 0) {
                mora_unix_fd_close(probe);
                fprintf(stderr, "error[E0401]: Unix socket '%s' sedang aktif dipakai listener lain\n", p);
                exit(1);
            }
            mora_unix_fd_close(probe);
        }
        (void)DeleteFileA(p);
    }
#else
    struct stat st;
    if (lstat(p, &st) == 0) {
        if (!S_ISSOCK(st.st_mode)) {
            fprintf(stderr, "error[E0401]: path '%s' sudah ada dan bukan Unix domain socket\n", p);
            exit(1);
        }
        mora_unix_fd_t probe = socket(AF_UNIX, SOCK_STREAM, 0);
        if (mora_unix_fd_valid(probe)) {
            if (connect(probe, (const struct sockaddr *)&addr, (socklen_t)sizeof(addr)) == 0) {
                mora_unix_fd_close(probe);
                fprintf(stderr, "error[E0401]: Unix socket '%s' sedang aktif dipakai listener lain\n", p);
                exit(1);
            }
            mora_unix_fd_close(probe);
        }
        (void)unlink(p);
    }
#endif

    mora_unix_fd_t fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (!mora_unix_fd_valid(fd)) {
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal membuat Unix socket '%s': Win32 %d\n", p, WSAGetLastError());
#else
        fprintf(stderr, "error[E0401]: gagal membuat Unix socket '%s': %s\n", p, strerror(errno));
#endif
        exit(1);
    }

#if defined(_WIN32)
    if (bind(fd, (const struct sockaddr *)&addr, (int)sizeof(addr)) != 0 || listen(fd, 128) != 0) {
        int err = WSAGetLastError();
        mora_unix_fd_close(fd);
        fprintf(stderr, "error[E0401]: gagal bind Unix socket '%s': Win32 %d\n", p, err);
        exit(1);
    }
#else
    if (bind(fd, (const struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0 || listen(fd, 128) != 0) {
        int saved = errno;
        mora_unix_fd_close(fd);
        fprintf(stderr, "error[E0401]: gagal bind Unix socket '%s': %s\n", p, strerror(saved));
        exit(1);
    }
    if (chmod(p, (mode_t)mode) != 0) {
        int saved = errno;
        mora_unix_fd_close(fd);
        (void)unlink(p);
        fprintf(stderr, "error[E0401]: gagal mengatur mode 0o%llo pada '%s': %s\n", (unsigned long long)mode, p, strerror(saved));
        exit(1);
    }
#endif

    mora_unix_set_nonblock(fd);
    MoraUnixListener *ul = (MoraUnixListener *)calloc(1u, sizeof(MoraUnixListener));
    if (!ul) { fprintf(stderr, "mora native OOM (unix listener)\n"); exit(1); }
    ul->fd = fd;
    ul->path = mora_unix_strdup(p);
    ul->closed = false;
#if defined(_WIN32)
    ul->lock = MORA_RT_MUTEX_INIT;
#else
    pthread_mutex_init(&ul->lock, NULL);
    if (pipe(ul->close_pipe) != 0) {
        ul->close_pipe[0] = -1;
        ul->close_pipe[1] = -1;
    } else {
        mora_unix_set_nonblock(ul->close_pipe[0]);
        mora_unix_set_nonblock(ul->close_pipe[1]);
    }
#endif
    mora_rt_mutex_lock(&g_mora_unix_alloc_lock);
    ul->alloc_next = g_mora_all_unix_listeners;
    g_mora_all_unix_listeners = ul;
    mora_rt_mutex_unlock(&g_mora_unix_alloc_lock);
    return ul;
}

static MoraUnixStream *mora_unix_connect(const char *path) {
    mora_unix_init_once();
    const char *p = path ? path : "";
#if defined(_WIN32)
    MoraSockAddrUn addr;
#else
    struct sockaddr_un addr;
#endif
    if (mora_unix_fill_addr(&addr, p) != 0) {
        fprintf(stderr, "error[E0401]: path Unix socket tidak valid: '%s'\n", p);
        exit(1);
    }
    mora_unix_fd_t fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (!mora_unix_fd_valid(fd)) {
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal terhubung ke Unix socket '%s': Win32 %d\n", p, WSAGetLastError());
#else
        fprintf(stderr, "error[E0401]: gagal terhubung ke Unix socket '%s': %s\n", p, strerror(errno));
#endif
        exit(1);
    }
#if defined(_WIN32)
    if (connect(fd, (const struct sockaddr *)&addr, (int)sizeof(addr)) != 0) {
        int err = WSAGetLastError();
        mora_unix_fd_close(fd);
        fprintf(stderr, "error[E0401]: gagal terhubung ke Unix socket '%s': Win32 %d\n", p, err);
        exit(1);
    }
#else
    while (connect(fd, (const struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
        if (errno == EINTR) continue;
        int saved = errno;
        mora_unix_fd_close(fd);
        fprintf(stderr, "error[E0401]: gagal terhubung ke Unix socket '%s': %s\n", p, strerror(saved));
        exit(1);
    }
#endif
    return mora_unix_stream_alloc(fd, p);
}

static const char *mora_unix_listener_path(MoraUnixListener *ul) {
    if (!ul || !ul->path) return "";
    size_t n = strlen(ul->path);
    char *copy = (char *)mora_arena_alloc(&g_mora_sys_arena, n + 1u);
    memcpy(copy, ul->path, n + 1u);
    return copy;
}

static const char *mora_unix_stream_path(MoraUnixStream *us) {
    if (!us || !us->path) return "";
    size_t n = strlen(us->path);
    char *copy = (char *)mora_arena_alloc(&g_mora_sys_arena, n + 1u);
    memcpy(copy, us->path, n + 1u);
    return copy;
}

static void mora_unix_listener_close(MoraUnixListener *ul) {
    if (!ul) return;
    mora_rt_mutex_lock(&ul->lock);
    if (!ul->closed) {
        ul->closed = true;
        if (mora_unix_fd_valid(ul->fd)) {
            mora_unix_fd_close(ul->fd);
            ul->fd = MORA_UNIX_INVALID_FD;
        }
#if defined(_WIN32)
        if (ul->path && ul->path[0]) (void)DeleteFileA(ul->path);
#else
        if (ul->path && ul->path[0]) (void)unlink(ul->path);
        if (ul->close_pipe[1] >= 0) {
            char b = 1;
            ssize_t wr = write(ul->close_pipe[1], &b, 1u);
            (void)wr;
        }
#endif
    }
    mora_rt_mutex_unlock(&ul->lock);
}

static void mora_unix_stream_close(MoraUnixStream *us) {
    if (!us) return;
    mora_rt_mutex_lock(&us->wr_lock);
    us->closed = true;
    mora_unix_fd_t fd_to_close = us->fd;
    us->fd = MORA_UNIX_INVALID_FD;
    if (mora_unix_fd_valid(fd_to_close)) {
        mora_unix_fd_close(fd_to_close);
    }
#if !defined(_WIN32)
    if (us->close_pipe[1] >= 0) {
        char b = 1;
        ssize_t wr = write(us->close_pipe[1], &b, 1u);
        (void)wr;
    }
#endif
    mora_rt_mutex_unlock(&us->wr_lock);
}

static int mora_unix_poll_readable(mora_unix_fd_t fd, int close_pipe_rd, int timeout_ms) {
#if defined(_WIN32)
    (void)close_pipe_rd;
    if (!mora_unix_fd_valid(fd)) return 0;
    fd_set rfds;
    FD_ZERO(&rfds);
    FD_SET(fd, &rfds);
    struct timeval tv;
    int ms = timeout_ms < 0 ? 20 : timeout_ms;
    tv.tv_sec = ms / 1000;
    tv.tv_usec = (ms % 1000) * 1000;
    return select(0, &rfds, NULL, NULL, &tv);
#else
    struct pollfd pfds[2];
    nfds_t n = 0;
    if (fd >= 0) {
        pfds[n].fd = fd;
        pfds[n].events = POLLIN;
        pfds[n].revents = 0;
        n++;
    }
    if (close_pipe_rd >= 0) {
        pfds[n].fd = close_pipe_rd;
        pfds[n].events = POLLIN;
        pfds[n].revents = 0;
        n++;
    }
    if (n == 0) return 0;
    return poll(pfds, n, timeout_ms);
#endif
}

static bool mora_unix_try_accept_nonblock(MoraUnixListener *ul, MoraUnixStream **out_stream, bool *out_is_some) {
    *out_stream = NULL;
    *out_is_some = false;
    if (!ul) {
        *out_is_some = false;
        return true;
    }
    mora_rt_mutex_lock(&ul->lock);
    if (ul->closed || !mora_unix_fd_valid(ul->fd)) {
        mora_rt_mutex_unlock(&ul->lock);
        *out_is_some = false;
        return true;
    }
    for (;;) {
        mora_unix_fd_t cfd = accept(ul->fd, NULL, NULL);
        if (mora_unix_fd_valid(cfd)) {
            char *p_copy = mora_unix_strdup(ul->path);
            mora_rt_mutex_unlock(&ul->lock);
            *out_stream = mora_unix_stream_alloc(cfd, p_copy);
            free(p_copy);
            *out_is_some = true;
            return true;
        }
        if (mora_unix_eintr()) continue;
        if (mora_unix_would_block()) {
            mora_rt_mutex_unlock(&ul->lock);
            return false;
        }
        bool was_closed = ul->closed;
        mora_rt_mutex_unlock(&ul->lock);
        if (was_closed) {
            *out_is_some = false;
            return true;
        }
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal menerima koneksi pada '%s': Win32 %d\n", ul->path, WSAGetLastError());
#else
        fprintf(stderr, "error[E0401]: gagal menerima koneksi pada '%s': %s\n", ul->path, strerror(errno));
#endif
        exit(1);
    }
}

static bool mora_unix_accept(MoraUnixListener *ul, bool has_timeout, int64_t timeout_ms, MoraUnixStream **out_stream) {
    *out_stream = NULL;
    if (has_timeout && timeout_ms < 0) {
        fprintf(stderr, "error[E0401]: timeout '.accept()' tidak boleh negatif: %lld\n", (long long)timeout_ms);
        exit(1);
    }
    int64_t deadline = has_timeout ? (mora_rt_now_ms() + timeout_ms) : 0;
    for (;;) {
        bool is_some = false;
        if (mora_unix_try_accept_nonblock(ul, out_stream, &is_some)) {
            return is_some;
        }
        int wait_ms = -1;
        if (has_timeout) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                fprintf(stderr, "error[E0401]: timeout pada '.accept()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            wait_ms = (rem > 60000LL) ? 60000 : (int)rem;
        }
        mora_unix_fd_t fd = MORA_UNIX_INVALID_FD;
        int cpipe = -1;
        mora_rt_mutex_lock(&ul->lock);
        if (ul->closed) {
            mora_rt_mutex_unlock(&ul->lock);
            return false;
        }
        fd = ul->fd;
#if !defined(_WIN32)
        cpipe = ul->close_pipe[0];
#endif
        mora_rt_mutex_unlock(&ul->lock);
        (void)mora_unix_poll_readable(fd, cpipe, wait_ms);
    }
}

static const char *mora_unix_take_line_locked(MoraUnixStream *us, size_t nl_pos, bool has_nl) {
    size_t line_len = has_nl ? nl_pos : us->rlen;
    while (line_len > 0 && us->rbuf[line_len - 1u] == '\r') {
        line_len--;
    }
    char *out = (char *)mora_arena_alloc(&g_mora_sys_arena, line_len + 1u);
    if (line_len > 0) memcpy(out, us->rbuf, line_len);
    out[line_len] = '\0';
    size_t consume = has_nl ? (nl_pos + 1u) : us->rlen;
    size_t rem = us->rlen - consume;
    if (rem > 0) memmove(us->rbuf, us->rbuf + consume, rem);
    us->rlen = rem;
    return out;
}

static bool mora_unix_try_read_line_nonblock(MoraUnixStream *us, const char **out_line, bool *out_is_some) {
    *out_line = "";
    *out_is_some = false;
    if (!us) return true;
    mora_rt_mutex_lock(&us->rd_lock);
    for (;;) {
        if (us->rlen > 0) {
            char *nl = (char *)memchr(us->rbuf, '\n', us->rlen);
            if (nl) {
                *out_line = mora_unix_take_line_locked(us, (size_t)(nl - us->rbuf), true);
                *out_is_some = true;
                mora_rt_mutex_unlock(&us->rd_lock);
                return true;
            }
        }
        if (us->closed) {
            *out_is_some = false;
            mora_rt_mutex_unlock(&us->rd_lock);
            return true;
        }
        if (us->eof || !mora_unix_fd_valid(us->fd)) {
            if (us->rlen > 0) {
                *out_line = mora_unix_take_line_locked(us, 0, false);
                *out_is_some = true;
            } else {
                *out_is_some = false;
            }
            mora_rt_mutex_unlock(&us->rd_lock);
            return true;
        }

        char tmp[4096];
#if defined(_WIN32)
        int n = recv(us->fd, tmp, (int)sizeof(tmp), 0);
#else
        ssize_t n = recv(us->fd, tmp, sizeof(tmp), 0);
#endif
        if (n > 0) {
            size_t need = us->rlen + (size_t)n;
            if (need > us->rcap) {
                size_t nc = us->rcap == 0 ? 4096u : us->rcap * 2u;
                while (nc < need) nc *= 2u;
                char *nb = (char *)realloc(us->rbuf, nc);
                if (!nb) { fprintf(stderr, "mora native OOM (unix rbuf)\n"); exit(1); }
                us->rbuf = nb;
                us->rcap = nc;
            }
            memcpy(us->rbuf + us->rlen, tmp, (size_t)n);
            us->rlen = need;
            continue;
        }
        if (n == 0) {
            us->eof = true;
            continue;
        }
        if (mora_unix_eintr()) continue;
        if (mora_unix_would_block()) {
            mora_rt_mutex_unlock(&us->rd_lock);
            return false;
        }
        if (us->closed) {
            us->eof = true;
            continue;
        }
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal membaca dari '%s': Win32 %d\n", us->path, WSAGetLastError());
#else
        fprintf(stderr, "error[E0401]: gagal membaca dari '%s': %s\n", us->path, strerror(errno));
#endif
        exit(1);
    }
}

static bool mora_unix_read_line(MoraUnixStream *us, bool has_timeout, int64_t timeout_ms, const char **out_line) {
    *out_line = "";
    if (has_timeout && timeout_ms < 0) {
        fprintf(stderr, "error[E0401]: timeout '.read_line()' tidak boleh negatif: %lld\n", (long long)timeout_ms);
        exit(1);
    }
    int64_t deadline = has_timeout ? (mora_rt_now_ms() + timeout_ms) : 0;
    for (;;) {
        bool is_some = false;
        if (mora_unix_try_read_line_nonblock(us, out_line, &is_some)) {
            return is_some;
        }
        int wait_ms = -1;
        if (has_timeout) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                fprintf(stderr, "error[E0401]: timeout pada '.read_line()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            wait_ms = (rem > 60000LL) ? 60000 : (int)rem;
        }
        if (us->closed || !mora_unix_fd_valid(us->fd)) {
            return false;
        }
        int cpipe = -1;
#if !defined(_WIN32)
        cpipe = us->close_pipe[0];
#endif
        (void)mora_unix_poll_readable(us->fd, cpipe, wait_ms);
    }
}

static void mora_unix_write_bytes_locked(MoraUnixStream *us, const char *data, size_t len) {
    size_t sent = 0;
    while (sent < len) {
        if (us->closed || !mora_unix_fd_valid(us->fd)) {
            fprintf(stderr, "error[E0401]: UnixStream '%s' sudah ditutup\n", us->path);
            exit(1);
        }
        size_t rem = len - sent;
        if (rem > 65536u) rem = 65536u;
#if defined(_WIN32)
        int n = send(us->fd, data + sent, (int)rem, 0);
#else
        ssize_t n = send(us->fd, data + sent, rem, 0);
#endif
        if (n > 0) {
            sent += (size_t)n;
            continue;
        }
        if (n < 0 && mora_unix_eintr()) continue;
        if (n < 0 && mora_unix_would_block()) {
#if defined(_WIN32)
            fd_set wfds;
            FD_ZERO(&wfds);
            FD_SET(us->fd, &wfds);
            struct timeval tv = {5, 0};
            (void)select(0, NULL, &wfds, NULL, &tv);
#else
            struct pollfd pfd;
            pfd.fd = us->fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            (void)poll(&pfd, 1, 5000);
#endif
            continue;
        }
#if defined(_WIN32)
        fprintf(stderr, "error[E0401]: gagal menulis ke '%s': Win32 %d\n", us->path, WSAGetLastError());
#else
        fprintf(stderr, "error[E0401]: gagal menulis ke '%s': %s\n", us->path, strerror(errno));
#endif
        exit(1);
    }
}

static void mora_unix_write(MoraUnixStream *us, const char *data, bool append_newline) {
    if (!us) return;
    const char *s = data ? data : "";
    size_t len = strlen(s);
    mora_rt_mutex_lock(&us->wr_lock);
    if (us->closed || !mora_unix_fd_valid(us->fd)) {
        mora_rt_mutex_unlock(&us->wr_lock);
        fprintf(stderr, "error[E0401]: UnixStream '%s' sudah ditutup\n", us->path);
        exit(1);
    }
    if (len > 0) mora_unix_write_bytes_locked(us, s, len);
    if (append_newline) mora_unix_write_bytes_locked(us, "\n", 1u);
    mora_rt_mutex_unlock(&us->wr_lock);
}

static void mora_unix_free(void) {
    mora_rt_mutex_lock(&g_mora_unix_alloc_lock);
    MoraUnixStream *scur = g_mora_all_unix_streams;
    g_mora_all_unix_streams = NULL;
    MoraUnixListener *lcur = g_mora_all_unix_listeners;
    g_mora_all_unix_listeners = NULL;
    mora_rt_mutex_unlock(&g_mora_unix_alloc_lock);

    while (scur) {
        MoraUnixStream *nxt = scur->alloc_next;
        mora_unix_stream_close(scur);
#if !defined(_WIN32)
        if (scur->close_pipe[0] >= 0) close(scur->close_pipe[0]);
        if (scur->close_pipe[1] >= 0) close(scur->close_pipe[1]);
        pthread_mutex_destroy(&scur->rd_lock);
        pthread_mutex_destroy(&scur->wr_lock);
#endif
        free(scur->rbuf);
        free(scur->path);
        free(scur);
        scur = nxt;
    }

    while (lcur) {
        MoraUnixListener *nxt = lcur->alloc_next;
        mora_unix_listener_close(lcur);
#if !defined(_WIN32)
        if (lcur->close_pipe[0] >= 0) close(lcur->close_pipe[0]);
        if (lcur->close_pipe[1] >= 0) close(lcur->close_pipe[1]);
        pthread_mutex_destroy(&lcur->lock);
#endif
        free(lcur->path);
        free(lcur);
        lcur = nxt;
    }
}
