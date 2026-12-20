
#include <sqlite3.h>
#include <sys/stat.h>
#if defined(_WIN32)
#include <direct.h>
#endif

#define MORA_DB_MAX_CONNS 32
#define MORA_DB_MAX_TABLES 64
#define MORA_DB_STMT_CACHE_SIZE 64

typedef struct {
    char *path;
    sqlite3 *db;
} MoraDbConnEntry;

typedef struct {
    char *path;
    char *table;
} MoraDbVecTableEntry;

typedef struct {
    sqlite3 *db;
    uint64_t hash;
    char *sql;
    sqlite3_stmt *stmt;
} MoraDbStmtEntry;

/* Connections and prepared statements belong to the calling thread, like one interpreter per thread. A statement
   shared between threads gets reset under another thread's bind/step, and a shared connection mixes their
   transactions. ":memory:" is the exception: its data lives on one connection, so that one is shared (no statement
   cache for it). ponytail: transactions on ":memory:" still interleave across threads. */
typedef struct {
    MoraDbConnEntry conns[MORA_DB_MAX_CONNS];
    size_t conn_count;
    MoraDbStmtEntry stmt_cache[MORA_DB_STMT_CACHE_SIZE];
    size_t stmt_evict_idx;
} MoraDbThread;

static _Thread_local MoraDbThread *g_mora_db_tl = NULL;
static MoraDbThread *mora_db_thread(void);
#define g_mora_db_conns (mora_db_thread()->conns)
#define g_mora_db_conn_count (mora_db_thread()->conn_count)
#define g_mora_db_stmt_cache (mora_db_thread()->stmt_cache)
#define g_mora_db_stmt_evict_idx (mora_db_thread()->stmt_evict_idx)

/* Process-wide: the shared ":memory:" connection and the vector-table cache (a DROP must reach every thread). */
static MoraRtMutex g_mora_db_mem_lock = MORA_RT_MUTEX_INIT;
static sqlite3 *g_mora_db_mem = NULL;
static MoraRtMutex g_mora_db_vec_lock = MORA_RT_MUTEX_INIT;
static MoraDbVecTableEntry g_mora_db_vec_tables[MORA_DB_MAX_TABLES];
static size_t g_mora_db_vec_table_count = 0;

static uint64_t mora_db_sql_hash(const char *s) {
    uint64_t h = 14695981039346656037ULL;
    if (!s) return h;
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        h ^= (uint64_t)(*p);
        h *= 1099511628211ULL;
    }
    return h;
}

static void mora_db_stmt_cache_invalidate_in(MoraDbThread *t, sqlite3 *db) {
    for (size_t i = 0; i < MORA_DB_STMT_CACHE_SIZE; i++) {
        MoraDbStmtEntry *e = &t->stmt_cache[i];
        if (e->stmt && (!db || e->db == db)) {
            sqlite3_finalize(e->stmt);
            free(e->sql);
            e->db = NULL;
            e->hash = 0;
            e->sql = NULL;
            e->stmt = NULL;
        }
    }
}

static void mora_db_stmt_cache_invalidate(sqlite3 *db) {
    mora_db_stmt_cache_invalidate_in(mora_db_thread(), db);
}

static void mora_db_thread_destroy(MoraDbThread *t) {
    mora_db_stmt_cache_invalidate_in(t, NULL);
    for (size_t i = 0; i < t->conn_count; i++) {
        if (t->conns[i].db) sqlite3_close(t->conns[i].db);
        free(t->conns[i].path);
    }
    free(t);
}

/* A thread that ends closes its own connections: the key destructor (POSIX) or the fiber-local callback (Windows). */
#if defined(_WIN32)
static DWORD g_mora_db_fls = FLS_OUT_OF_INDEXES;
static INIT_ONCE g_mora_db_once = INIT_ONCE_STATIC_INIT;

static VOID NTAPI mora_db_fls_free(PVOID p) {
    if (p) mora_db_thread_destroy((MoraDbThread *)p);
}

static BOOL CALLBACK mora_db_fls_init(PINIT_ONCE once, PVOID param, PVOID *ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    g_mora_db_fls = FlsAlloc(mora_db_fls_free);
    return TRUE;
}
#else
static pthread_key_t g_mora_db_key;
static pthread_once_t g_mora_db_once = PTHREAD_ONCE_INIT;

static void mora_db_key_free(void *p) {
    if (p) mora_db_thread_destroy((MoraDbThread *)p);
}

