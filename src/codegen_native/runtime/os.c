
#include <errno.h>
#include <sys/types.h>
#include <sys/stat.h>
#if defined(_WIN32)
#include <direct.h>
#include <fcntl.h>
#include <io.h>
#ifndef S_ISDIR
#define S_ISDIR(m) (((m) & _S_IFMT) == _S_IFDIR)
#endif
#else
#include <sys/wait.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <termios.h>
#include <pthread.h>
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#include <signal.h>
#ifndef SIGWINCH
#define SIGWINCH 28
#endif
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

static void mora_fs_atomic_write(const char *path, const char *content) {
#if defined(_WIN32)
    const char *sep = mora_os_last_sep(path);
#else
    const char *sep = strrchr(path, '/');
#endif
    const char *base = sep ? sep + 1 : path;
#if defined(_WIN32)
    if (!sep && path[0] && path[1] == ':') base = path + 2;
    size_t base_len = strlen(base);
    if (base_len && (base[base_len - 1] == '.' || base[base_len - 1] == ' ')) {
        fprintf(stderr, "error[E0401]: fs.atomic_write rejects ambiguous Windows destination '%s'\n", path);
        exit(1);
    }
#endif
    size_t prefix = (size_t)(base - path);
    size_t cap = prefix + 64u;
    char *tmp = malloc(cap);
    FILE *fp = NULL;
    if (!tmp) {
        fprintf(stderr, "error[E0401]: fs.atomic_write allocation failed\n");
        exit(1);
    }
#if defined(_WIN32)
    unsigned long pid = GetCurrentProcessId();
#else
    unsigned long pid = (unsigned long)getpid();
#endif
    for (unsigned attempt = 0; attempt < 128; ++attempt) {
        memcpy(tmp, path, prefix);
        snprintf(tmp + prefix, cap - prefix, ".mora-checkpoint-%lu-%u", pid, attempt);
#if defined(_WIN32)
        if (_stricmp(tmp + prefix, base) == 0) continue;
#else
        if (strcmp(tmp + prefix, base) == 0) continue;
#endif
#if defined(_WIN32)
        int fd = _open(tmp, _O_WRONLY | _O_CREAT | _O_EXCL | _O_BINARY,
                       _S_IREAD | _S_IWRITE);
        if (fd >= 0) {
            fp = _fdopen(fd, "wb");
            if (!fp) { _close(fd); remove(tmp); break; }
        }
#else
        int fd = open(tmp, O_WRONLY | O_CREAT | O_EXCL, 0600);
        if (fd >= 0) {
            fp = fdopen(fd, "wb");
            if (!fp) { close(fd); remove(tmp); break; }
        }
#endif
        if (fp || errno != EEXIST) break;
    }
    const char *stage = "create temporary file";
    if (fp) {
        size_t len = strlen(content);
        bool ok = fwrite(content, 1, len, fp) == len;
        if (fclose(fp) != 0) ok = false;
        stage = ok ? "replace destination" : "write temporary file";
#if defined(_WIN32)
        if (ok) ok = MoveFileExA(tmp, path, MOVEFILE_REPLACE_EXISTING) != 0;
#else
        if (ok) ok = rename(tmp, path) == 0;
#endif
        if (ok) { free(tmp); return; }
        remove(tmp);
    }
    free(tmp);
    fprintf(stderr, "error[E0401]: fs.atomic_write failed to %s for '%s'\n", stage, path);
    exit(1);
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

/* ==== term.* & fs.walk_parallel ==== */
static bool mora_term_is_tty(void) {
#if defined(_WIN32)
    return _isatty(_fileno(stdin)) != 0 && _isatty(_fileno(stdout)) != 0;
#else
    return isatty(0) != 0 && isatty(1) != 0;
#endif
}

static MoraList mora_term_size(void) {
    int64_t cols = 80;
    int64_t rows = 24;
#if defined(_WIN32)
    CONSOLE_SCREEN_BUFFER_INFO csbi;
    if (GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &csbi)) {
        int64_t w = (int64_t)(csbi.srWindow.Right - csbi.srWindow.Left + 1);
        int64_t h = (int64_t)(csbi.srWindow.Bottom - csbi.srWindow.Top + 1);
        if (w > 0 && h > 0) { cols = w; rows = h; }
    }
#else
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    if (ioctl(1, TIOCGWINSZ, &ws) == 0 && ws.ws_col > 0 && ws.ws_row > 0) {
        cols = (int64_t)ws.ws_col;
        rows = (int64_t)ws.ws_row;
    }
#endif
    MoraList lst = mora_list_new(sizeof(int64_t), 0);
    mora_list_push_raw(&lst, &cols, sizeof(int64_t), NULL);
    mora_list_push_raw(&lst, &rows, sizeof(int64_t), NULL);
    return lst;
}

