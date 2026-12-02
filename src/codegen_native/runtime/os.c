
#include <errno.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>

typedef struct {
    int64_t status;
    const char *f_stdout;
    const char *f_stderr;
} MoraProcResult;

static int g_mora_argc = 0;
static char **g_mora_argv = NULL;

static MoraList mora_os_args(void) {
    int n = g_mora_argc > 1 ? (g_mora_argc - 1) : 0;
    MoraList out = mora_list_new(sizeof(const char *), (size_t)n);
    if (n > 0) {
        const char **arr = (const char **)out.buf->data;
        for (int i = 0; i < n; i++) {
            arr[i] = g_mora_argv[i + 1];
        }
    }
    return out;
}

static void mora_os_exit(int64_t code) {
    fflush(stdout);
    fflush(stderr);
    exit((int)code);
}

static int64_t mora_os_pid(void) {
    return (int64_t)getpid();
}

static void mora_os_chmod(const char *path, int64_t mode) {
    if (mode < 0 || mode > 07777) {
        fprintf(stderr, "error[E0401]: mode os.chmod harus dalam rentang 0..=07777, ditemukan %lld\n", (long long)mode);
        exit(1);
    }
    if (chmod(path, (mode_t)mode) != 0) {
        fprintf(stderr, "error[E0401]: gagal mengubah permission '%s': %s\n", path, strerror(errno));
        exit(1);
    }
}

static const char *mora_io_read_line(MoraArena *a) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    int c = 0;
    while ((c = fgetc(stdin)) != EOF) {
        if (c == '\n') break;
        char ch = (char)c;
        mora_sb_push_bytes(&sb, &ch, 1);
    }
    if (ferror(stdin)) {
        free(sb.buf);
        fprintf(stderr, "error[E0401]: gagal membaca stdin io.read_line: %s\n", strerror(errno));
        exit(1);
    }
    while (sb.len > 0 && (sb.buf[sb.len - 1] == '\n' || sb.buf[sb.len - 1] == '\r')) {
        sb.len--;
    }
    sb.buf[sb.len] = '\0';
    return mora_sb_finish(a, &sb);
}

static bool mora_mkdir_p(const char *path) {
    if (!path || !*path) {
        errno = ENOENT;
        return false;
    }
    size_t len = strlen(path);
    char *tmp = (char *)malloc(len + 1u);
    if (!tmp) { fprintf(stderr, "mora native OOM (mkdir)\n"); exit(1); }
    memcpy(tmp, path, len + 1u);
    if (len > 1 && tmp[len - 1] == '/') tmp[len - 1] = '\0';
    for (char *p = tmp + 1; *p; p++) {
        if (*p == '/') {
            *p = '\0';
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) {
                int saved = errno;
                free(tmp);
                errno = saved;
                return false;
            }
            *p = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) {
        int saved = errno;
        free(tmp);
        errno = saved;
        return false;
    }
    struct stat st;
    if (stat(tmp, &st) != 0 || !S_ISDIR(st.st_mode)) {
        free(tmp);
        errno = EEXIST;
        return false;
    }
    free(tmp);
    return true;
}

static const char *mora_fs_read(MoraArena *a, const char *path) {
    const char *p = path ? path : "";
    struct stat st;
    if (stat(p, &st) == 0 && S_ISDIR(st.st_mode)) {
        fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(EISDIR));
        exit(1);
    }
    FILE *fp = fopen(p, "rb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    MoraStrBuf sb;
    mora_sb_init(&sb);
    char buf[4096];
    for (;;) {
        size_t n = fread(buf, 1, sizeof(buf), fp);
        if (n > 0) mora_sb_push_bytes(&sb, buf, n);
        if (n < sizeof(buf)) {
            if (ferror(fp)) {
                int saved = errno;
                fclose(fp);
                free(sb.buf);
                fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(saved));
                exit(1);
            }
            break;
        }
    }
    fclose(fp);
    return mora_sb_finish(a, &sb);
}