static void mora_db_key_init(void) {
    pthread_key_create(&g_mora_db_key, mora_db_key_free);
}
#endif

static MoraDbThread *mora_db_thread(void) {
    if (g_mora_db_tl) return g_mora_db_tl;
    MoraDbThread *t = (MoraDbThread *)calloc(1, sizeof(*t));
    if (!t) { fprintf(stderr, "mora native OOM (db thread)\n"); exit(1); }
#if defined(_WIN32)
    InitOnceExecuteOnce(&g_mora_db_once, mora_db_fls_init, NULL, NULL);
    if (g_mora_db_fls != FLS_OUT_OF_INDEXES) FlsSetValue(g_mora_db_fls, t);
#else
    pthread_once(&g_mora_db_once, mora_db_key_init);
    pthread_setspecific(g_mora_db_key, t);
#endif
    g_mora_db_tl = t;
    return t;
}

static void mora_db_free(void) {
    MoraDbThread *t = g_mora_db_tl;
    g_mora_db_tl = NULL;
    if (t) {
#if defined(_WIN32)
        if (g_mora_db_fls != FLS_OUT_OF_INDEXES) FlsSetValue(g_mora_db_fls, NULL);
#else
        pthread_setspecific(g_mora_db_key, NULL);
#endif
        mora_db_thread_destroy(t);
    }
    if (g_mora_db_mem) {
        sqlite3_close(g_mora_db_mem);
        g_mora_db_mem = NULL;
    }
    for (size_t i = 0; i < g_mora_db_vec_table_count; i++) {
        free(g_mora_db_vec_tables[i].path);
        free(g_mora_db_vec_tables[i].table);
        g_mora_db_vec_tables[i].path = NULL;
        g_mora_db_vec_tables[i].table = NULL;
    }
    g_mora_db_vec_table_count = 0;
}

static char *mora_db_strdup(const char *s) {
    size_t n = s ? strlen(s) : 0;
    char *out = (char *)malloc(n + 1u);
    if (!out) { fprintf(stderr, "mora native OOM (db strdup)\n"); exit(1); }
    if (n > 0) memcpy(out, s, n);
    out[n] = '\0';
    return out;
}

static sqlite3_stmt *mora_db_prepare_cached(sqlite3 *db, const char *sql, bool *out_cached) {
    const char *s = sql ? sql : "";
    const char *fname = sqlite3_db_filename(db, "main");
    if (!fname || !*fname) {
        /* In-memory database: its connection is shared by every thread, so no per-thread cache applies. */
        sqlite3_stmt *once = NULL;
        bool ok = sqlite3_prepare_v2(db, s, -1, &once, NULL) == SQLITE_OK;
        if (out_cached) *out_cached = false;
        return ok ? once : NULL;
    }
    uint64_t h = mora_db_sql_hash(s);
    size_t empty_slot = MORA_DB_STMT_CACHE_SIZE;
    for (size_t i = 0; i < MORA_DB_STMT_CACHE_SIZE; i++) {
        if (g_mora_db_stmt_cache[i].stmt == NULL) {
            if (empty_slot == MORA_DB_STMT_CACHE_SIZE) empty_slot = i;
        } else if (g_mora_db_stmt_cache[i].db == db &&
                   g_mora_db_stmt_cache[i].hash == h &&
                   strcmp(g_mora_db_stmt_cache[i].sql, s) == 0) {
            sqlite3_stmt *st = g_mora_db_stmt_cache[i].stmt;
            sqlite3_reset(st);
            sqlite3_clear_bindings(st);
            if (out_cached) *out_cached = true;
            return st;
        }
    }
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, s, -1, &stmt, NULL) != SQLITE_OK) {
        if (out_cached) *out_cached = false;
        return NULL;
    }
    size_t slot = empty_slot;
    if (slot == MORA_DB_STMT_CACHE_SIZE) {
        slot = g_mora_db_stmt_evict_idx;
        g_mora_db_stmt_evict_idx = (g_mora_db_stmt_evict_idx + 1u) % MORA_DB_STMT_CACHE_SIZE;
        if (g_mora_db_stmt_cache[slot].stmt) {
            sqlite3_finalize(g_mora_db_stmt_cache[slot].stmt);
            free(g_mora_db_stmt_cache[slot].sql);
        }
    }
    g_mora_db_stmt_cache[slot].db = db;
    g_mora_db_stmt_cache[slot].hash = h;
    g_mora_db_stmt_cache[slot].sql = mora_db_strdup(s);
    g_mora_db_stmt_cache[slot].stmt = stmt;
    if (out_cached) *out_cached = true;
    return stmt;
}