#if !defined(_WIN32)
static struct termios g_mora_saved_termios;
static bool g_mora_has_saved_termios = false;
#endif

static bool mora_term_enable_raw(void) {
#if defined(_WIN32)
    return false;
#else
    if (!isatty(0)) return false;
    struct termios orig;
    if (tcgetattr(0, &orig) != 0) return false;
    if (!g_mora_has_saved_termios) {
        g_mora_saved_termios = orig;
        g_mora_has_saved_termios = true;
    }
    struct termios raw = orig;
    raw.c_iflag &= (tcflag_t)~(BRKINT | ICRNL | INPCK | ISTRIP | IXON);
    raw.c_oflag &= (tcflag_t)~(OPOST);
    raw.c_cflag |= (tcflag_t)(CS8);
    raw.c_lflag &= (tcflag_t)~(ECHO | ICANON | IEXTEN | ISIG);
    raw.c_cc[VMIN] = 0;
    raw.c_cc[VTIME] = 1;
    return tcsetattr(0, TCSANOW, &raw) == 0;
#endif
}

static void mora_term_disable_raw(void) {
#if !defined(_WIN32)
    if (g_mora_has_saved_termios) {
        (void)tcsetattr(0, TCSANOW, &g_mora_saved_termios);
        g_mora_has_saved_termios = false;
    }
#endif
}

static void mora_term_enter_alt_screen(void) {
    fwrite("\x1b[?1049h\x1b[2J\x1b[H", 1u, 15u, stdout);
    fflush(stdout);
}

static void mora_term_leave_alt_screen(void) {
    fwrite("\x1b[?1049l", 1u, 8u, stdout);
    fflush(stdout);
}

static void mora_term_map_set(MoraArena *a, MoraMap *m, const char *k, const char *v) {
    size_t vl = strlen(v);
    char *vc = (char *)mora_arena_alloc(a, vl + 1u);
    memcpy(vc, v, vl + 1u);
    const char *kp = k;
    const char *vp = vc;
    mora_map_set_raw(m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &kp, &vp, NULL);
}

