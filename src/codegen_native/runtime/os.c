
#include <errno.h>
#include <sys/types.h>
#include <sys/stat.h>
#if defined(_WIN32)
#include <direct.h>
#ifndef S_ISDIR
#define S_ISDIR(m) (((m) & _S_IFMT) == _S_IFDIR)
#endif
#else
#include <sys/wait.h>
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#endif

typedef struct {
    int64_t status;
    const char *f_stdout;
    const char *f_stderr;
} MoraProcResult;

static int g_mora_argc = 0;
static char **g_mora_argv = NULL;

static bool mora_os_is_sep(char c) {
    return c == '/' || c == '\\';
}

static const char *mora_os_last_sep(const char *p) {
    const char *last = NULL;
    for (; p && *p; p++) {
        if (mora_os_is_sep(*p)) last = p;
    }
    return last;
}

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
#if defined(_WIN32)
    return (int64_t)GetCurrentProcessId();
#else
    return (int64_t)getpid();
#endif
}

static void mora_os_chmod(const char *path, int64_t mode) {
    if (mode < 0 || mode > 07777) {
        fprintf(stderr, "error[E0401]: mode os.chmod harus dalam rentang 0..=07777, ditemukan %lld\n", (long long)mode);
        exit(1);
    }
#if defined(_WIN32)
    const char *p = path ? path : "";
    DWORD attr = GetFileAttributesA(p);
    if (attr == INVALID_FILE_ATTRIBUTES) {
        fprintf(stderr, "error[E0401]: gagal mengubah permission '%s': Win32 error %lu\n", p, (unsigned long)GetLastError());
        exit(1);
    }
    DWORD next_attr = (mode & 0222) != 0 ? (attr & ~FILE_ATTRIBUTE_READONLY) : (attr | FILE_ATTRIBUTE_READONLY);
    if (!SetFileAttributesA(p, next_attr)) {
        fprintf(stderr, "error[E0401]: gagal mengubah permission '%s': Win32 error %lu\n", p, (unsigned long)GetLastError());
        exit(1);
    }
#else
    if (chmod(path, (mode_t)mode) != 0) {
        fprintf(stderr, "error[E0401]: gagal mengubah permission '%s': %s\n", path, strerror(errno));
        exit(1);
    }
#endif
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

static MoraBytes mora_io_read_exact(int64_t n, bool *out_ok) {
    if (n < 0) {
        fprintf(stderr, "error[E0401]: io.read_exact: n harus >= 0, ditemukan %lld\n", (long long)n);
        exit(1);
    }
#if defined(_WIN32)
    (void)_setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t want = (size_t)n;
    if (want == 0u) {
        *out_ok = true;
        return mora_bytes_from_raw(NULL, 0u);
    }
    uint8_t *buf = (uint8_t *)malloc(want);
    if (!buf) {
        fprintf(stderr, "mora native OOM (io.read_exact)\n");
        exit(1);
    }
    size_t got = 0u;
    while (got < want) {
        size_t r = fread(buf + got, 1u, want - got, stdin);
        if (r == 0u) {
            if (ferror(stdin)) {
                free(buf);
                fprintf(stderr, "error[E0401]: gagal membaca stdin io.read_exact: %s\n", strerror(errno));
                exit(1);
            }
            free(buf);
            *out_ok = false;
            return mora_bytes_from_raw(NULL, 0u);
        }
        got += r;
    }
    MoraBytes out = mora_bytes_from_raw(buf, want);
    free(buf);
    *out_ok = true;
    return out;
}

static int64_t mora_io_write_bytes(MoraBytes b) {
#if defined(_WIN32)
    (void)_setmode(_fileno(stdout), _O_BINARY);
#endif
    const uint8_t *ptr = (b.buf && b.buf->data) ? (b.buf->data + b.off) : NULL;
    if (b.len > 0u && ptr) {
        size_t w = fwrite(ptr, 1u, b.len, stdout);
        if (w != b.len) {
            fprintf(stderr, "error[E0401]: gagal menulis stdout io.write_bytes: %s\n", strerror(errno));
            exit(1);
        }
    }
    fflush(stdout);
    return (int64_t)b.len;
}

static int mora_mkdir_one(const char *path) {
#if defined(_WIN32)
    return _mkdir(path);
#else
    return mkdir(path, 0755);
#endif
}

static bool mora_os_is_dir_raw(const char *path) {
#if defined(_WIN32)
    DWORD attr = GetFileAttributesA(path);
    return attr != INVALID_FILE_ATTRIBUTES && (attr & FILE_ATTRIBUTE_DIRECTORY) != 0;
#else
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
#endif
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
    if (len > 1 && mora_os_is_sep(tmp[len - 1]) && !(len == 3 && tmp[1] == ':')) {
        tmp[len - 1] = '\0';
    }
    for (char *p = tmp + 1; *p; p++) {
        if (mora_os_is_sep(*p)) {
            if ((size_t)(p - tmp) == 2u && tmp[1] == ':') {
                continue;
            }
            char saved_sep = *p;
            *p = '\0';
            if (mora_mkdir_one(tmp) != 0 && errno != EEXIST) {
                int saved = errno;
                free(tmp);
                errno = saved;
                return false;
            }
            *p = saved_sep;
        }
    }
    if (!(strlen(tmp) == 2u && tmp[1] == ':') && mora_mkdir_one(tmp) != 0 && errno != EEXIST) {
        int saved = errno;
        free(tmp);
        errno = saved;
        return false;
    }
    if (!mora_os_is_dir_raw(tmp)) {
        free(tmp);
        errno = EEXIST;
        return false;
    }
    free(tmp);
    return true;
}

static const char *mora_fs_read(MoraArena *a, const char *path) {
    const char *p = path ? path : "";
    if (mora_os_is_dir_raw(p)) {
#ifdef EISDIR
        fprintf(stderr, "error[E0401]: gagal membaca file '%s': %s\n", p, strerror(EISDIR));
#else
        fprintf(stderr, "error[E0401]: gagal membaca file '%s': Is a directory\n", p);
#endif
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
    const char *slash = mora_os_last_sep(p);
    if (slash && slash > p) {
        size_t plen = (size_t)(slash - p);
        if (!(plen == 2u && p[1] == ':')) {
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

static MoraBytes mora_fs_read_bytes(const char *path) {
    const char *p = path ? path : "";
    if (mora_os_is_dir_raw(p)) {
#ifdef EISDIR
        fprintf(stderr, "error[E0401]: gagal membaca file bytes '%s': %s\n", p, strerror(EISDIR));
#else
        fprintf(stderr, "error[E0401]: gagal membaca file bytes '%s': Is a directory\n", p);
#endif
        exit(1);
    }
    FILE *fp = fopen(p, "rb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal membaca file bytes '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    uint8_t *acc = NULL;
    size_t len = 0u;
    size_t cap = 0u;
    uint8_t chunk[4096];
    for (;;) {
        size_t n = fread(chunk, 1u, sizeof(chunk), fp);
        if (n > 0u) {
            if (len + n > cap) {
                size_t new_cap = cap == 0u ? 4096u : cap;
                while (new_cap < len + n) new_cap *= 2u;
                uint8_t *nb = (uint8_t *)realloc(acc, new_cap);
                if (!nb) {
                    free(acc);
                    fclose(fp);
                    fprintf(stderr, "mora native OOM (fs.read_bytes)\n");
                    exit(1);
                }
                acc = nb;
                cap = new_cap;
            }
            memcpy(acc + len, chunk, n);
            len += n;
        }
        if (n < sizeof(chunk)) {
            if (ferror(fp)) {
                int saved = errno;
                free(acc);
                fclose(fp);
                fprintf(stderr, "error[E0401]: gagal membaca file bytes '%s': %s\n", p, strerror(saved));
                exit(1);
            }
            break;
        }
    }
    fclose(fp);
    MoraBytes out = mora_bytes_from_raw(acc, len);
    free(acc);
    return out;
}

static void mora_fs_write_bytes(const char *path, MoraBytes data) {
    const char *p = path ? path : "";
    const char *slash = mora_os_last_sep(p);
    if (slash && slash > p) {
        size_t plen = (size_t)(slash - p);
        if (!(plen == 2u && p[1] == ':')) {
            char *parent = (char *)malloc(plen + 1u);
            if (!parent) { fprintf(stderr, "mora native OOM (fs.write_bytes parent)\n"); exit(1); }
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
    }
    FILE *fp = fopen(p, "wb");
    if (!fp) {
        fprintf(stderr, "error[E0401]: gagal menulis file bytes '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    if (data.len > 0u && data.buf && data.buf->data) {
        if (fwrite(data.buf->data + data.off, 1u, data.len, fp) != data.len) {
            int saved = errno;
            fclose(fp);
            fprintf(stderr, "error[E0401]: gagal menulis file bytes '%s': %s\n", p, strerror(saved));
            exit(1);
        }
    }
    if (fclose(fp) != 0) {
        fprintf(stderr, "error[E0401]: gagal menulis file bytes '%s': %s\n", p, strerror(errno));
        exit(1);
    }
}

static bool mora_fs_exists(const char *path) {
    if (!path || !*path) return false;
#if defined(_WIN32)
    return GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES;
#else
    struct stat st;
    return stat(path, &st) == 0;
#endif
}

static bool mora_fs_is_dir(const char *path) {
    return path && *path && mora_os_is_dir_raw(path);
}

static int64_t mora_fs_file_size(const char *path) {
    const char *p = path ? path : "";
#if defined(_WIN32)
    struct _stat64 st;
    if (_stat64(p, &st) != 0) {
        fprintf(stderr, "error[E0401]: gagal membaca ukuran '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    if ((st.st_mode & _S_IFDIR) != 0) {
        fprintf(stderr, "error[E0401]: '%s' adalah direktori\n", p);
        exit(1);
    }
    return (int64_t)st.st_size;
#else
    struct stat st;
    if (stat(p, &st) != 0) {
        fprintf(stderr, "error[E0401]: gagal membaca ukuran '%s': %s\n", p, strerror(errno));
        exit(1);
    }
    if (S_ISDIR(st.st_mode)) {
        fprintf(stderr, "error[E0401]: '%s' adalah direktori\n", p);
        exit(1);
    }
    return (int64_t)st.st_size;
#endif
}

static void mora_fs_rename(const char *src, const char *dst) {
    const char *s = src ? src : "";
    const char *d = dst ? dst : "";
#if defined(_WIN32)
    if (!MoveFileExA(s, d, MOVEFILE_REPLACE_EXISTING)) {
        fprintf(stderr, "error[E0401]: gagal memindahkan '%s' ke '%s': Win32 error %lu\n", s, d, (unsigned long)GetLastError());
        exit(1);
    }
#else
    if (rename(s, d) != 0) {
        fprintf(stderr, "error[E0401]: gagal memindahkan '%s' ke '%s': %s\n", s, d, strerror(errno));
        exit(1);
    }
#endif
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
#if defined(_WIN32)
    if (!mora_os_is_dir_raw(p)) {
        fprintf(stderr, "error[E0401]: gagal membaca direktori '%s': bukan direktori\n", p);
        exit(1);
    }
    size_t plen = strlen(p);
    bool has_sep = plen > 0 && mora_os_is_sep(p[plen - 1]);
    char *pat = (char *)malloc(plen + (has_sep ? 1u : 2u) + 1u);
    if (!pat) { fprintf(stderr, "mora native OOM (fs.list_dir)\n"); exit(1); }
    sprintf(pat, has_sep ? "%s*" : "%s\\*", p);
    WIN32_FIND_DATAA ffd;
    HANDLE hf = FindFirstFileA(pat, &ffd);
    free(pat);
    MoraList out = mora_list_new(sizeof(const char *), 0);
    if (hf == INVALID_HANDLE_VALUE) {
        DWORD err = GetLastError();
        if (err == ERROR_FILE_NOT_FOUND || err == ERROR_NO_MORE_FILES) {
            return out;
        }
        fprintf(stderr, "error[E0401]: gagal membaca direktori '%s': Win32 error %lu\n", p, (unsigned long)err);
        exit(1);
    }
    do {
        if (strcmp(ffd.cFileName, ".") == 0 || strcmp(ffd.cFileName, "..") == 0) continue;
        size_t nl = strlen(ffd.cFileName);
        char *copy = (char *)mora_arena_alloc(a, nl + 1u);
        memcpy(copy, ffd.cFileName, nl + 1u);
        mora_list_push_raw(&out, &copy, sizeof(const char *), NULL);
    } while (FindNextFileA(hf, &ffd));
    FindClose(hf);
#else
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
#endif
    if (out.buf && out.buf->len > 1) {
        qsort(out.buf->data, out.buf->len, sizeof(const char *), mora_cstr_cmp);
    }
    return out;
}

static void mora_fs_remove(const char *path) {
    const char *p = path ? path : "";
#if defined(_WIN32)
    DWORD attr = GetFileAttributesA(p);
    if (attr == INVALID_FILE_ATTRIBUTES) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': Win32 error %lu\n", p, (unsigned long)GetLastError());
        exit(1);
    }
    if ((attr & FILE_ATTRIBUTE_DIRECTORY) == 0) {
        if ((attr & FILE_ATTRIBUTE_READONLY) != 0) {
            (void)SetFileAttributesA(p, attr & ~FILE_ATTRIBUTE_READONLY);
        }
        if (!DeleteFileA(p)) {
            fprintf(stderr, "error[E0401]: gagal menghapus '%s': Win32 error %lu\n", p, (unsigned long)GetLastError());
            exit(1);
        }
        return;
    }
    if ((attr & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        if (!RemoveDirectoryA(p)) {
            fprintf(stderr, "error[E0401]: gagal menghapus '%s': Win32 error %lu\n", p, (unsigned long)GetLastError());
            exit(1);
        }
        return;
    }
    size_t plen = strlen(p);
    bool has_sep = plen > 0 && mora_os_is_sep(p[plen - 1]);
    char *pat = (char *)malloc(plen + (has_sep ? 1u : 2u) + 1u);
    if (!pat) { fprintf(stderr, "mora native OOM (fs.remove)\n"); exit(1); }
    sprintf(pat, has_sep ? "%s*" : "%s\\*", p);
    WIN32_FIND_DATAA ffd;
    HANDLE hf = FindFirstFileA(pat, &ffd);
    free(pat);
    if (hf != INVALID_HANDLE_VALUE) {
        do {
            if (strcmp(ffd.cFileName, ".") == 0 || strcmp(ffd.cFileName, "..") == 0) continue;
            size_t nlen = strlen(ffd.cFileName);
            char *child = (char *)malloc(plen + (has_sep ? 0u : 1u) + nlen + 1u);
            if (!child) { fprintf(stderr, "mora native OOM (fs.remove child)\n"); exit(1); }
            sprintf(child, has_sep ? "%s%s" : "%s\\%s", p, ffd.cFileName);
            mora_fs_remove(child);
            free(child);
        } while (FindNextFileA(hf, &ffd));
        FindClose(hf);
    }
    if ((attr & FILE_ATTRIBUTE_READONLY) != 0) {
        (void)SetFileAttributesA(p, attr & ~FILE_ATTRIBUTE_READONLY);
    }
    if (!RemoveDirectoryA(p)) {
        fprintf(stderr, "error[E0401]: gagal menghapus '%s': Win32 error %lu\n", p, (unsigned long)GetLastError());
        exit(1);
    }
#else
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
#endif
}

#if defined(_WIN32)
typedef struct {
    HANDLE handle;
    MoraStrBuf *sb;
} MoraWinPipeDrain;

static unsigned __stdcall mora_win_pipe_drain_worker(void *arg) {
    MoraWinPipeDrain *d = (MoraWinPipeDrain *)arg;
    char buf[4096];
    DWORD got = 0;
    while (ReadFile(d->handle, buf, (DWORD)sizeof(buf), &got, NULL) && got > 0) {
        mora_sb_push_bytes(d->sb, buf, (size_t)got);
    }
    return 0u;
}

static bool mora_win_ascii_ieq_n(const char *a, const char *b, size_t n) {
    for (size_t i = 0; i < n; i++) {
        unsigned char ca = (unsigned char)a[i];
        unsigned char cb = (unsigned char)b[i];
        if (ca >= 'A' && ca <= 'Z') ca += 32u;
        if (cb >= 'A' && cb <= 'Z') cb += 32u;
        if (ca != cb) return false;
    }
    return true;
}

static void mora_win_append_cmdline_arg(MoraStrBuf *sb, const char *arg) {
    const char *s = arg ? arg : "";
    bool need_quote = (*s == '\0');
    for (const char *p = s; *p; p++) {
        if (*p == ' ' || *p == '\t' || *p == '"') {
            need_quote = true;
            break;
        }
    }
    if (!need_quote) {
        mora_sb_push_str(sb, s);
        return;
    }
    mora_sb_push_bytes(sb, "\"", 1);
    size_t backslashes = 0;
    for (const char *p = s; *p; p++) {
        if (*p == '\\') {
            backslashes++;
        } else if (*p == '"') {
            for (size_t j = 0; j < backslashes * 2u + 1u; j++) {
                mora_sb_push_bytes(sb, "\\", 1);
            }
            mora_sb_push_bytes(sb, "\"", 1);
            backslashes = 0;
        } else {
            for (size_t j = 0; j < backslashes; j++) {
                mora_sb_push_bytes(sb, "\\", 1);
            }
            backslashes = 0;
            mora_sb_push_bytes(sb, p, 1);
        }
    }
    for (size_t j = 0; j < backslashes * 2u; j++) {
        mora_sb_push_bytes(sb, "\\", 1);
    }
    mora_sb_push_bytes(sb, "\"", 1);
}

static char *mora_win_build_env_block(MoraMap env_map) {
    LPCH raw = GetEnvironmentStringsA();
    size_t cap = 64u;
    size_t count = 0u;
    char **entries = (char **)malloc(cap * sizeof(char *));
    if (!entries) {
        if (raw) FreeEnvironmentStringsA(raw);
        fprintf(stderr, "mora native OOM (win env)\n");
        exit(1);
    }
    if (raw) {
        const char *cur = raw;
        while (*cur) {
            size_t elen = strlen(cur);
            if (count == cap) {
                cap *= 2u;
                char **ne = (char **)realloc(entries, cap * sizeof(char *));
                if (!ne) {
                    FreeEnvironmentStringsA(raw);
                    fprintf(stderr, "mora native OOM (win env)\n");
                    exit(1);
                }
                entries = ne;
            }
            char *copy = (char *)malloc(elen + 1u);
            if (!copy) {
                FreeEnvironmentStringsA(raw);
                fprintf(stderr, "mora native OOM (win env entry)\n");
                exit(1);
            }
            memcpy(copy, cur, elen + 1u);
            entries[count++] = copy;
            cur += elen + 1u;
        }
        FreeEnvironmentStringsA(raw);
    }
    if (env_map.buf) {
        const char **ks = (const char **)env_map.buf->keys;
        const char **vs = (const char **)env_map.buf->vals;
        for (size_t i = 0; i < env_map.buf->len; i++) {
            const char *k = ks[i] ? ks[i] : "";
            const char *v = vs[i] ? vs[i] : "";
            size_t klen = strlen(k);
            size_t vlen = strlen(v);
            char *kv = (char *)malloc(klen + 1u + vlen + 1u);
            if (!kv) { fprintf(stderr, "mora native OOM (win env kv)\n"); exit(1); }
            memcpy(kv, k, klen);
            kv[klen] = '=';
            memcpy(kv + klen + 1u, v, vlen + 1u);
            bool replaced = false;
            for (size_t j = 0; j < count; j++) {
                if (klen > 0 && strlen(entries[j]) > klen && entries[j][klen] == '=' &&
                    mora_win_ascii_ieq_n(entries[j], k, klen)) {
                    free(entries[j]);
                    entries[j] = kv;
                    replaced = true;
                    break;
                }
            }
            if (!replaced) {
                if (count == cap) {
                    cap *= 2u;
                    char **ne = (char **)realloc(entries, cap * sizeof(char *));
                    if (!ne) { fprintf(stderr, "mora native OOM (win env)\n"); exit(1); }
                    entries = ne;
                }
                entries[count++] = kv;
            }
        }
    }
    MoraStrBuf sb;
    mora_sb_init(&sb);
    for (size_t i = 0; i < count; i++) {
        mora_sb_push_bytes(&sb, entries[i], strlen(entries[i]) + 1u);
        free(entries[i]);
    }
    free(entries);
    mora_sb_push_bytes(&sb, "\0", 1u);
    return sb.buf;
}
#endif

static MoraProcResult mora_proc_run(MoraArena *a, const char *cmd, MoraList args, bool has_env, MoraMap env_map) {
    const char *c = cmd ? cmd : "";
    size_t argc = args.buf ? args.buf->len : 0;
    const char **arg_items = args.buf ? (const char **)args.buf->data : NULL;

#if defined(_WIN32)
    MoraStrBuf cmd_sb;
    mora_sb_init(&cmd_sb);
    mora_win_append_cmdline_arg(&cmd_sb, c);
    for (size_t i = 0; i < argc; i++) {
        mora_sb_push_bytes(&cmd_sb, " ", 1u);
        mora_win_append_cmdline_arg(&cmd_sb, arg_items[i] ? arg_items[i] : "");
    }

    SECURITY_ATTRIBUTES sa;
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;

    HANDLE out_rd = NULL, out_wr = NULL, err_rd = NULL, err_wr = NULL;
    if (!CreatePipe(&out_rd, &out_wr, &sa, 0) || !CreatePipe(&err_rd, &err_wr, &sa, 0)) {
        DWORD err = GetLastError();
        if (out_rd) CloseHandle(out_rd);
        if (out_wr) CloseHandle(out_wr);
        if (err_rd) CloseHandle(err_rd);
        if (err_wr) CloseHandle(err_wr);
        free(cmd_sb.buf);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': Win32 error %lu\n", c, (unsigned long)err);
        exit(1);
    }
    (void)SetHandleInformation(out_rd, HANDLE_FLAG_INHERIT, 0);
    (void)SetHandleInformation(err_rd, HANDLE_FLAG_INHERIT, 0);

    STARTUPINFOA si;
    memset(&si, 0, sizeof(si));
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = out_wr;
    si.hStdError = err_wr;

    PROCESS_INFORMATION pi;
    memset(&pi, 0, sizeof(pi));

    char *env_block = (has_env && env_map.buf && env_map.buf->len > 0) ? mora_win_build_env_block(env_map) : NULL;

    fflush(stdout);
    fflush(stderr);
    BOOL ok = CreateProcessA(
        NULL,
        cmd_sb.buf,
        NULL,
        NULL,
        TRUE,
        0,
        env_block,
        NULL,
        &si,
        &pi
    );
    DWORD create_err = ok ? 0u : GetLastError();
    free(env_block);
    free(cmd_sb.buf);
    CloseHandle(out_wr);
    CloseHandle(err_wr);

    if (!ok) {
        CloseHandle(out_rd);
        CloseHandle(err_rd);
        fprintf(stderr, "error[E0401]: gagal menjalankan '%s': Win32 error %lu\n", c, (unsigned long)create_err);
        exit(1);
    }

    MoraStrBuf out_sb;
    MoraStrBuf err_sb;
    mora_sb_init(&out_sb);
    mora_sb_init(&err_sb);

    MoraWinPipeDrain err_drain = { err_rd, &err_sb };
    HANDLE drain_th = (HANDLE)_beginthreadex(NULL, 0, mora_win_pipe_drain_worker, &err_drain, 0, NULL);

    char buf[4096];
    DWORD got = 0;
    while (ReadFile(out_rd, buf, (DWORD)sizeof(buf), &got, NULL) && got > 0) {
        mora_sb_push_bytes(&out_sb, buf, (size_t)got);
    }
    if (drain_th) {
        WaitForSingleObject(drain_th, INFINITE);
        CloseHandle(drain_th);
    } else {
        while (ReadFile(err_rd, buf, (DWORD)sizeof(buf), &got, NULL) && got > 0) {
            mora_sb_push_bytes(&err_sb, buf, (size_t)got);
        }
    }
    CloseHandle(out_rd);
    CloseHandle(err_rd);

    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD exit_code = 0;
    if (!GetExitCodeProcess(pi.hProcess, &exit_code)) {
        exit_code = (DWORD)-1;
    }
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);

    MoraProcResult res;
    res.status = (int64_t)(int32_t)exit_code;
    res.f_stdout = mora_sb_finish(a, &out_sb);
    res.f_stderr = mora_sb_finish(a, &err_sb);
    return res;
#else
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
#endif
}

#define MORA_OS_RUNTIME_INCLUDED 1

typedef struct MoraChildProc {
    int64_t pid;
    int stdin_fd;
    int stdout_fd;
    int stderr_fd;
    bool exited;
    int exit_code;
    char *out_buf;
    size_t out_len;
    size_t out_cap;
    bool out_eof;
    char *err_buf;
    size_t err_len;
    size_t err_cap;
    bool err_eof;
} MoraChildProc;

#ifdef _WIN32

static MoraChildProc *mora_proc_spawn(const char *cmd, MoraList args, bool has_env, MoraMap env) {
    (void)cmd; (void)args; (void)has_env; (void)env;
    fprintf(stderr, "error[E0501]: proc.spawn belum didukung pada target Win32 native\n");
    exit(1);
    return NULL;
}
static int64_t mora_child_pid(MoraChildProc *cp) { return cp ? cp->pid : -1; }
static bool mora_child_is_alive(MoraChildProc *cp) { (void)cp; return false; }
static void mora_child_write(MoraChildProc *cp, const char *s, bool add_nl) { (void)cp; (void)s; (void)add_nl; }
static void mora_child_close_stdin(MoraChildProc *cp) { (void)cp; }
static const char *mora_child_read_line_raw(MoraArena *a, MoraChildProc *cp, bool is_stderr, bool has_t, int64_t t_ms, bool try_only, bool *out_ok) {
    (void)a; (void)cp; (void)is_stderr; (void)has_t; (void)t_ms; (void)try_only;
    *out_ok = false;
    return "";
}
static bool mora_child_try_read_line_nonblock(MoraArena *a, MoraChildProc *cp, bool is_stderr, const char **out_line, bool *out_is_some) {
    (void)a; (void)cp; (void)is_stderr; (void)out_line; (void)out_is_some;
    return false;
}
static int64_t mora_child_wait(MoraChildProc *cp, bool has_t, int64_t t_ms) {
    (void)cp; (void)has_t; (void)t_ms;
    return -1;
}
static void mora_child_kill(MoraChildProc *cp) { (void)cp; }

#else

static void mora_child_set_nonblock(int fd) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags >= 0) (void)fcntl(fd, F_SETFL, flags | O_NONBLOCK);
}

static MoraChildProc *mora_proc_spawn(const char *cmd, MoraList args, bool has_env, MoraMap env) {
    const char *c = cmd ? cmd : "";
    int in_p[2], out_p[2], err_p[2];
    if (pipe(in_p) != 0 || pipe(out_p) != 0 || pipe(err_p) != 0) {
        fprintf(stderr, "error[E0401]: proc.spawn pipe gagal: %s\n", strerror(errno));
        exit(1);
    }

    size_t argc = args.buf ? args.buf->len : 0u;
    const char **argv_items = args.buf ? (const char **)args.buf->data : NULL;
    char **c_argv = (char **)malloc((argc + 2u) * sizeof(char *));
    if (!c_argv) { fprintf(stderr, "mora native OOM (proc.spawn argv)\n"); exit(1); }
    c_argv[0] = (char *)c;
    for (size_t i = 0u; i < argc; i++) {
        c_argv[i + 1u] = (char *)(argv_items[i] ? argv_items[i] : "");
    }
    c_argv[argc + 1u] = NULL;

    pid_t pid = fork();
    if (pid < 0) {
        int saved = errno;
        free(c_argv);
        close(in_p[0]); close(in_p[1]);
        close(out_p[0]); close(out_p[1]);
        close(err_p[0]); close(err_p[1]);
        fprintf(stderr, "error[E0401]: proc.spawn fork gagal: %s\n", strerror(saved));
        exit(1);
    }
    if (pid == 0) {
        (void)setpgid(0, 0);
        dup2(in_p[0], STDIN_FILENO);
        dup2(out_p[1], STDOUT_FILENO);
        dup2(err_p[1], STDERR_FILENO);
        close(in_p[0]); close(in_p[1]);
        close(out_p[0]); close(out_p[1]);
        close(err_p[0]); close(err_p[1]);
        if (has_env && env.buf) {
            for (size_t i = 0u; i < env.buf->len; i++) {
                const char *k = ((const char **)env.buf->keys)[i];
                const char *v = ((const char **)env.buf->vals)[i];
                if (k) setenv(k, v ? v : "", 1);
            }
        }
        execvp(c, c_argv);
        _exit(127);
    }

    free(c_argv);
    close(in_p[0]);
    close(out_p[1]);
    close(err_p[1]);
    mora_child_set_nonblock(out_p[0]);
    mora_child_set_nonblock(err_p[0]);

    MoraChildProc *cp = (MoraChildProc *)calloc(1u, sizeof(MoraChildProc));
    if (!cp) { fprintf(stderr, "mora native OOM (ChildProc)\n"); exit(1); }
    cp->pid = (int64_t)pid;
    cp->stdin_fd = in_p[1];
    cp->stdout_fd = out_p[0];
    cp->stderr_fd = err_p[0];
    return cp;
}

static int64_t mora_child_pid(MoraChildProc *cp) {
    return cp ? cp->pid : -1;
}

static void mora_child_poll_exit(MoraChildProc *cp) {
    if (!cp || cp->exited || cp->pid <= 0) return;
    int st = 0;
    pid_t r = waitpid((pid_t)cp->pid, &st, WNOHANG);
    if (r == (pid_t)cp->pid) {
        cp->exited = true;
        cp->exit_code = WIFEXITED(st) ? WEXITSTATUS(st) : -1;
    }
}

static bool mora_child_is_alive(MoraChildProc *cp) {
    if (!cp) return false;
    mora_child_poll_exit(cp);
    return !cp->exited;
}

static void mora_child_write(MoraChildProc *cp, const char *s, bool add_nl) {
    if (!cp || cp->stdin_fd < 0) return;
    const char *p = s ? s : "";
    size_t len = strlen(p);
    size_t off = 0u;
    while (off < len) {
        ssize_t w = write(cp->stdin_fd, p + off, len - off);
        if (w < 0) {
            if (errno == EINTR) continue;
            break;
        }
        off += (size_t)w;
    }
    if (add_nl) {
        const char nl = '\n';
        for (;;) {
            ssize_t w = write(cp->stdin_fd, &nl, 1u);
            if (w < 0 && errno == EINTR) continue;
            break;
        }
    }
}

static void mora_child_close_stdin(MoraChildProc *cp) {
    if (!cp || cp->stdin_fd < 0) return;
    close(cp->stdin_fd);
    cp->stdin_fd = -1;
}

static void mora_child_buf_append(char **buf, size_t *len, size_t *cap, const char *src, size_t n) {
    if (n == 0u) return;
    if (*len + n > *cap) {
        size_t nc = *cap ? *cap : 256u;
        while (nc < *len + n) nc *= 2u;
        char *nb = (char *)realloc(*buf, nc);
        if (!nb) { fprintf(stderr, "mora native OOM (child buf)\n"); exit(1); }
        *buf = nb;
        *cap = nc;
    }
    memcpy(*buf + *len, src, n);
    *len += n;
}

static bool mora_child_pop_line(MoraArena *a, char **buf, size_t *len, bool eof, const char **out_line) {
    if (!*buf || *len == 0u) return false;
    char *nl = (char *)memchr(*buf, '\n', *len);
    if (nl) {
        size_t idx = (size_t)(nl - *buf);
        size_t slen = idx;
        if (slen > 0u && (*buf)[slen - 1u] == '\r') slen--;
        char *s = (char *)mora_arena_alloc(a, slen + 1u);
        if (slen > 0u) memcpy(s, *buf, slen);
        s[slen] = '\0';
        size_t rem = *len - (idx + 1u);
        if (rem > 0u) memmove(*buf, *buf + idx + 1u, rem);
        *len = rem;
        *out_line = s;
        return true;
    }
    if (eof) {
        size_t slen = *len;
        if (slen > 0u && (*buf)[slen - 1u] == '\r') slen--;
        char *s = (char *)mora_arena_alloc(a, slen + 1u);
        if (slen > 0u) memcpy(s, *buf, slen);
        s[slen] = '\0';
        *len = 0u;
        *out_line = s;
        return true;
    }
    return false;
}

static void mora_child_drain_fd_nonblock(int *fd, char **buf, size_t *len, size_t *cap, bool *eof) {
    if (*fd < 0 || *eof) return;
    char tmp[4096];
    for (;;) {
        ssize_t n = read(*fd, tmp, sizeof(tmp));
        if (n > 0) {
            mora_child_buf_append(buf, len, cap, tmp, (size_t)n);
        } else if (n == 0) {
            *eof = true;
            close(*fd);
            *fd = -1;
            break;
        } else {
            if (errno == EINTR) continue;
            if (errno == EAGAIN || errno == EWOULDBLOCK) break;
            *eof = true;
            close(*fd);
            *fd = -1;
            break;
        }
    }
}

static bool mora_child_try_read_line_nonblock(MoraArena *a, MoraChildProc *cp, bool is_stderr, const char **out_line, bool *out_is_some) {
    if (!cp) { *out_is_some = false; return true; }
    int *fd = is_stderr ? &cp->stderr_fd : &cp->stdout_fd;
    char **buf = is_stderr ? &cp->err_buf : &cp->out_buf;
    size_t *len = is_stderr ? &cp->err_len : &cp->out_len;
    size_t *cap = is_stderr ? &cp->err_cap : &cp->out_cap;
    bool *eof = is_stderr ? &cp->err_eof : &cp->out_eof;

    mora_child_drain_fd_nonblock(fd, buf, len, cap, eof);
    const char *line = NULL;
    if (mora_child_pop_line(a, buf, len, *eof, &line)) {
        *out_line = line;
        *out_is_some = true;
        return true;
    }
    if (*eof) {
        *out_line = NULL;
        *out_is_some = false;
        return true;
    }
    return false;
}

static int64_t mora_os_now_ms_mono(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000LL + (int64_t)(ts.tv_nsec / 1000000LL);
}

static const char *mora_child_read_line_raw(
    MoraArena *a, MoraChildProc *cp, bool is_stderr,
    bool has_timeout, int64_t timeout_ms, bool try_only, bool *out_ok
) {
    *out_ok = false;
    if (!cp) return "";
    int *fd = is_stderr ? &cp->stderr_fd : &cp->stdout_fd;
    char **buf = is_stderr ? &cp->err_buf : &cp->out_buf;
    size_t *len = is_stderr ? &cp->err_len : &cp->out_len;
    size_t *cap = is_stderr ? &cp->err_cap : &cp->out_cap;
    bool *eof = is_stderr ? &cp->err_eof : &cp->out_eof;

    mora_child_drain_fd_nonblock(fd, buf, len, cap, eof);
    const char *line = NULL;
    if (mora_child_pop_line(a, buf, len, *eof, &line)) {
        *out_ok = true;
        return line;
    }
    if (*eof || try_only) return "";

    int64_t deadline = has_timeout ? (mora_os_now_ms_mono() + (timeout_ms < 0 ? 0 : timeout_ms)) : 0;
    for (;;) {
        int wait_ms = -1;
        if (has_timeout) {
            int64_t rem = deadline - mora_os_now_ms_mono();
            if (rem <= 0) return "";
            wait_ms = (rem > 2000000000LL) ? 2000000000 : (int)rem;
        }
        struct pollfd pfd;
        pfd.fd = *fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int pr = poll(&pfd, 1, wait_ms);
        if (pr < 0) {
            if (errno == EINTR) continue;
            return "";
        }
        if (pr == 0) return "";
        mora_child_drain_fd_nonblock(fd, buf, len, cap, eof);
        if (mora_child_pop_line(a, buf, len, *eof, &line)) {
            *out_ok = true;
            return line;
        }
        if (*eof) return "";
    }
}

static void mora_child_kill(MoraChildProc *cp) {
    if (!cp) return;
    mora_child_close_stdin(cp);
    if (!cp->exited && cp->pid > 0) {
        (void)kill(-(pid_t)cp->pid, SIGKILL);
        int st = 0;
        while (waitpid((pid_t)cp->pid, &st, 0) < 0 && errno == EINTR) {}
        cp->exited = true;
        cp->exit_code = WIFEXITED(st) ? WEXITSTATUS(st) : -1;
    }
    if (cp->stdout_fd >= 0) { close(cp->stdout_fd); cp->stdout_fd = -1; cp->out_eof = true; }
    if (cp->stderr_fd >= 0) { close(cp->stderr_fd); cp->stderr_fd = -1; cp->err_eof = true; }
}

static int64_t mora_child_wait(MoraChildProc *cp, bool has_timeout, int64_t timeout_ms) {
    if (!cp) return -1;
    int64_t deadline = has_timeout ? (mora_os_now_ms_mono() + (timeout_ms < 0 ? 0 : timeout_ms)) : 0;
    for (;;) {
        mora_child_poll_exit(cp);
        if (cp->exited) return (int64_t)cp->exit_code;
        if (has_timeout && mora_os_now_ms_mono() >= deadline) {
            return -1;
        }
        usleep(2000);
    }
}

#endif