static void mora_db_stmt_release(sqlite3_stmt *stmt, bool cached) {
    if (!stmt) return;
    if (cached) {
        sqlite3_reset(stmt);
        sqlite3_clear_bindings(stmt);
    } else {
        sqlite3_finalize(stmt);
    }
}

static void mora_db_ensure_parent_dir(const char *path) {
    if (!path || strcmp(path, ":memory:") == 0) return;
    const char *slash = NULL;
    for (const char *s = path; *s; s++) {
        if (*s == '/' || *s == '\\') slash = s;
    }
    if (!slash || slash == path) return;
    size_t dir_len = (size_t)(slash - path);
    if (dir_len == 2u && path[1] == ':') return;
    char *dir = (char *)malloc(dir_len + 1u);
    if (!dir) { fprintf(stderr, "mora native OOM (db dir)\n"); exit(1); }
    memcpy(dir, path, dir_len);
    dir[dir_len] = '\0';
    for (char *p = dir + 1; *p; p++) {
        if (*p == '/' || *p == '\\') {
            if ((size_t)(p - dir) == 2u && dir[1] == ':') continue;
            char saved = *p;
            *p = '\0';
#if defined(_WIN32)
            _mkdir(dir);
#else
            mkdir(dir, 0755);
#endif
            *p = saved;
        }
    }
#if defined(_WIN32)
    _mkdir(dir);
#else
    mkdir(dir, 0755);
#endif
    free(dir);
}

static sqlite3 *mora_db_open(const char *p) {
    mora_db_ensure_parent_dir(p);
    sqlite3 *db = NULL;
    if (sqlite3_open(p, &db) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal membuka SQLite '%s': %s\n",
                p, db ? sqlite3_errmsg(db) : "OOM");
        if (db) sqlite3_close(db);
        exit(1);
    }
    char *errmsg = NULL;
    if (sqlite3_exec(
            db,
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
            NULL,
            NULL,
            &errmsg
        ) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal inisialisasi PRAGMA SQLite: %s\n", errmsg ? errmsg : "");
        if (errmsg) sqlite3_free(errmsg);
        sqlite3_close(db);
        exit(1);
    }
    return db;
}

static sqlite3 *mora_db_connection(const char *path) {
    const char *p = path ? path : ":memory:";
    if (strcmp(p, ":memory:") == 0) {
        mora_rt_mutex_lock(&g_mora_db_mem_lock);
        if (!g_mora_db_mem) g_mora_db_mem = mora_db_open(p);
        sqlite3 *mem = g_mora_db_mem;
        mora_rt_mutex_unlock(&g_mora_db_mem_lock);
        return mem;
    }
    for (size_t i = 0; i < g_mora_db_conn_count; i++) {
        if (strcmp(g_mora_db_conns[i].path, p) == 0) {
            return g_mora_db_conns[i].db;
        }
    }
    sqlite3 *db = mora_db_open(p);
    if (g_mora_db_conn_count < MORA_DB_MAX_CONNS) {
        g_mora_db_conns[g_mora_db_conn_count].path = mora_db_strdup(p);
        g_mora_db_conns[g_mora_db_conn_count].db = db;
        g_mora_db_conn_count++;
    }
    return db;
}

static void mora_db_validate_table(const char *table) {
    if (!table || !((table[0] >= 'a' && table[0] <= 'z') || (table[0] >= 'A' && table[0] <= 'Z') || table[0] == '_')) {
        fprintf(stderr, "error[E0401]: nama tabel '%s' tidak valid\n", table ? table : "");
        exit(1);
    }
    for (const char *p = table + 1; *p; p++) {
        char c = *p;
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_')) {
            fprintf(stderr, "error[E0401]: nama tabel '%s' tidak valid\n", table);
            exit(1);
        }
    }
}

static void mora_db_invalidate_vec_cache(const char *path) {
    const char *p = path ? path : ":memory:";
    size_t w = 0;
    mora_rt_mutex_lock(&g_mora_db_vec_lock);
    for (size_t i = 0; i < g_mora_db_vec_table_count; i++) {
        if (strcmp(g_mora_db_vec_tables[i].path, p) == 0) {
            free(g_mora_db_vec_tables[i].path);
            free(g_mora_db_vec_tables[i].table);
        } else {
            g_mora_db_vec_tables[w++] = g_mora_db_vec_tables[i];
        }
    }
    g_mora_db_vec_table_count = w;
    mora_rt_mutex_unlock(&g_mora_db_vec_lock);
}