static bool mora_term_read_event_raw(MoraArena *a, int64_t timeout_ms, MoraMap *out_map) {
#if defined(_WIN32)
    (void)a;
    (void)timeout_ms;
    (void)out_map;
    return false;
#else
    struct pollfd pfd;
    pfd.fd = 0;
    pfd.events = POLLIN;
    pfd.revents = 0;
    int to = (timeout_ms < 0) ? -1 : (timeout_ms > 2147483647LL ? 2147483647 : (int)timeout_ms);
    int rc = poll(&pfd, 1, to);
    if (rc <= 0 || !(pfd.revents & POLLIN)) return false;
    uint8_t buf[32];
    ssize_t n = read(0, buf, sizeof(buf));
    if (n <= 0) return false;
    size_t len = (size_t)n;

    MoraMap m = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    if (len >= 6u && buf[0] == 0x1bu && buf[1] == '[' && buf[2] == '<') {
        size_t tp = 0u;
        for (size_t i = 3u; i < len; i++) {
            if (buf[i] == 'M' || buf[i] == 'm') { tp = i; break; }
        }
        if (tp > 3u) {
            char tmp[32];
            size_t bl = tp - 3u;
            if (bl >= sizeof(tmp)) bl = sizeof(tmp) - 1u;
            memcpy(tmp, buf + 3u, bl);
            tmp[bl] = '\0';
            unsigned btn = 0u, mx = 0u, my = 0u;
            if (sscanf(tmp, "%u;%u;%u", &btn, &mx, &my) == 3) {
                const char *bstr = (btn & 3u) == 0u ? "left" : ((btn & 3u) == 1u ? "middle" : ((btn & 3u) == 2u ? "right" : "other"));
                char xb[16], yb[16];
                snprintf(xb, sizeof(xb), "%u", mx);
                snprintf(yb, sizeof(yb), "%u", my);
                mora_term_map_set(a, &m, "kind", "mouse");
                mora_term_map_set(a, &m, "button", bstr);
                mora_term_map_set(a, &m, "x", xb);
                mora_term_map_set(a, &m, "y", yb);
                mora_term_map_set(a, &m, "action", buf[tp] == 'm' ? "release" : "press");
                *out_map = m;
                return true;
            }
        }
    }
    const char *key = NULL;
    char keybuf[16];
    if (len >= 3u && buf[0] == 0x1bu && buf[1] == '[') {
        switch (buf[2]) {
            case 'A': key = "Up"; break;
            case 'B': key = "Down"; break;
            case 'C': key = "Right"; break;
            case 'D': key = "Left"; break;
            case 'H': key = "Home"; break;
            case 'F': key = "End"; break;
            case '3': if (len >= 4u && buf[3] == '~') key = "Delete"; break;
            case '5': if (len >= 4u && buf[3] == '~') key = "PageUp"; break;
            case '6': if (len >= 4u && buf[3] == '~') key = "PageDown"; break;
            default: break;
        }
    }
    if (!key) {
        uint8_t b0 = buf[0];
        if (b0 == '\r' || b0 == '\n') key = "Enter";
        else if (b0 == 0x1bu) key = "Esc";
        else if (b0 == '\t') key = "Tab";
        else if (b0 == 0x7fu || b0 == 0x08u) key = "Backspace";
        else if (b0 >= 1u && b0 <= 26u) {
            snprintf(keybuf, sizeof(keybuf), "Ctrl+%c", (char)('a' + (b0 - 1u)));
            key = keybuf;
        } else {
            size_t clen = (b0 < 0x80u) ? 1u : ((b0 & 0xe0u) == 0xc0u ? 2u : ((b0 & 0xf0u) == 0xe0u ? 3u : 4u));
            if (clen > len) clen = len;
            memcpy(keybuf, buf, clen);
            keybuf[clen] = '\0';
            key = keybuf;
        }
    }
    mora_term_map_set(a, &m, "kind", "key");
    mora_term_map_set(a, &m, "key", key);
    *out_map = m;
    return true;
#endif
}

typedef struct {
    char **dirs;
    size_t head;
    size_t tail;
    size_t cap;
    size_t active;
    bool done;
    char **files;
    size_t files_len;
    size_t files_cap;
#if defined(_WIN32)
    CRITICAL_SECTION lock;
    CONDITION_VARIABLE cv;
#else
    pthread_mutex_t lock;
    pthread_cond_t cv;
#endif
} MoraWalkCtx;

static void mora_walk_lock(MoraWalkCtx *w) {
#if defined(_WIN32)
    EnterCriticalSection(&w->lock);
#else
    pthread_mutex_lock(&w->lock);
#endif
}

static void mora_walk_unlock(MoraWalkCtx *w) {
#if defined(_WIN32)
    LeaveCriticalSection(&w->lock);
#else
    pthread_mutex_unlock(&w->lock);
#endif
}

static void mora_walk_push_dir(MoraWalkCtx *w, char *path) {
    if (w->tail == w->cap) {
        size_t active_q = w->tail - w->head;
        if (w->head > 0u) {
            if (active_q > 0u) memmove(w->dirs, w->dirs + w->head, active_q * sizeof(char *));
            w->head = 0u;
            w->tail = active_q;
        }
        if (w->tail == w->cap) {
            size_t nc = w->cap == 0u ? 64u : w->cap * 2u;
            w->dirs = (char **)realloc(w->dirs, nc * sizeof(char *));
            w->cap = nc;
        }
    }
    w->dirs[w->tail++] = path;
}

static void mora_walk_push_file(MoraWalkCtx *w, char *path) {
    if (w->files_len == w->files_cap) {
        size_t nc = w->files_cap == 0u ? 64u : w->files_cap * 2u;
        w->files = (char **)realloc(w->files, nc * sizeof(char *));
        w->files_cap = nc;
    }
    w->files[w->files_len++] = path;
}

static char *mora_walk_strdup_slash(const char *s) {
    size_t n = strlen(s);
    char *p = (char *)malloc(n + 1u);
    for (size_t i = 0u; i < n; i++) p[i] = (s[i] == '\\') ? '/' : s[i];
    p[n] = '\0';
    return p;
}