static void mora_fs_write(const char *path, const char *content) {
    const char *p = path ? path : "";
    const char *c = content ? content : "";
    const char *slash = strrchr(p, '/');
    if (slash && slash > p) {
        size_t plen = (size_t)(slash - p);
        char *parent = (char *)malloc(plen + 1u);
        if (!parent) { fprintf(stderr, "mora native OOM (fs.write parent)\n"); exit(1); }
        memcpy(parent, p, plen);
        parent[plen] = '\0';
        if (strcmp(parent, ".") != 0 && !mora_mkdir_p(parent)) {
            int saved = errno;
            fprintf(stderr, "error[E0401]: gagal membuat direktori '%s': %s\n", parent, strerror(saved));
            free(parent);
            exit(1);
        }
        free(parent);
    }
    FILE *fp = fopen(p, "wb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal menulis file '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    size_t n = strlen(c);
    if (n > 0 && fwrite(c, 1, n, fp) != n) {
        int saved = errno;
        fclose(fp);
        fprintf(stderr, "error[E0401]: gagal menulis file '%s': %s\n", p, strerror(saved));
        exit(1);
    }
    if (fclose(fp) != 0) {
        fprintf(stderr, "error[E0401]: gagal menulis file '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static bool mora_fs_exists(const char *path) {
    struct stat st;
    return path && stat(path, &st) == 0;
}

static bool mora_fs_is_dir(const char *path) {
    struct stat st;
    return path && stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

static void mora_fs_mkdir(const char *path) {
    const char *p = path ? path : "";
    if (!mora_mkdir_p(p)) {
        fprintf(stderr, "error[E0401]: gagal membuat direktori '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static int mora_cstr_cmp(const void *a, const void *b) {
    const char *sa = *(const char *const *)a;
    const char *sb = *(const char *const *)b;
    return strcmp(sa ? sa : "", sb ? sb : "");
}

static MoraList mora_fs_list_dir(MoraArena *a, const char *path) {
    const char *p = path ? path : "";
    DIR *dir = opendir(p);
    if (!dir) {
        fprintf(stderr, "error[E0401]: gagal membaca direktori '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    MoraList out = mora_list_new(sizeof(const char *), 0);
    struct dirent *ent = NULL;
    while ((ent = readdir(dir)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        size_t nl = strlen(ent->d_name);
        char *copy = (char *)mora_arena_alloc(a, nl + 1u);
        memcpy(copy, ent->d_name, nl + 1u);
        mora_list_push_raw(&out, &copy, sizeof(const char *), NULL);
    }
    closedir(dir);
    if (out.buf && out.buf->len > 1) {
        qsort(out.buf->data, out.buf->len, sizeof(const char *), mora_cstr_cmp);
    }
    return out;
}

static void mora_fs_remove(const char *path) {
    const char *p = path ? path : "";
    struct stat st;
    if (lstat(p, &st) != 0) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    if (!S_ISDIR(st.st_mode)) {
        if (unlink(p) != 0) {
            fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
            exit(1);
        }
        return;
    }
    DIR *dir = opendir(p);
    if (!dir) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    size_t plen = strlen(p);
    bool need_slash = plen == 0 || p[plen - 1] != '/';
    struct dirent *ent = NULL;
    while ((ent = readdir(dir)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        size_t nlen = strlen(ent->d_name);
        char *child = (char *)malloc(plen + (need_slash ? 1u : 0u) + nlen + 1u);
        if (!child) { fprintf(stderr, "mora native OOM (fs.remove)\n"); exit(1); }
        sprintf(child, need_slash ? "%s/%s" : "%s%s", p, ent->d_name);
        mora_fs_remove(child);
        free(child);
    }
    closedir(dir);
    if (rmdir(p) != 0) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static MoraProcResult mora_proc_run(MoraArena *a, const char *cmd, MoraList args, bool has_env, MoraMap env_map) {
    const char *c = cmd ? cmd : "";
    size_t argc = args.buf ? args.buf->len : 0;
    const char **arg_items = args.buf ? (const char **)args.buf->data : NULL;
    char **c_argv = (char **)malloc((argc + 2u) * sizeof(char *));
    if (!c_argv) { fprintf(stderr, "mora native OOM (proc argv)\n"); exit(1); }
    c_argv[0] = (char *)c;
    for (size_t i = 0; i < argc; i++) {
        c_argv[i + 1] = (char *)(arg_items[i] ? arg_items[i] : "");
    }
    c_argv[argc + 1] = NULL;

    int out_pipe[2] = {-1, -1};
    int err_pipe[2] = {-1, -1};
    int exec_pipe[2] = {-1, -1};
    if (pipe(out_pipe) != 0 || pipe(err_pipe) != 0 || pipe(exec_pipe) != 0) {
        int saved = errno;
        if (out_pipe[0] >= 0) { close(out_pipe[0]); close(out_pipe[1]); }
        if (err_pipe[0] >= 0) { close(err_pipe[0]); close(err_pipe[1]); }
        if (exec_pipe[0] >= 0) { close(exec_pipe[0]); close(exec_pipe[1]); }
        free(c_argv);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': %s\n", c, strerror(saved));
        exit(1);
    }
    fcntl(exec_pipe[1], F_SETFD, FD_CLOEXEC);

    fflush(stdout);
    fflush(stderr);
    pid_t pid = fork();
    if (pid < 0) {
        int saved = errno;
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        close(exec_pipe[0]); close(exec_pipe[1]);
        free(c_argv);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': %s\n", c, strerror(saved));
        exit(1);
    }
    if (pid == 0) {
        close(out_pipe[0]);
        close(err_pipe[0]);
        close(exec_pipe[0]);
        dup2(out_pipe[1], STDOUT_FILENO);
        dup2(err_pipe[1], STDERR_FILENO);
        close(out_pipe[1]);
        close(err_pipe[1]);
        if (has_env && env_map.buf) {
            const char **ks = (const char **)env_map.buf->keys;
            const char **vs = (const char **)env_map.buf->vals;
            for (size_t i = 0; i < env_map.buf->len; i++) {
                setenv(ks[i] ? ks[i] : "", vs[i] ? vs[i] : "", 1);
            }
        }
        execvp(c, c_argv);
        int e = errno;
        ssize_t wr = write(exec_pipe[1], &e, sizeof(e));
        (void)wr;
        close(exec_pipe[1]);
        _exit(127);
    }

    close(out_pipe[1]);
    close(err_pipe[1]);
    close(exec_pipe[1]);

    MoraStrBuf out_sb;
    MoraStrBuf err_sb;
    mora_sb_init(&out_sb);
    mora_sb_init(&err_sb);
    struct pollfd pfds[2];
    pfds[0].fd = out_pipe[0];
    pfds[0].events = POLLIN;
    pfds[0].revents = 0;
    pfds[1].fd = err_pipe[0];
    pfds[1].events = POLLIN;
    pfds[1].revents = 0;
    int open_cnt = 2;
    char buf[4096];
    while (open_cnt > 0) {
        int pr = poll(pfds, 2, -1);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        for (int i = 0; i < 2; i++) {
            if (pfds[i].fd < 0) continue;
            if (pfds[i].revents & (POLLIN | POLLHUP | POLLERR | POLLNVAL)) {
                ssize_t n = read(pfds[i].fd, buf, sizeof(buf));
                if (n > 0) {
                    mora_sb_push_bytes(i == 0 ? &out_sb : &err_sb, buf, (size_t)n);
                } else if (n == 0 || (errno != EINTR)) {
                    close(pfds[i].fd);
                    pfds[i].fd = -1;
                    open_cnt--;
                }
            }
        }
    }
    if (pfds[0].fd >= 0) close(pfds[0].fd);
    if (pfds[1].fd >= 0) close(pfds[1].fd);

    int exec_err = 0;
    ssize_t er = 0;
    for (;;) {
        er = read(exec_pipe[0], &exec_err, sizeof(exec_err));
        if (er < 0 && errno == EINTR) continue;
        break;
    }
    close(exec_pipe[0]);

    int st = 0;
    while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
    free(c_argv);

    if (er == (ssize_t)sizeof(exec_err)) {
        free(out_sb.buf);
        free(err_sb.buf);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': %s\n", c, strerror(exec_err));
        exit(1);
    }

    MoraProcResult res;
    res.status = WIFEXITED(st) ? (int64_t)WEXITSTATUS(st) : -1;
    res.f_stdout = mora_sb_finish(a, &out_sb);
    res.f_stderr = mora_sb_finish(a, &err_sb);
    return res;
}