static bool mora_db_vec_cache_find_locked(const char *p, const char *table) {
    for (size_t i = 0; i < g_mora_db_vec_table_count; i++) {
        if (strcmp(g_mora_db_vec_tables[i].path, p) == 0 &&
            strcmp(g_mora_db_vec_tables[i].table, table) == 0) {
            return true;
        }
    }
    return false;
}

static bool mora_db_vec_cache_has(const char *path, const char *table) {
    const char *p = path ? path : ":memory:";
    mora_rt_mutex_lock(&g_mora_db_vec_lock);
    bool found = mora_db_vec_cache_find_locked(p, table);
    mora_rt_mutex_unlock(&g_mora_db_vec_lock);
    return found;
}

static void mora_db_vec_cache_add(const char *path, const char *table) {
    const char *p = path ? path : ":memory:";
    mora_rt_mutex_lock(&g_mora_db_vec_lock);
    if (!mora_db_vec_cache_find_locked(p, table) && g_mora_db_vec_table_count < MORA_DB_MAX_TABLES) {
        g_mora_db_vec_tables[g_mora_db_vec_table_count].path = mora_db_strdup(p);
        g_mora_db_vec_tables[g_mora_db_vec_table_count].table = mora_db_strdup(table);
        g_mora_db_vec_table_count++;
    }
    mora_rt_mutex_unlock(&g_mora_db_vec_lock);
}

static bool mora_db_vec_table_exists(sqlite3 *db, const char *path, const char *table) {
    if (mora_db_vec_cache_has(path, table)) return true;
    sqlite3_stmt *stmt = NULL;
    const char *sql = "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = ?1";
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal memeriksa tabel '%s': %s\n", table, sqlite3_errmsg(db));
        exit(1);
    }
    sqlite3_bind_text(stmt, 1, table, -1, SQLITE_TRANSIENT);
    int rc = sqlite3_step(stmt);
    int64_t cnt = (rc == SQLITE_ROW) ? (int64_t)sqlite3_column_int64(stmt, 0) : 0;
    sqlite3_finalize(stmt);
    if (cnt > 0) {
        mora_db_vec_cache_add(path, table);
        return true;
    }
    return false;
}

static void mora_db_ensure_vec_table(sqlite3 *db, const char *path, const char *table) {
    if (mora_db_vec_cache_has(path, table)) return;
    char ddl[512];
    snprintf(
        ddl,
        sizeof(ddl),
        "CREATE TABLE IF NOT EXISTS \"%s\" (key TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL, updated_at INTEGER NOT NULL)",
        table
    );
    char *errmsg = NULL;
    if (sqlite3_exec(db, ddl, NULL, NULL, &errmsg) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal membuat tabel vektor '%s': %s\n", table, errmsg ? errmsg : "");
        if (errmsg) sqlite3_free(errmsg);
        exit(1);
    }
    mora_db_vec_cache_add(path, table);
}

static bool mora_db_sql_has_drop(const char *sql) {
    if (!sql) return false;
    for (const char *p = sql; p[0] && p[1] && p[2] && p[3]; p++) {
        if ((p[0] == 'd' || p[0] == 'D') &&
            (p[1] == 'r' || p[1] == 'R') &&
            (p[2] == 'o' || p[2] == 'O') &&
            (p[3] == 'p' || p[3] == 'P')) {
            return true;
        }
    }
    return false;
}

static int64_t mora_db_exec(const char *path, const char *sql) {
    bool is_drop = mora_db_sql_has_drop(sql);
    if (is_drop) mora_db_invalidate_vec_cache(path);
    sqlite3 *db = mora_db_connection(path);
    if (is_drop) mora_db_stmt_cache_invalidate(db);
    char *errmsg = NULL;
    if (sqlite3_exec(db, sql ? sql : "", NULL, NULL, &errmsg) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal mengeksekusi SQL: %s\n", errmsg ? errmsg : "");
        if (errmsg) sqlite3_free(errmsg);
        exit(1);
    }
    return (int64_t)sqlite3_changes(db);
}