static char *mora_walk_join(const char *dir, const char *name) {
    size_t dl = strlen(dir);
    size_t nl = strlen(name);
    bool has_sep = (dl > 0u && (dir[dl - 1u] == '/' || dir[dl - 1u] == '\\'));
    char *p = (char *)malloc(dl + (has_sep ? 0u : 1u) + nl + 1u);
    memcpy(p, dir, dl);
    size_t pos = dl;
    if (!has_sep) p[pos++] = '/';
    memcpy(p + pos, name, nl);
    p[pos + nl] = '\0';
    for (size_t i = 0u; i < pos + nl; i++) {
        if (p[i] == '\\') p[i] = '/';
    }
    return p;
}

static void mora_walk_worker_run(MoraWalkCtx *w) {
    for (;;) {
        char *dir = NULL;
        mora_walk_lock(w);
        for (;;) {
            if (w->done) {
                mora_walk_unlock(w);
                return;
            }
            if (w->head < w->tail) {
                dir = w->dirs[w->head++];
                w->active++;
                break;
            }
            if (w->active == 0u) {
                w->done = true;
#if defined(_WIN32)
                WakeAllConditionVariable(&w->cv);
#else
                pthread_cond_broadcast(&w->cv);
#endif
                mora_walk_unlock(w);
                return;
            }
#if defined(_WIN32)
            SleepConditionVariableCS(&w->cv, &w->lock, INFINITE);
#else
            pthread_cond_wait(&w->cv, &w->lock);
#endif
        }
        mora_walk_unlock(w);

        char **lfiles = NULL;
        size_t lfn = 0u, lfc = 0u;
        char **ldirs = NULL;
        size_t ldn = 0u, ldc = 0u;

#if defined(_WIN32)
        char *pat = mora_walk_join(dir, "*");
        WIN32_FIND_DATAA fd;
        HANDLE fh = FindFirstFileA(pat, &fd);
        free(pat);
        if (fh != INVALID_HANDLE_VALUE) {
            do {
                if (strcmp(fd.cFileName, ".") == 0 || strcmp(fd.cFileName, "..") == 0) continue;
                char *full = mora_walk_join(dir, fd.cFileName);
                if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
                    if (ldn == ldc) { ldc = ldc == 0u ? 8u : ldc * 2u; ldirs = (char **)realloc(ldirs, ldc * sizeof(char *)); }
                    ldirs[ldn++] = full;
                } else {
                    if (lfn == lfc) { lfc = lfc == 0u ? 16u : lfc * 2u; lfiles = (char **)realloc(lfiles, lfc * sizeof(char *)); }
                    lfiles[lfn++] = full;
                }
            } while (FindNextFileA(fh, &fd));
            FindClose(fh);
        }
#else
        DIR *dp = opendir(dir);
        if (dp) {
            struct dirent *ent;
            while ((ent = readdir(dp)) != NULL) {
                if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
                char *full = mora_walk_join(dir, ent->d_name);
                struct stat st;
                if (lstat(full, &st) == 0) {
                    if (S_ISDIR(st.st_mode)) {
                        if (ldn == ldc) { ldc = ldc == 0u ? 8u : ldc * 2u; ldirs = (char **)realloc(ldirs, ldc * sizeof(char *)); }
                        ldirs[ldn++] = full;
                    } else if (S_ISREG(st.st_mode)) {
                        if (lfn == lfc) { lfc = lfc == 0u ? 16u : lfc * 2u; lfiles = (char **)realloc(lfiles, lfc * sizeof(char *)); }
                        lfiles[lfn++] = full;
                    } else {
                        free(full);
                    }
                } else {
                    free(full);
                }
            }
            closedir(dp);
        }
#endif
        free(dir);

        mora_walk_lock(w);
        for (size_t i = 0u; i < lfn; i++) mora_walk_push_file(w, lfiles[i]);
        for (size_t i = 0u; i < ldn; i++) mora_walk_push_dir(w, ldirs[i]);
        free(lfiles);
        free(ldirs);
        w->active--;
        if (w->head >= w->tail && w->active == 0u) w->done = true;
#if defined(_WIN32)
        WakeAllConditionVariable(&w->cv);
#else
        pthread_cond_broadcast(&w->cv);
#endif
        mora_walk_unlock(w);
    }
}

#if defined(_WIN32)
static unsigned __stdcall mora_walk_win_entry(void *arg) {
    mora_walk_worker_run((MoraWalkCtx *)arg);
    return 0u;
}
#else
static void *mora_walk_posix_entry(void *arg) {
    mora_walk_worker_run((MoraWalkCtx *)arg);
    return NULL;
}
#endif

static int mora_walk_cmp_str(const void *a, const void *b) {
    const char *sa = *(const char *const *)a;
    const char *sb = *(const char *const *)b;
    return strcmp(sa, sb);
}

static MoraList mora_fs_walk_parallel(MoraArena *a, const char *root, int64_t threads) {
    const char *r = (root && root[0]) ? root : ".";
    struct stat st;
    if (stat(r, &st) != 0) {
        fprintf(stderr, "error[E0401]: path '%s' tidak ditemukan\n", r);
        exit(1);
    }
    MoraList out = mora_list_new(sizeof(const char *), 0);
    if (!S_ISDIR(st.st_mode)) {
        char *s = mora_walk_strdup_slash(r);
        size_t sl = strlen(s);
        char *ac = (char *)mora_arena_alloc(a, sl + 1u);
        memcpy(ac, s, sl + 1u);
        free(s);
        const char *ap = ac;
        mora_list_push_raw(&out, &ap, sizeof(const char *), NULL);
        return out;
    }

    int nw = (threads < 1) ? 1 : (threads > 16 ? 16 : (int)threads);
    MoraWalkCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
#if defined(_WIN32)
    InitializeCriticalSection(&ctx.lock);
    InitializeConditionVariable(&ctx.cv);
#else
    pthread_mutex_init(&ctx.lock, NULL);
    pthread_cond_init(&ctx.cv, NULL);
#endif
    mora_walk_push_dir(&ctx, mora_walk_strdup_slash(r));

#if defined(_WIN32)
    HANDLE ths[16];
    for (int i = 0; i < nw; i++) ths[i] = (HANDLE)_beginthreadex(NULL, 0, mora_walk_win_entry, &ctx, 0, NULL);
    for (int i = 0; i < nw; i++) { if (ths[i]) { WaitForSingleObject(ths[i], INFINITE); CloseHandle(ths[i]); } }
    DeleteCriticalSection(&ctx.lock);
#else
    pthread_t ths[16];
    for (int i = 0; i < nw; i++) (void)pthread_create(&ths[i], NULL, mora_walk_posix_entry, &ctx);
    for (int i = 0; i < nw; i++) (void)pthread_join(ths[i], NULL);
    pthread_cond_destroy(&ctx.cv);
    pthread_mutex_destroy(&ctx.lock);
#endif
    free(ctx.dirs);

    if (ctx.files_len > 1u) {
        qsort(ctx.files, ctx.files_len, sizeof(char *), mora_walk_cmp_str);
    }
    for (size_t i = 0u; i < ctx.files_len; i++) {
        size_t fl = strlen(ctx.files[i]);
        char *ac = (char *)mora_arena_alloc(a, fl + 1u);
        memcpy(ac, ctx.files[i], fl + 1u);
        free(ctx.files[i]);
        const char *ap = ac;
        mora_list_push_raw(&out, &ap, sizeof(const char *), NULL);
    }
    free(ctx.files);
    return out;
}

/* ==== pty.* pseudo-terminal runtime ==== */
#if !defined(_WIN32)
extern int posix_openpt(int flags);
extern int grantpt(int fd);
extern int unlockpt(int fd);
extern char *ptsname(int fd);
#endif

#define MORA_MAX_PTYS 64
typedef struct {
    int64_t id;
    int master_fd;
    int pid;
    bool exited;
    int64_t exit_code;
} MoraPtySlot;

static MoraRtMutex g_mora_pty_lock = MORA_RT_MUTEX_INIT;
static MoraPtySlot g_mora_ptys[MORA_MAX_PTYS];
static int64_t g_mora_pty_next_id = 1;