/* Non-aborting exec: returns NULL on success, else an arena-copied error message. */
static const char *mora_db_err_msg(const char *prefix, const char *msg) {
    size_t lp = strlen(prefix), lm = strlen(msg ? msg : "");
    char *out = (char *)mora_arena_alloc(&g_mora_sys_arena, lp + lm + 1u);
    memcpy(out, prefix, lp);
    memcpy(out + lp, msg ? msg : "", lm + 1u);
    return out;
}

static const char *mora_db_try_exec(const char *path, const char *sql, int64_t *changes) {
    if (mora_db_sql_has_drop(sql)) mora_db_invalidate_vec_cache(path);
    sqlite3 *db = mora_db_connection(path);
    if (mora_db_sql_has_drop(sql)) mora_db_stmt_cache_invalidate(db);
    char *errmsg = NULL;
    if (sqlite3_exec(db, sql ? sql : "", NULL, NULL, &errmsg) != SQLITE_OK) {
        const char *e = mora_db_err_msg("gagal mengeksekusi SQL: ", errmsg);
        if (errmsg) sqlite3_free(errmsg);
        return e;
    }
    *changes = (int64_t)sqlite3_changes(db);
    return NULL;
}

static void mora_db_bind_str_list(sqlite3_stmt *stmt, MoraList params) {
    size_t n = params.buf ? params.buf->len : 0u;
    const char **arr = params.buf ? (const char **)params.buf->data : NULL;
    for (size_t i = 0; i < n; i++) {
        const char *val = arr[i] ? arr[i] : "";
        sqlite3_bind_text(stmt, (int)(i + 1u), val, -1, SQLITE_TRANSIENT);
    }
}

static int64_t mora_db_exec_params(const char *path, const char *sql, MoraList params) {
    bool is_drop = mora_db_sql_has_drop(sql);
    if (is_drop) mora_db_invalidate_vec_cache(path);
    sqlite3 *db = mora_db_connection(path);
    if (is_drop) mora_db_stmt_cache_invalidate(db);
    bool stmt_cached = false;
    sqlite3_stmt *stmt = mora_db_prepare_cached(db, sql ? sql : "", &stmt_cached);
    if (!stmt) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan SQL berparameter: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    mora_db_bind_str_list(stmt, params);
    int rc = sqlite3_step(stmt);
    if (rc != SQLITE_DONE && rc != SQLITE_ROW) {
        fprintf(stderr, "error[E0401]: gagal mengeksekusi SQL berparameter: %s\n", sqlite3_errmsg(db));
        mora_db_stmt_release(stmt, stmt_cached);
        exit(1);
    }
    mora_db_stmt_release(stmt, stmt_cached);
    return (int64_t)sqlite3_changes(db);
}

static const char *mora_db_try_exec_params(const char *path, const char *sql, MoraList params, int64_t *changes) {
    if (mora_db_sql_has_drop(sql)) mora_db_invalidate_vec_cache(path);
    sqlite3 *db = mora_db_connection(path);
    if (mora_db_sql_has_drop(sql)) mora_db_stmt_cache_invalidate(db);
    bool stmt_cached = false;
    sqlite3_stmt *stmt = mora_db_prepare_cached(db, sql ? sql : "", &stmt_cached);
    if (!stmt) return mora_db_err_msg("gagal mengeksekusi SQL berparameter: ", sqlite3_errmsg(db));
    mora_db_bind_str_list(stmt, params);
    int rc = sqlite3_step(stmt);
    const char *e = NULL;
    if (rc != SQLITE_DONE && rc != SQLITE_ROW) e = mora_db_err_msg("gagal mengeksekusi SQL berparameter: ", sqlite3_errmsg(db));
    mora_db_stmt_release(stmt, stmt_cached);
    if (!e) *changes = (int64_t)sqlite3_changes(db);
    return e;
}

static void mora_db_put_vec(const char *path, const char *table, const char *key, MoraTensor vec) {
    mora_db_validate_table(table);
    if (vec.rank != 1 || vec.len == 0) {
        fprintf(stderr, "error[E0401]: db.put_vec mengharapkan vektor 1D non-kosong\n");
        exit(1);
    }
    sqlite3 *db = mora_db_connection(path);
    mora_db_ensure_vec_table(db, path, table);
    char sql[256];
    snprintf(sql, sizeof(sql), "INSERT OR REPLACE INTO \"%s\" (key, dim, vec, updated_at) VALUES (?1, ?2, ?3, ?4)", table);
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan put_vec: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    sqlite3_bind_text(stmt, 1, key ? key : "", -1, SQLITE_TRANSIENT);
    sqlite3_bind_int64(stmt, 2, vec.dims[0]);
    sqlite3_bind_blob(stmt, 3, vec.data, (int)(vec.len * sizeof(float)), SQLITE_TRANSIENT);
    sqlite3_bind_int64(stmt, 4, (int64_t)time(NULL));
    int rc = sqlite3_step(stmt);
    if (rc != SQLITE_DONE) {
        fprintf(stderr, "error[E0401]: gagal menyimpan vektor '%s': %s\n", key ? key : "", sqlite3_errmsg(db));
        sqlite3_finalize(stmt);
        exit(1);
    }
    sqlite3_finalize(stmt);
}