static int64_t mora_pty_spawn(const char *cmd, MoraList args, int64_t cols, int64_t rows) {
#if defined(_WIN32)
    (void)cmd; (void)args; (void)cols; (void)rows;
    fprintf(stderr, "error[E0401]: pty.spawn belum didukung di Windows\n");
    exit(1);
#else
    const char *c = cmd ? cmd : "";
    size_t argc = args.buf ? args.buf->len : 0u;
    const char **arg_items = args.buf ? (const char **)args.buf->data : NULL;
    char **c_argv = (char **)malloc((argc + 2u) * sizeof(char *));
    if (!c_argv) { fprintf(stderr, "mora native OOM (pty argv)\n"); exit(1); }
    c_argv[0] = (char *)c;
    for (size_t i = 0u; i < argc; i++) {
        c_argv[i + 1u] = (char *)(arg_items[i] ? arg_items[i] : "");
    }
    c_argv[argc + 1u] = NULL;

    int master = posix_openpt(O_RDWR | O_NOCTTY);
    if (master < 0 || grantpt(master) != 0 || unlockpt(master) != 0) {
        if (master >= 0) close(master);
        free(c_argv);
        fprintf(stderr, "error[E0401]: gagal membuka PTY master untuk '%s'\n", c);
        exit(1);
    }
    char *sname_ptr = ptsname(master);
    if (!sname_ptr) {
        close(master);
        free(c_argv);
        fprintf(stderr, "error[E0401]: ptsname gagal untuk '%s'\n", c);
        exit(1);
    }
    char slave_name[256];
    snprintf(slave_name, sizeof(slave_name), "%s", sname_ptr);

    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = (unsigned short)(cols < 1 ? 80 : (cols > 65535 ? 65535 : cols));
    ws.ws_row = (unsigned short)(rows < 1 ? 24 : (rows > 65535 ? 65535 : rows));
    (void)ioctl(master, TIOCSWINSZ, &ws);

    fflush(stdout);
    fflush(stderr);
    pid_t pid = fork();
    if (pid < 0) {
        close(master);
        free(c_argv);
        fprintf(stderr, "error[E0401]: fork() pty.spawn gagal\n");
        exit(1);
    }
    if (pid == 0) {
        close(master);
        (void)setsid();
        int slave = open(slave_name, O_RDWR);
        if (slave < 0) _exit(127);
        (void)ioctl(slave, TIOCSCTTY, 0);
        (void)ioctl(slave, TIOCSWINSZ, &ws);
        (void)dup2(slave, 0);
        (void)dup2(slave, 1);
        (void)dup2(slave, 2);
        if (slave > 2) close(slave);
        execvp(c, c_argv);
        _exit(127);
    }
    free(c_argv);

    mora_rt_mutex_lock(&g_mora_pty_lock);
    int slot = -1;
    for (int i = 0; i < MORA_MAX_PTYS; i++) {
        if (g_mora_ptys[i].id == 0) { slot = i; break; }
    }
    if (slot < 0) {
        mora_rt_mutex_unlock(&g_mora_pty_lock);
        close(master);
        fprintf(stderr, "error[E0401]: batas PTY aktif terlampaui\n");
        exit(1);
    }
    int64_t id = g_mora_pty_next_id++;
    g_mora_ptys[slot].id = id;
    g_mora_ptys[slot].master_fd = master;
    g_mora_ptys[slot].pid = (int)pid;
    g_mora_ptys[slot].exited = false;
    g_mora_ptys[slot].exit_code = 0;
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    return id;
#endif
}

static MoraPtySlot *mora_pty_find_locked(int64_t id) {
    for (int i = 0; i < MORA_MAX_PTYS; i++) {
        if (g_mora_ptys[i].id == id) return &g_mora_ptys[i];
    }
    return NULL;
}

static int mora_pty_dup_fd(int64_t id) {
#if defined(_WIN32)
    (void)id;
    return -1;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int fd = (s && s->master_fd >= 0) ? dup(s->master_fd) : -1;
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    return fd;
#endif
}

static bool mora_pty_read_raw(int64_t id, int64_t max_bytes, int64_t timeout_ms, MoraBytes *out) {
#if defined(_WIN32)
    (void)id; (void)max_bytes; (void)timeout_ms; (void)out;
    return false;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int fd = s ? s->master_fd : -1;
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    if (fd < 0) return false;
    struct pollfd pfd;
    pfd.fd = fd;
    pfd.events = POLLIN;
    pfd.revents = 0;
    int to = (timeout_ms < 0) ? -1 : (timeout_ms > 2147483647LL ? 2147483647 : (int)timeout_ms);
    int rc = poll(&pfd, 1, to);
    if (rc <= 0 || !(pfd.revents & POLLIN)) return false;
    size_t cap = (max_bytes < 1) ? 1u : ((max_bytes > 1048576) ? 1048576u : (size_t)max_bytes);
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) return false;
    ssize_t n = read(fd, buf, cap);
    if (n <= 0) { free(buf); return false; }
    *out = mora_bytes_from_raw(buf, (size_t)n);
    free(buf);
    return true;
#endif
}

static int64_t mora_pty_write_raw(int64_t id, const uint8_t *data, size_t len) {
#if defined(_WIN32)
    (void)id; (void)data; (void)len;
    return -1;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int fd = s ? s->master_fd : -1;
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    if (fd < 0) { fprintf(stderr, "error[E0401]: PTY handle tidak valid\n"); exit(1); }
    ssize_t n = write(fd, data, len);
    if (n < 0) { fprintf(stderr, "error[E0401]: gagal menulis ke PTY\n"); exit(1); }
    return (int64_t)n;
#endif
}

static int64_t mora_pty_write(int64_t id, MoraBytes data) {
    const uint8_t *p = (data.len > 0u && data.buf && data.buf->data) ? (data.buf->data + data.off) : (const uint8_t *)"";
    return mora_pty_write_raw(id, p, data.len);
}

static int64_t mora_pty_write_str(int64_t id, const char *text) {
    const char *t = text ? text : "";
    return mora_pty_write_raw(id, (const uint8_t *)t, strlen(t));
}

static bool mora_pty_resize(int64_t id, int64_t cols, int64_t rows) {
#if defined(_WIN32)
    (void)id; (void)cols; (void)rows;
    return false;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int fd = s ? s->master_fd : -1;
    int pid = s ? s->pid : -1;
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    if (fd < 0) return false;
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = (unsigned short)(cols < 1 ? 80 : (cols > 65535 ? 65535 : cols));
    ws.ws_row = (unsigned short)(rows < 1 ? 24 : (rows > 65535 ? 65535 : rows));
    int rc = ioctl(fd, TIOCSWINSZ, &ws);
    if (pid > 0) (void)kill(-(pid_t)pid, SIGWINCH);
    return rc == 0;
#endif
}

static int64_t mora_pty_pid(int64_t id) {
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int pid = s ? s->pid : -1;
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    return (int64_t)pid;
}

static bool mora_pty_is_alive(int64_t id) {
#if defined(_WIN32)
    (void)id;
    return false;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    if (!s) { mora_rt_mutex_unlock(&g_mora_pty_lock); return false; }
    if (s->exited) { mora_rt_mutex_unlock(&g_mora_pty_lock); return false; }
    int st = 0;
    pid_t rc = waitpid((pid_t)s->pid, &st, WNOHANG);
    if (rc == (pid_t)s->pid) {
        s->exited = true;
        s->exit_code = WIFEXITED(st) ? (int64_t)WEXITSTATUS(st) : -1;
        mora_rt_mutex_unlock(&g_mora_pty_lock);
        return false;
    }
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    return true;
#endif
}

static int mora_pty_i64_cmp(const void *a, const void *b) {
    int64_t va = *(const int64_t *)a;
    int64_t vb = *(const int64_t *)b;
    return (va > vb) - (va < vb);
}

static MoraList mora_pty_child_pids(int64_t id) {
    MoraList out = mora_list_new(sizeof(int64_t), 0);
#if defined(__linux__)
    int64_t parent_pid = mora_pty_pid(id);
    if (parent_pid <= 0) return out;
    DIR *dp = opendir("/proc");
    if (!dp) return out;
    struct dirent *ent;
    while ((ent = readdir(dp)) != NULL) {
        char *endp = NULL;
        long pval = strtol(ent->d_name, &endp, 10);
        if (!endp || *endp != '\0' || pval <= 0) continue;
        char spath[128];
        snprintf(spath, sizeof(spath), "/proc/%ld/stat", pval);
        FILE *f = fopen(spath, "r");
        if (!f) continue;
        char line[512];
        size_t rn = fread(line, 1u, sizeof(line) - 1u, f);
        fclose(f);
        line[rn] = '\0';
        const char *rp = strrchr(line, ')');
        if (rp) {
            char stc = 0;
            long ppid = 0;
            if (sscanf(rp + 1, " %c %ld", &stc, &ppid) == 2 && ppid == (long)parent_pid) {
                int64_t cpid = (int64_t)pval;
                mora_list_push_raw(&out, &cpid, sizeof(int64_t), NULL);
            }
        }
    }
    closedir(dp);
    if (out.buf && out.buf->len > 1u) {
        qsort(out.buf->data, out.buf->len, sizeof(int64_t), mora_pty_i64_cmp);
    }
#else
    (void)id;
#endif
    return out;
}