static MoraTensor mora_db_get_vec(MoraArena *a, const char *path, const char *table, const char *key) {
    mora_db_validate_table(table);
    sqlite3 *db = mora_db_connection(path);
    if (!mora_db_vec_table_exists(db, path, table)) {
        fprintf(stderr, "error[E0401]: tabel vektor '%s' tidak ditemukan\n", table);
        exit(1);
    }
    char sql[256];
    snprintf(sql, sizeof(sql), "SELECT dim, vec FROM \"%s\" WHERE key = ?1", table);
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan get_vec: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    sqlite3_bind_text(stmt, 1, key ? key : "", -1, SQLITE_TRANSIENT);
    if (sqlite3_step(stmt) != SQLITE_ROW) {
        sqlite3_finalize(stmt);
        fprintf(stderr, "error[E0401]: key vektor '%s' tidak ditemukan\n", key ? key : "");
        exit(1);
    }
    int64_t dim_i64 = (int64_t)sqlite3_column_int64(stmt, 0);
    int nbytes = sqlite3_column_bytes(stmt, 1);
    const void *blob = sqlite3_column_blob(stmt, 1);
    if (dim_i64 <= 0 || nbytes != (int)(dim_i64 * 4)) {
        sqlite3_finalize(stmt);
        fprintf(stderr, "error[E0401]: BLOB vektor rusak pada '%s.%s'\n", table, key ? key : "");
        exit(1);
    }
    int64_t dims[1] = { dim_i64 };
    MoraTensor out = mora_tensor_alloc(a, 1u, dims);
    if (nbytes > 0 && blob) memcpy(out.data, blob, (size_t)nbytes);
    sqlite3_finalize(stmt);
    return out;
}

static MoraList mora_db_vec_keys(MoraArena *a, const char *path, const char *table) {
    mora_db_validate_table(table);
    sqlite3 *db = mora_db_connection(path);
    if (!mora_db_vec_table_exists(db, path, table)) {
        return mora_list_new(sizeof(const char *), 0u);
    }
    char sql[256];
    snprintf(sql, sizeof(sql), "SELECT key FROM \"%s\" ORDER BY key ASC", table);
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan vec_keys: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    MoraList out = mora_list_new(sizeof(const char *), 0u);
    while (sqlite3_step(stmt) == SQLITE_ROW) {
        const unsigned char *txt = sqlite3_column_text(stmt, 0);
        int len = sqlite3_column_bytes(stmt, 0);
        char *copy = (char *)mora_arena_alloc(a, (size_t)len + 1u);
        if (len > 0 && txt) memcpy(copy, txt, (size_t)len);
        copy[len] = '\0';
        const char *cptr = copy;
        mora_list_push_raw(&out, &cptr, sizeof(const char *), NULL);
    }
    sqlite3_finalize(stmt);
    return out;
}