static int64_t mora_pty_wait(int64_t id, bool has_timeout, int64_t timeout_ms) {
#if defined(_WIN32)
    (void)id; (void)has_timeout; (void)timeout_ms;
    return -1;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    if (!s) { mora_rt_mutex_unlock(&g_mora_pty_lock); return -1; }
    if (s->exited) { int64_t ec = s->exit_code; mora_rt_mutex_unlock(&g_mora_pty_lock); return ec; }
    int pid = s->pid;
    mora_rt_mutex_unlock(&g_mora_pty_lock);

    int64_t deadline = has_timeout ? (mora_os_now_ms_mono() + (timeout_ms < 0 ? 0 : timeout_ms)) : 0;
    for (;;) {
        int st = 0;
        pid_t rc = waitpid((pid_t)pid, &st, has_timeout ? WNOHANG : 0);
        if (rc == (pid_t)pid) {
            int64_t ec = WIFEXITED(st) ? (int64_t)WEXITSTATUS(st) : -1;
            mora_rt_mutex_lock(&g_mora_pty_lock);
            MoraPtySlot *s2 = mora_pty_find_locked(id);
            if (s2) { s2->exited = true; s2->exit_code = ec; }
            mora_rt_mutex_unlock(&g_mora_pty_lock);
            return ec;
        }
        if (has_timeout && mora_os_now_ms_mono() >= deadline) {
            fprintf(stderr, "error[E0401]: pty.wait timeout\n");
            exit(1);
        }
        if (!has_timeout && rc < 0 && errno != EINTR) return -1;
        usleep(2000);
    }
#endif
}

static void mora_pty_kill(int64_t id) {
#if defined(_WIN32)
    (void)id;
#else
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int pid = s ? s->pid : -1;
    int fd = s ? s->master_fd : -1;
    if (s) { s->master_fd = -1; s->exited = true; s->exit_code = -1; }
    mora_rt_mutex_unlock(&g_mora_pty_lock);
    if (pid > 0) {
        (void)kill(-(pid_t)pid, SIGKILL);
        int st = 0;
        while (waitpid((pid_t)pid, &st, 0) < 0 && errno == EINTR) {}
    }
    if (fd >= 0) close(fd);
#endif
}

static void mora_pty_close(int64_t id) {
    mora_rt_mutex_lock(&g_mora_pty_lock);
    MoraPtySlot *s = mora_pty_find_locked(id);
    int fd = s ? s->master_fd : -1;
    if (s) { s->id = 0; s->master_fd = -1; }
    mora_rt_mutex_unlock(&g_mora_pty_lock);
#if !defined(_WIN32)
    if (fd >= 0) close(fd);
#else
    (void)fd;
#endif
}

static MoraBytes mora_fs_mmap(const char *path) {
    const char *p = path ? path : "";
#if defined(_WIN32)
    return mora_fs_read_bytes(p);
#else
    int fd = open(p, O_RDONLY);
    if (fd < 0) {
        fprintf(stderr, "error[E0401]: gagal membuka '%s' untuk fs.mmap: %s\n", p, strerror(errno));
        exit(1);
    }
    struct stat st;
    if (fstat(fd, &st) != 0) {
        int saved = errno;
        close(fd);
        fprintf(stderr, "error[E0401]: gagal membaca metadata '%s': %s\n", p, strerror(saved));
        exit(1);
    }
    size_t len = (size_t)st.st_size;
    if (len == 0u) {
        close(fd);
        return mora_bytes_from_raw(NULL, 0u);
    }
    void *mapped = mmap(NULL, len, PROT_READ, MAP_PRIVATE, fd, 0);
    if (mapped == MAP_FAILED) {
        close(fd);
        return mora_fs_read_bytes(p);
    }
    MoraBytes out = mora_bytes_from_raw((const uint8_t *)mapped, len);
    munmap(mapped, len);
    close(fd);
    return out;
#endif
}