static MoraTensor mora_db_load_vecs(MoraArena *a, const char *path, const char *table) {
    mora_db_validate_table(table);
    sqlite3 *db = mora_db_connection(path);
    if (!mora_db_vec_table_exists(db, path, table)) {
        fprintf(stderr, "error[E0401]: tabel vektor '%s' tidak ditemukan\n", table);
        exit(1);
    }
    char sql[256];
    snprintf(sql, sizeof(sql), "SELECT dim, vec FROM \"%s\" ORDER BY key ASC", table);
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan load_vecs: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    int64_t expected_dim = -1;
    size_t row_count = 0;
    size_t float_cap = 0;
    size_t float_len = 0;
    float *flat = NULL;
    while (sqlite3_step(stmt) == SQLITE_ROW) {
        int64_t dim_i64 = (int64_t)sqlite3_column_int64(stmt, 0);
        int nbytes = sqlite3_column_bytes(stmt, 1);
        const void *blob = sqlite3_column_blob(stmt, 1);
        if (dim_i64 <= 0 || nbytes != (int)(dim_i64 * 4)) {
            free(flat);
            sqlite3_finalize(stmt);
            fprintf(stderr, "error[E0401]: BLOB vektor rusak di tabel '%s'\n", table);
            exit(1);
        }
        if (expected_dim < 0) expected_dim = dim_i64;
        else if (expected_dim != dim_i64) {
            free(flat);
            sqlite3_finalize(stmt);
            fprintf(stderr, "error[E0401]: dimensi vektor tidak seragam di tabel '%s'\n", table);
            exit(1);
        }
        size_t dim = (size_t)dim_i64;
        if (float_len + dim > float_cap) {
            size_t nc = float_cap == 0 ? (dim * 16u) : (float_cap * 2u);
            while (nc < float_len + dim) nc *= 2u;
            float *nf = (float *)realloc(flat, nc * sizeof(float));
            if (!nf) { free(flat); sqlite3_finalize(stmt); fprintf(stderr, "mora native OOM (load_vecs)\n"); exit(1); }
            flat = nf;
            float_cap = nc;
        }
        if (nbytes > 0 && blob) memcpy(flat + float_len, blob, (size_t)nbytes);
        float_len += dim;
        row_count++;
    }
    sqlite3_finalize(stmt);
    if (expected_dim < 0) {
        free(flat);
        fprintf(stderr, "error[E0401]: tabel vektor '%s' kosong\n", table);
        exit(1);
    }
    int64_t dims[2] = { (int64_t)row_count, expected_dim };
    MoraTensor out = mora_tensor_alloc(a, 2u, dims);
    if (float_len > 0) memcpy(out.data, flat, float_len * sizeof(float));
    free(flat);
    return out;
}

static MoraTensor mora_db_load_vecs_by_keys(MoraArena *a, const char *path, const char *table, MoraList keys) {
    mora_db_validate_table(table);
    size_t n = keys.buf ? keys.buf->len : 0u;
    if (n == 0) {
        fprintf(stderr, "error[E0401]: argumen keys 'db.load_vecs_by_keys' tidak boleh kosong\n");
        exit(1);
    }
    sqlite3 *db = mora_db_connection(path);
    if (!mora_db_vec_table_exists(db, path, table)) {
        fprintf(stderr, "error[E0401]: tabel vektor '%s' tidak ditemukan\n", table);
        exit(1);
    }
    const char **karr = (const char **)keys.buf->data;
    char sql[256];
    snprintf(sql, sizeof(sql), "SELECT dim, vec FROM \"%s\" WHERE key = ?1", table);
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan load_vecs_by_keys: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    int64_t expected_dim = -1;
    float *flat = NULL;
    for (size_t i = 0; i < n; i++) {
        const char *k = karr[i] ? karr[i] : "";
        sqlite3_reset(stmt);
        sqlite3_clear_bindings(stmt);
        sqlite3_bind_text(stmt, 1, k, -1, SQLITE_TRANSIENT);
        if (sqlite3_step(stmt) != SQLITE_ROW) {
            free(flat);
            sqlite3_finalize(stmt);
            fprintf(stderr, "error[E0401]: vektor key '%s' tidak ditemukan di tabel '%s'\n", k, table);
            exit(1);
        }
        int64_t dim_i64 = (int64_t)sqlite3_column_int64(stmt, 0);
        int nbytes = sqlite3_column_bytes(stmt, 1);
        const void *blob = sqlite3_column_blob(stmt, 1);
        if (dim_i64 <= 0 || nbytes != (int)(dim_i64 * 4)) {
            free(flat);
            sqlite3_finalize(stmt);
            fprintf(stderr, "error[E0401]: BLOB vektor rusak untuk '%s.%s'\n", table, k);
            exit(1);
        }
        if (expected_dim < 0) {
            expected_dim = dim_i64;
            flat = (float *)malloc(n * (size_t)expected_dim * sizeof(float));
            if (!flat) { sqlite3_finalize(stmt); fprintf(stderr, "mora native OOM (load_vecs_by_keys)\n"); exit(1); }
        } else if (expected_dim != dim_i64) {
            free(flat);
            sqlite3_finalize(stmt);
            fprintf(stderr, "error[E0401]: dimensi vektor tidak seragam di tabel '%s'\n", table);
            exit(1);
        }
        if (nbytes > 0 && blob) {
            memcpy(flat + i * (size_t)expected_dim, blob, (size_t)nbytes);
        }
    }
    sqlite3_finalize(stmt);
    int64_t dims[2] = { (int64_t)n, expected_dim };
    MoraTensor out = mora_tensor_alloc(a, 2u, dims);
    if (flat) {
        memcpy(out.data, flat, n * (size_t)expected_dim * sizeof(float));
        free(flat);
    }
    return out;
}

static bool mora_db_delete_vec(const char *path, const char *table, const char *key) {
    mora_db_validate_table(table);
    sqlite3 *db = mora_db_connection(path);
    if (!mora_db_vec_table_exists(db, path, table)) {
        return false;
    }
    char sql[256];
    snprintf(sql, sizeof(sql), "DELETE FROM \"%s\" WHERE key = ?1", table);
    sqlite3_stmt *stmt = NULL;
    if (sqlite3_prepare_v2(db, sql, -1, &stmt, NULL) != SQLITE_OK) {
        fprintf(stderr, "error[E0401]: gagal menyiapkan delete_vec: %s\n", sqlite3_errmsg(db));
        exit(1);
    }
    sqlite3_bind_text(stmt, 1, key ? key : "", -1, SQLITE_TRANSIENT);
    if (sqlite3_step(stmt) != SQLITE_DONE) {
        sqlite3_finalize(stmt);
        fprintf(stderr, "error[E0401]: gagal menghapus vektor '%s': %s\n", key ? key : "", sqlite3_errmsg(db));
        exit(1);
    }
    sqlite3_finalize(stmt);
    return sqlite3_changes(db) > 0;
}

static const char *mora_db_col_str(MoraArena *a, sqlite3_stmt *stmt, int col) {
    int ctype = sqlite3_column_type(stmt, col);
    if (ctype == SQLITE_NULL) return "";
    if (ctype == SQLITE_BLOB) {
        fprintf(stderr, "error[E0401]: kolom bertipe BLOB tidak dapat dibaca sebagai str\n");
        exit(1);
    }
    const unsigned char *txt = sqlite3_column_text(stmt, col);
    int len = sqlite3_column_bytes(stmt, col);
    char *copy = (char *)mora_arena_alloc(a, (size_t)len + 1u);
    if (len > 0 && txt) memcpy(copy, txt, (size_t)len);
    copy[len] = '\0';
    return copy;
}

static int64_t mora_db_col_i64(sqlite3_stmt *stmt, int col) {
    int ctype = sqlite3_column_type(stmt, col);
    if (ctype == SQLITE_INTEGER || ctype == SQLITE_FLOAT) {
        return (int64_t)sqlite3_column_int64(stmt, col);
    }
    if (ctype == SQLITE_TEXT) {
        const char *s = (const char *)sqlite3_column_text(stmt, col);
        char *end = NULL;
        long long v = strtoll(s ? s : "", &end, 10);
        if (end != s) return (int64_t)v;
    }
    fprintf(stderr, "error[E0401]: kolom bukan i64 valid\n");
    exit(1);
}

static float mora_db_col_f32(sqlite3_stmt *stmt, int col) {
    int ctype = sqlite3_column_type(stmt, col);
    if (ctype == SQLITE_FLOAT || ctype == SQLITE_INTEGER) {
        return (float)sqlite3_column_double(stmt, col);
    }
    if (ctype == SQLITE_TEXT) {
        const char *s = (const char *)sqlite3_column_text(stmt, col);
        char *end = NULL;
        double v = strtod(s ? s : "", &end);
        if (end != s) return (float)v;
    }
    fprintf(stderr, "error[E0401]: kolom bukan f32 valid\n");
    exit(1);
}

static bool mora_db_col_bool(sqlite3_stmt *stmt, int col) {
    int ctype = sqlite3_column_type(stmt, col);
    if (ctype == SQLITE_INTEGER) {
        return sqlite3_column_int64(stmt, col) != 0;
    }
    if (ctype == SQLITE_TEXT) {
        const char *s = (const char *)sqlite3_column_text(stmt, col);
        if (s && (strcmp(s, "true") == 0 || strcmp(s, "1") == 0)) return true;
        if (s && (strcmp(s, "false") == 0 || strcmp(s, "0") == 0)) return false;
    }
    fprintf(stderr, "error[E0401]: kolom bukan bool valid\n");
    exit(1);
}
