#if defined(_WIN32)
#include <process.h>
#else
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <strings.h>
#include <unistd.h>
#endif

typedef struct MoraTask {
    void *result_ptr;
    void (*entry)(struct MoraTask *);
    bool started;
    bool joined;
#if defined(_WIN32)
    CRITICAL_SECTION join_cs;
    HANDLE handle;
#else
    pthread_mutex_t join_mu;
    pthread_t thread;
#endif
    struct MoraTask *alloc_next;
#ifdef MORA_SCOPED_EXPORTS
    MoraReqScope *scope;
#endif
} MoraTask;

typedef struct MoraMutex {
    size_t elem_size;
    uint8_t *val;
#if defined(_WIN32)
    CRITICAL_SECTION cs;
#else
    pthread_mutex_t mu;
#endif
    struct MoraMutex *alloc_next;
} MoraMutex;

typedef struct MoraSelectNotifier {
    bool signaled;
#if defined(_WIN32)
    CRITICAL_SECTION cs;
    CONDITION_VARIABLE cv;
#else
    pthread_mutex_t mu;
    pthread_cond_t cv;
    bool has_pipe;
    int wake_pipe[2];
#endif
} MoraSelectNotifier;

typedef struct MoraSelectWaiterNode {
    MoraSelectNotifier *notifier;
    struct MoraSelectWaiterNode *next;
} MoraSelectWaiterNode;

typedef struct MoraChan {
    uint8_t *buf;
    size_t elem_size;
    size_t cap;
    size_t max_cap;
    size_t head;
    size_t len;
    bool closed;
#if defined(_WIN32)
    CRITICAL_SECTION cs;
    CONDITION_VARIABLE not_empty;
    CONDITION_VARIABLE not_full;
#else
    pthread_mutex_t mu;
    pthread_cond_t not_empty;
    pthread_cond_t not_full;
#endif
    MoraSelectWaiterNode *waiters;
    struct MoraChan *alloc_next;
} MoraChan;

typedef enum {
    MORA_SEL_CHAN_RECV = 0,
    MORA_SEL_UNIX_ACCEPT = 1,
    MORA_SEL_UNIX_READ_LINE = 2,
    MORA_SEL_TIMEOUT = 3,
    MORA_SEL_DEFAULT = 4,
    MORA_SEL_CHILD_READ_STDOUT = 5,
    MORA_SEL_CHILD_READ_STDERR = 6,
    MORA_SEL_TCP_ACCEPT = 7,
    MORA_SEL_TCP_READ_LINE = 8,
    MORA_SEL_WS_ACCEPT = 9,
    MORA_SEL_WS_RECV = 10
} MoraSelectKind;

typedef struct {
    MoraSelectKind kind;
    void *handle;
    int64_t timeout_ms;
    uint8_t *tag_out;
    void *val_out;
} MoraSelectCase;

static MoraRtMutex g_mora_conc_alloc_lock = MORA_RT_MUTEX_INIT;
static MoraTask *g_mora_all_tasks = NULL;
static MoraChan *g_mora_all_chans = NULL;
static MoraMutex *g_mora_all_mutexes = NULL;
static MoraRtMutex g_mora_select_rr_lock = MORA_RT_MUTEX_INIT;
static size_t g_mora_select_rr = 0;

#if !defined(_WIN32)
static void mora_conc_timespec_after_ms(struct timespec *out, int64_t ms) {
    clock_gettime(CLOCK_REALTIME, out);
    if (ms <= 0) return;
    int64_t ns = (int64_t)out->tv_nsec + (ms % 1000LL) * 1000000LL;
    out->tv_sec += (time_t)(ms / 1000LL) + (time_t)(ns / 1000000000LL);
    out->tv_nsec = (long)(ns % 1000000000LL);
}
#endif

/* -------- Tasks (OS threads) -------- */

#if defined(_WIN32)
static unsigned __stdcall mora_win_task_trampoline(void *arg) {
    MoraTask *t = (MoraTask *)arg;
#ifdef MORA_SCOPED_EXPORTS
    g_mora_req_scope = t->scope;
#endif
    t->entry(t);
#ifdef MORA_SCOPED_EXPORTS
    g_mora_req_scope = NULL;
    mora_export_scope_release(t->scope);
#endif
    mora_spawn_active_dec();
    return 0u;
}
#else
static void *mora_posix_task_trampoline(void *arg) {
    MoraTask *t = (MoraTask *)arg;
#ifdef MORA_SCOPED_EXPORTS
    g_mora_req_scope = t->scope;
#endif
    t->entry(t);
#ifdef MORA_SCOPED_EXPORTS
    g_mora_req_scope = NULL;
    mora_export_scope_release(t->scope);
#endif
    mora_spawn_active_dec();
    return NULL;
}
#endif

static void mora_task_start(MoraTask *t, void (*entry)(MoraTask *)) {
    t->entry = entry;
    t->started = true;
    t->joined = false;
#ifdef MORA_SCOPED_EXPORTS
    t->scope = mora_export_scope_retain();
#endif
#if defined(_WIN32)
    InitializeCriticalSection(&t->join_cs);
#else
    pthread_mutex_init(&t->join_mu, NULL);
#endif
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    t->alloc_next = g_mora_all_tasks;
    g_mora_all_tasks = t;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);

#if defined(_WIN32)
    uintptr_t h = _beginthreadex(NULL, 0u, mora_win_task_trampoline, t, 0u, NULL);
    if (h == 0) {
        fprintf(stderr, "error[E0401]: gagal membuat OS thread spawn: errno=%d\n", errno);
        exit(1);
    }
        t->handle = (HANDLE)h;
        mora_spawn_active_inc();
#else
    int rc = pthread_create(&t->thread, NULL, mora_posix_task_trampoline, t);
    if (rc != 0) {
        fprintf(stderr, "error[E0401]: gagal membuat pthread spawn: %s\n", strerror(rc));
        exit(1);
    }
    mora_spawn_active_inc();
#endif
}

static void mora_task_join(MoraTask *t) {
    if (!t) return;
#if defined(_WIN32)
    EnterCriticalSection(&t->join_cs);
    if (t->started && !t->joined) {
        WaitForSingleObject(t->handle, INFINITE);
        CloseHandle(t->handle);
        t->handle = NULL;
        t->joined = true;
    }
    LeaveCriticalSection(&t->join_cs);
#else
    pthread_mutex_lock(&t->join_mu);
    if (t->started && !t->joined) {
        (void)pthread_join(t->thread, NULL);
        t->joined = true;
    }
    pthread_mutex_unlock(&t->join_mu);
#endif
}

/* -------- Reentrant Mutex[T] -------- */

static MoraMutex *mora_mutex_new(size_t elem_size, const void *init_ptr) {
    size_t es = elem_size == 0u ? 1u : elem_size;
    MoraMutex *m = (MoraMutex *)calloc(1u, sizeof(MoraMutex));
    if (!m) { fprintf(stderr, "mora native OOM (mutex)\n"); exit(1); }
    m->elem_size = es;
    m->val = (uint8_t *)calloc(1u, es);
    if (!m->val) { fprintf(stderr, "mora native OOM (mutex val)\n"); exit(1); }
    if (init_ptr && elem_size > 0u) {
        memcpy(m->val, init_ptr, elem_size);
    }
#if defined(_WIN32)
    InitializeCriticalSection(&m->cs);
#else
    pthread_mutexattr_t attr;
    pthread_mutexattr_init(&attr);
    pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&m->mu, &attr);
    pthread_mutexattr_destroy(&attr);
#endif
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    m->alloc_next = g_mora_all_mutexes;
    g_mora_all_mutexes = m;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
    return m;
}

static void mora_mutex_lock(MoraMutex *m) {
    if (!m) return;
#if defined(_WIN32)
    EnterCriticalSection(&m->cs);
#else
    pthread_mutex_lock(&m->mu);
#endif
}

static void mora_mutex_unlock(MoraMutex *m) {
    if (!m) return;
#if defined(_WIN32)
    LeaveCriticalSection(&m->cs);
#else
    pthread_mutex_unlock(&m->mu);
#endif
}

static bool mora_mutex_try_lock(MoraMutex *m) {
    if (!m) return false;
#if defined(_WIN32)
    return TryEnterCriticalSection(&m->cs) != 0;
#else
    return pthread_mutex_trylock(&m->mu) == 0;
#endif
}

static void mora_mutex_get(MoraMutex *m, void *out_ptr) {
    mora_mutex_lock(m);
    if (out_ptr && m->elem_size > 0u) memcpy(out_ptr, m->val, m->elem_size);
    mora_mutex_unlock(m);
}

static void mora_mutex_set(MoraMutex *m, const void *in_ptr) {
    mora_mutex_lock(m);
    if (in_ptr && m->elem_size > 0u) memcpy(m->val, in_ptr, m->elem_size);
    mora_mutex_unlock(m);
}

static void mora_mutex_swap(MoraMutex *m, const void *in_ptr, void *out_ptr) {
    mora_mutex_lock(m);
    if (out_ptr && m->elem_size > 0u) memcpy(out_ptr, m->val, m->elem_size);
    if (in_ptr && m->elem_size > 0u) memcpy(m->val, in_ptr, m->elem_size);
    mora_mutex_unlock(m);
}

/* -------- RwLock[T] (POSIX pthread_rwlock / Win32 SRWLOCK) -------- */

typedef struct MoraRwLock {
    size_t elem_size;
    uint8_t *val;
#if defined(_WIN32)
    volatile LONG has_writer;
    SRWLOCK lock;
    DWORD writer_tid;
#else
    bool has_writer;
    pthread_rwlock_t lock;
    pthread_t writer_tid;
#endif
    struct MoraRwLock *alloc_next;
} MoraRwLock;

typedef struct MoraAtomicI64 { int64_t v; struct MoraAtomicI64 *alloc_next; } MoraAtomicI64;
typedef struct MoraAtomicBool { int32_t v; struct MoraAtomicBool *alloc_next; } MoraAtomicBool;
typedef struct MoraAtomicF64 { double v; struct MoraAtomicF64 *alloc_next; } MoraAtomicF64;

static MoraRwLock *g_mora_all_rwlocks = NULL;
static MoraAtomicI64 *g_mora_all_atomic_i64 = NULL;
static MoraAtomicBool *g_mora_all_atomic_bool = NULL;
static MoraAtomicF64 *g_mora_all_atomic_f64 = NULL;

static MoraRwLock *mora_rwlock_new(size_t elem_size, const void *init_ptr) {
    size_t es = elem_size == 0u ? 1u : elem_size;
    MoraRwLock *m = (MoraRwLock *)calloc(1u, sizeof(MoraRwLock));
    if (!m) { fprintf(stderr, "mora native OOM (rwlock)\n"); exit(1); }
    m->elem_size = es;
    m->val = (uint8_t *)calloc(1u, es);
    if (!m->val) { fprintf(stderr, "mora native OOM (rwlock val)\n"); exit(1); }
    if (init_ptr && elem_size > 0u) memcpy(m->val, init_ptr, elem_size);
#if defined(_WIN32)
    InitializeSRWLock(&m->lock);
#else
    pthread_rwlock_init(&m->lock, NULL);
#endif
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    m->alloc_next = g_mora_all_rwlocks;
    g_mora_all_rwlocks = m;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
    return m;
}

static void mora_rwlock_read_lock(MoraRwLock *m) {
    if (!m) return;
#if defined(_WIN32)
    AcquireSRWLockShared(&m->lock);
#else
    pthread_rwlock_rdlock(&m->lock);
#endif
}
static void mora_rwlock_read_unlock(MoraRwLock *m) {
    if (!m) return;
#if defined(_WIN32)
    ReleaseSRWLockShared(&m->lock);
#else
    pthread_rwlock_unlock(&m->lock);
#endif
}
static bool mora_rwlock_is_current_writer(MoraRwLock *m) {
    if (!m) return false;
#if defined(_WIN32)
    if (InterlockedCompareExchange(&m->has_writer, 0, 0) == 0) return false;
    return m->writer_tid == GetCurrentThreadId();
#else
    if (!__atomic_load_n(&m->has_writer, __ATOMIC_ACQUIRE)) return false;
    return pthread_equal(m->writer_tid, pthread_self()) != 0;
#endif
}
static void mora_rwlock_write_lock(MoraRwLock *m) {
    if (!m) return;
#if defined(_WIN32)
    AcquireSRWLockExclusive(&m->lock);
    m->writer_tid = GetCurrentThreadId();
    InterlockedExchange(&m->has_writer, 1);
#else
    pthread_rwlock_wrlock(&m->lock);
    m->writer_tid = pthread_self();
    __atomic_store_n(&m->has_writer, true, __ATOMIC_RELEASE);
#endif
}
static void mora_rwlock_write_unlock(MoraRwLock *m) {
    if (!m) return;
#if defined(_WIN32)
    InterlockedExchange(&m->has_writer, 0);
    ReleaseSRWLockExclusive(&m->lock);
#else
    __atomic_store_n(&m->has_writer, false, __ATOMIC_RELEASE);
    pthread_rwlock_unlock(&m->lock);
#endif
}
static bool mora_rwlock_try_read_lock(MoraRwLock *m) {
    if (!m) return false;
#if defined(_WIN32)
    return TryAcquireSRWLockShared(&m->lock) != 0;
#else
    return pthread_rwlock_tryrdlock(&m->lock) == 0;
#endif
}
static bool mora_rwlock_try_write_lock(MoraRwLock *m) {
    if (!m) return false;
#if defined(_WIN32)
    if (TryAcquireSRWLockExclusive(&m->lock) == 0) return false;
    m->writer_tid = GetCurrentThreadId();
    InterlockedExchange(&m->has_writer, 1);
#else
    if (pthread_rwlock_trywrlock(&m->lock) != 0) return false;
    m->writer_tid = pthread_self();
    __atomic_store_n(&m->has_writer, true, __ATOMIC_RELEASE);
#endif
    return true;
}
static void mora_rwlock_get(MoraRwLock *m, void *out_ptr) {
    if (!m) return;
    if (mora_rwlock_is_current_writer(m)) {
        if (out_ptr && m->elem_size > 0u) memcpy(out_ptr, m->val, m->elem_size);
        return;
    }
    mora_rwlock_read_lock(m);
    if (out_ptr && m->elem_size > 0u) memcpy(out_ptr, m->val, m->elem_size);
    mora_rwlock_read_unlock(m);
}
static void mora_rwlock_set(MoraRwLock *m, const void *in_ptr) {
    if (!m) return;
    if (mora_rwlock_is_current_writer(m)) {
        if (in_ptr && m->elem_size > 0u) memcpy(m->val, in_ptr, m->elem_size);
        return;
    }
    mora_rwlock_write_lock(m);
    if (in_ptr && m->elem_size > 0u) memcpy(m->val, in_ptr, m->elem_size);
    mora_rwlock_write_unlock(m);
}
static void mora_rwlock_swap(MoraRwLock *m, const void *in_ptr, void *out_ptr) {
    if (!m) return;
    if (mora_rwlock_is_current_writer(m)) {
        if (out_ptr && m->elem_size > 0u) memcpy(out_ptr, m->val, m->elem_size);
        if (in_ptr && m->elem_size > 0u) memcpy(m->val, in_ptr, m->elem_size);
        return;
    }
    mora_rwlock_write_lock(m);
    if (out_ptr && m->elem_size > 0u) memcpy(out_ptr, m->val, m->elem_size);
    if (in_ptr && m->elem_size > 0u) memcpy(m->val, in_ptr, m->elem_size);
    mora_rwlock_write_unlock(m);
}

/* -------- Atomics (C11 <stdatomic.h>) -------- */

static MoraAtomicI64 *mora_atomic_i64_new(int64_t init) {
    MoraAtomicI64 *a = (MoraAtomicI64 *)calloc(1u, sizeof(MoraAtomicI64));
    if (!a) { fprintf(stderr, "mora native OOM (atomic_i64)\n"); exit(1); }
    a->v = init;
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    a->alloc_next = g_mora_all_atomic_i64;
    g_mora_all_atomic_i64 = a;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
    return a;
}
static int64_t mora_atomic_i64_load(MoraAtomicI64 *a) {
#if defined(_WIN32)
    return (int64_t)InterlockedCompareExchange64((volatile LONG64 *)&a->v, 0, 0);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_load(p);
#endif
}
static void mora_atomic_i64_store(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    InterlockedExchange64((volatile LONG64 *)&a->v, (LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    atomic_store(p, v);
#endif
}
static int64_t mora_atomic_i64_swap(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    return (int64_t)InterlockedExchange64((volatile LONG64 *)&a->v, (LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_exchange(p, v);
#endif
}
static bool mora_atomic_i64_compare_exchange(MoraAtomicI64 *a, int64_t expected, int64_t desired) {
#if defined(_WIN32)
    return InterlockedCompareExchange64((volatile LONG64 *)&a->v, (LONG64)desired, (LONG64)expected) == (LONG64)expected;
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    int64_t exp = expected;
    return atomic_compare_exchange_strong(p, &exp, desired);
#endif
}
static int64_t mora_atomic_i64_fetch_add(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    return (int64_t)InterlockedExchangeAdd64((volatile LONG64 *)&a->v, (LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_fetch_add(p, v);
#endif
}
static int64_t mora_atomic_i64_fetch_sub(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    return (int64_t)InterlockedExchangeAdd64((volatile LONG64 *)&a->v, -(LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_fetch_sub(p, v);
#endif
}
static int64_t mora_atomic_i64_fetch_and(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    return (int64_t)InterlockedAnd64((volatile LONG64 *)&a->v, (LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_fetch_and(p, v);
#endif
}
static int64_t mora_atomic_i64_fetch_or(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    return (int64_t)InterlockedOr64((volatile LONG64 *)&a->v, (LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_fetch_or(p, v);
#endif
}
static int64_t mora_atomic_i64_fetch_xor(MoraAtomicI64 *a, int64_t v) {
#if defined(_WIN32)
    return (int64_t)InterlockedXor64((volatile LONG64 *)&a->v, (LONG64)v);
#else
    _Atomic int64_t *p = (_Atomic int64_t *)&a->v;
    return atomic_fetch_xor(p, v);
#endif
}

static MoraAtomicBool *mora_atomic_bool_new(bool init) {
    MoraAtomicBool *a = (MoraAtomicBool *)calloc(1u, sizeof(MoraAtomicBool));
    if (!a) { fprintf(stderr, "mora native OOM (atomic_bool)\n"); exit(1); }
    a->v = init ? 1 : 0;
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    a->alloc_next = g_mora_all_atomic_bool;
    g_mora_all_atomic_bool = a;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
    return a;
}
static bool mora_atomic_bool_load(MoraAtomicBool *a) {
#if defined(_WIN32)
    return InterlockedCompareExchange((volatile LONG *)&a->v, 0, 0) != 0;
#else
    _Atomic int32_t *p = (_Atomic int32_t *)&a->v;
    return atomic_load(p) != 0;
#endif
}
static void mora_atomic_bool_store(MoraAtomicBool *a, bool v) {
#if defined(_WIN32)
    InterlockedExchange((volatile LONG *)&a->v, v ? 1 : 0);
#else
    _Atomic int32_t *p = (_Atomic int32_t *)&a->v;
    atomic_store(p, v ? 1 : 0);
#endif
}
static bool mora_atomic_bool_swap(MoraAtomicBool *a, bool v) {
#if defined(_WIN32)
    return InterlockedExchange((volatile LONG *)&a->v, v ? 1 : 0) != 0;
#else
    _Atomic int32_t *p = (_Atomic int32_t *)&a->v;
    return atomic_exchange(p, v ? 1 : 0) != 0;
#endif
}
static bool mora_atomic_bool_compare_exchange(MoraAtomicBool *a, bool expected, bool desired) {
#if defined(_WIN32)
    LONG exp_v = expected ? 1 : 0;
    return InterlockedCompareExchange((volatile LONG *)&a->v, desired ? 1 : 0, exp_v) == exp_v;
#else
    _Atomic int32_t *p = (_Atomic int32_t *)&a->v;
    int32_t exp = expected ? 1 : 0;
    return atomic_compare_exchange_strong(p, &exp, desired ? 1 : 0);
#endif
}

static MoraAtomicF64 *mora_atomic_f64_new(double init) {
    MoraAtomicF64 *a = (MoraAtomicF64 *)calloc(1u, sizeof(MoraAtomicF64));
    if (!a) { fprintf(stderr, "mora native OOM (atomic_f64)\n"); exit(1); }
    a->v = init;
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    a->alloc_next = g_mora_all_atomic_f64;
    g_mora_all_atomic_f64 = a;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
    return a;
}
static double mora_atomic_f64_load(MoraAtomicF64 *a) {
#if defined(_WIN32)
    LONG64 bits = InterlockedCompareExchange64((volatile LONG64 *)&a->v, 0, 0);
    double r = 0.0;
    memcpy(&r, &bits, sizeof(double));
    return r;
#else
    _Atomic double *p = (_Atomic double *)&a->v;
    return atomic_load(p);
#endif
}
static void mora_atomic_f64_store(MoraAtomicF64 *a, double v) {
#if defined(_WIN32)
    LONG64 bits = 0;
    memcpy(&bits, &v, sizeof(double));
    InterlockedExchange64((volatile LONG64 *)&a->v, bits);
#else
    _Atomic double *p = (_Atomic double *)&a->v;
    atomic_store(p, v);
#endif
}
static double mora_atomic_f64_swap(MoraAtomicF64 *a, double v) {
#if defined(_WIN32)
    LONG64 bits = 0;
    memcpy(&bits, &v, sizeof(double));
    LONG64 prev = InterlockedExchange64((volatile LONG64 *)&a->v, bits);
    double r = 0.0;
    memcpy(&r, &prev, sizeof(double));
    return r;
#else
    _Atomic double *p = (_Atomic double *)&a->v;
    return atomic_exchange(p, v);
#endif
}
static bool mora_atomic_f64_compare_exchange(MoraAtomicF64 *a, double expected, double desired) {
#if defined(_WIN32)
    LONG64 exp_bits = 0, des_bits = 0;
    memcpy(&exp_bits, &expected, sizeof(double));
    memcpy(&des_bits, &desired, sizeof(double));
    return InterlockedCompareExchange64((volatile LONG64 *)&a->v, des_bits, exp_bits) == exp_bits;
#else
    _Atomic double *p = (_Atomic double *)&a->v;
    double exp = expected;
    return atomic_compare_exchange_strong(p, &exp, desired);
#endif
}

/* -------- Select Notifier -------- */

static void mora_select_notifier_init(MoraSelectNotifier *n, bool need_pipe) {
    n->signaled = false;
#if defined(_WIN32)
    (void)need_pipe;
    InitializeCriticalSection(&n->cs);
    InitializeConditionVariable(&n->cv);
#else
    pthread_mutex_init(&n->mu, NULL);
    pthread_cond_init(&n->cv, NULL);
    n->has_pipe = false;
    n->wake_pipe[0] = -1;
    n->wake_pipe[1] = -1;
    if (need_pipe && pipe(n->wake_pipe) == 0) {
        int f0 = fcntl(n->wake_pipe[0], F_GETFL, 0);
        if (f0 >= 0) (void)fcntl(n->wake_pipe[0], F_SETFL, f0 | O_NONBLOCK);
        int f1 = fcntl(n->wake_pipe[1], F_GETFL, 0);
        if (f1 >= 0) (void)fcntl(n->wake_pipe[1], F_SETFL, f1 | O_NONBLOCK);
        n->has_pipe = true;
    }
#endif
}

static void mora_select_notifier_destroy(MoraSelectNotifier *n) {
#if defined(_WIN32)
    DeleteCriticalSection(&n->cs);
#else
    if (n->has_pipe) {
        if (n->wake_pipe[0] >= 0) close(n->wake_pipe[0]);
        if (n->wake_pipe[1] >= 0) close(n->wake_pipe[1]);
    }
    pthread_cond_destroy(&n->cv);
    pthread_mutex_destroy(&n->mu);
#endif
}

static void mora_select_notifier_signal(MoraSelectNotifier *n) {
#if defined(_WIN32)
    EnterCriticalSection(&n->cs);
    n->signaled = true;
    WakeAllConditionVariable(&n->cv);
    LeaveCriticalSection(&n->cs);
#else
    pthread_mutex_lock(&n->mu);
    n->signaled = true;
    pthread_cond_broadcast(&n->cv);
    if (n->has_pipe && n->wake_pipe[1] >= 0) {
        char b = 1;
        ssize_t wr = write(n->wake_pipe[1], &b, 1u);
        (void)wr;
    }
    pthread_mutex_unlock(&n->mu);
#endif
}

/* -------- Bounded & Unbounded Thread-Safe Channels -------- */

static MoraChan *mora_chan_new(size_t elem_size, bool has_cap, int64_t cap_val) {
    if (has_cap && cap_val <= 0) {
        fprintf(stderr, "error[E0401]: kapasitas channel harus > 0, ditemukan %lld\n", (long long)cap_val);
        exit(1);
    }
    size_t es = elem_size == 0u ? 1u : elem_size;
    size_t init_cap = has_cap ? (size_t)cap_val : 8u;
    MoraChan *ch = (MoraChan *)calloc(1u, sizeof(MoraChan));
    if (!ch) { fprintf(stderr, "mora native OOM (chan)\n"); exit(1); }
    ch->elem_size = es;
    ch->cap = init_cap;
    ch->max_cap = has_cap ? (size_t)cap_val : 0u;
    ch->head = 0u;
    ch->len = 0u;
    ch->closed = false;
    ch->buf = (uint8_t *)calloc(init_cap, es);
    if (!ch->buf) { fprintf(stderr, "mora native OOM (chan buf)\n"); exit(1); }
#if defined(_WIN32)
    InitializeCriticalSection(&ch->cs);
    InitializeConditionVariable(&ch->not_empty);
    InitializeConditionVariable(&ch->not_full);
#else
    pthread_mutex_init(&ch->mu, NULL);
    pthread_cond_init(&ch->not_empty, NULL);
    pthread_cond_init(&ch->not_full, NULL);
#endif
    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    ch->alloc_next = g_mora_all_chans;
    g_mora_all_chans = ch;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
    return ch;
}

static void mora_chan_notify_select_waiters_locked(MoraChan *ch) {
    for (MoraSelectWaiterNode *w = ch->waiters; w != NULL; w = w->next) {
        mora_select_notifier_signal(w->notifier);
    }
}

static void mora_chan_push_locked(MoraChan *ch, const void *in_ptr) {
    if (ch->max_cap == 0u && ch->len == ch->cap) {
        size_t new_cap = ch->cap == 0u ? 8u : ch->cap * 2u;
        uint8_t *nb = (uint8_t *)calloc(new_cap, ch->elem_size);
        if (!nb) { fprintf(stderr, "mora native OOM (chan grow)\n"); exit(1); }
        for (size_t i = 0u; i < ch->len; i++) {
            size_t src_idx = (ch->head + i) % ch->cap;
            memcpy(nb + i * ch->elem_size, ch->buf + src_idx * ch->elem_size, ch->elem_size);
        }
        free(ch->buf);
        ch->buf = nb;
        ch->cap = new_cap;
        ch->head = 0u;
    }
    size_t tail = (ch->head + ch->len) % ch->cap;
    if (in_ptr) {
        memcpy(ch->buf + tail * ch->elem_size, in_ptr, ch->elem_size);
    }
    ch->len++;
}

static void mora_chan_pop_locked(MoraChan *ch, void *out_ptr) {
    if (out_ptr) {
        memcpy(out_ptr, ch->buf + ch->head * ch->elem_size, ch->elem_size);
    }
    ch->head = (ch->head + 1u) % ch->cap;
    ch->len--;
}

static bool mora_chan_send(MoraChan *ch, const void *in_ptr, bool try_only) {
    if (!ch) return false;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    if (ch->closed) {
        LeaveCriticalSection(&ch->cs);
        return false;
    }
    if (ch->max_cap > 0u) {
        while (!ch->closed && ch->len >= ch->max_cap) {
            if (try_only) {
                LeaveCriticalSection(&ch->cs);
                return false;
            }
            SleepConditionVariableCS(&ch->not_full, &ch->cs, INFINITE);
        }
    }
    if (ch->closed) {
        LeaveCriticalSection(&ch->cs);
        return false;
    }
    mora_chan_push_locked(ch, in_ptr);
    WakeConditionVariable(&ch->not_empty);
    mora_chan_notify_select_waiters_locked(ch);
    LeaveCriticalSection(&ch->cs);
    return true;
#else
    pthread_mutex_lock(&ch->mu);
    if (ch->closed) {
        pthread_mutex_unlock(&ch->mu);
        return false;
    }
    if (ch->max_cap > 0u) {
        while (!ch->closed && ch->len >= ch->max_cap) {
            if (try_only) {
                pthread_mutex_unlock(&ch->mu);
                return false;
            }
            pthread_cond_wait(&ch->not_full, &ch->mu);
        }
    }
    if (ch->closed) {
        pthread_mutex_unlock(&ch->mu);
        return false;
    }
    mora_chan_push_locked(ch, in_ptr);
    pthread_cond_signal(&ch->not_empty);
    mora_chan_notify_select_waiters_locked(ch);
    pthread_mutex_unlock(&ch->mu);
    return true;
#endif
}

static bool mora_chan_recv(
    MoraChan *ch,
    void *out_ptr,
    bool has_timeout,
    int64_t timeout_ms,
    bool try_only
) {
    if (!ch) return false;
    if (has_timeout && timeout_ms < 0) {
        fprintf(stderr, "error[E0401]: timeout '.recv()' tidak boleh negatif: %lld\n", (long long)timeout_ms);
        exit(1);
    }
    int64_t deadline = has_timeout ? (mora_rt_now_ms() + timeout_ms) : 0;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    while (ch->len == 0u && !ch->closed) {
        if (try_only) {
            LeaveCriticalSection(&ch->cs);
            return false;
        }
        DWORD wait_ms = INFINITE;
        if (has_timeout) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                LeaveCriticalSection(&ch->cs);
                fprintf(stderr, "error[E0401]: timeout pada '.recv()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            wait_ms = (DWORD)rem;
        }
        (void)SleepConditionVariableCS(&ch->not_empty, &ch->cs, wait_ms);
    }
    if (ch->len > 0u) {
        mora_chan_pop_locked(ch, out_ptr);
        WakeConditionVariable(&ch->not_full);
        LeaveCriticalSection(&ch->cs);
        return true;
    }
    LeaveCriticalSection(&ch->cs);
    return false;
#else
    pthread_mutex_lock(&ch->mu);
    while (ch->len == 0u && !ch->closed) {
        if (try_only) {
            pthread_mutex_unlock(&ch->mu);
            return false;
        }
        if (has_timeout) {
            int64_t rem = deadline - mora_rt_now_ms();
            if (rem <= 0) {
                pthread_mutex_unlock(&ch->mu);
                fprintf(stderr, "error[E0401]: timeout pada '.recv()' setelah %lld ms\n", (long long)timeout_ms);
                exit(1);
            }
            struct timespec ts;
            mora_conc_timespec_after_ms(&ts, rem);
            (void)pthread_cond_timedwait(&ch->not_empty, &ch->mu, &ts);
        } else {
            pthread_cond_wait(&ch->not_empty, &ch->mu);
        }
    }
    if (ch->len > 0u) {
        mora_chan_pop_locked(ch, out_ptr);
        pthread_cond_signal(&ch->not_full);
        pthread_mutex_unlock(&ch->mu);
        return true;
    }
    pthread_mutex_unlock(&ch->mu);
    return false;
#endif
}

static void mora_chan_close(MoraChan *ch) {
    if (!ch) return;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    ch->closed = true;
    WakeAllConditionVariable(&ch->not_empty);
    WakeAllConditionVariable(&ch->not_full);
    mora_chan_notify_select_waiters_locked(ch);
    LeaveCriticalSection(&ch->cs);
#else
    pthread_mutex_lock(&ch->mu);
    ch->closed = true;
    pthread_cond_broadcast(&ch->not_empty);
    pthread_cond_broadcast(&ch->not_full);
    mora_chan_notify_select_waiters_locked(ch);
    pthread_mutex_unlock(&ch->mu);
#endif
}

static bool mora_chan_is_closed(MoraChan *ch) {
    if (!ch) return true;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    bool r = ch->closed;
    LeaveCriticalSection(&ch->cs);
    return r;
#else
    pthread_mutex_lock(&ch->mu);
    bool r = ch->closed;
    pthread_mutex_unlock(&ch->mu);
    return r;
#endif
}

static int64_t mora_chan_len(MoraChan *ch) {
    if (!ch) return 0;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    int64_t r = (int64_t)ch->len;
    LeaveCriticalSection(&ch->cs);
    return r;
#else
    pthread_mutex_lock(&ch->mu);
    int64_t r = (int64_t)ch->len;
    pthread_mutex_unlock(&ch->mu);
    return r;
#endif
}

static bool mora_chan_try_select_recv(MoraChan *ch, void *out_ptr, uint8_t *tag_out) {
    if (!ch) {
        *tag_out = 0u;
        return true;
    }
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    if (ch->len > 0u) {
        mora_chan_pop_locked(ch, out_ptr);
        WakeConditionVariable(&ch->not_full);
        LeaveCriticalSection(&ch->cs);
        *tag_out = 1u;
        return true;
    }
    if (ch->closed) {
        LeaveCriticalSection(&ch->cs);
        *tag_out = 0u;
        return true;
    }
    LeaveCriticalSection(&ch->cs);
    return false;
#else
    pthread_mutex_lock(&ch->mu);
    if (ch->len > 0u) {
        mora_chan_pop_locked(ch, out_ptr);
        pthread_cond_signal(&ch->not_full);
        pthread_mutex_unlock(&ch->mu);
        *tag_out = 1u;
        return true;
    }
    if (ch->closed) {
        pthread_mutex_unlock(&ch->mu);
        *tag_out = 0u;
        return true;
    }
    pthread_mutex_unlock(&ch->mu);
    return false;
#endif
}

static void mora_chan_add_waiter(MoraChan *ch, MoraSelectWaiterNode *node) {
    if (!ch) return;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    node->next = ch->waiters;
    ch->waiters = node;
    LeaveCriticalSection(&ch->cs);
#else
    pthread_mutex_lock(&ch->mu);
    node->next = ch->waiters;
    ch->waiters = node;
    pthread_mutex_unlock(&ch->mu);
#endif
}

static void mora_chan_remove_waiter(MoraChan *ch, MoraSelectWaiterNode *node) {
    if (!ch) return;
#if defined(_WIN32)
    EnterCriticalSection(&ch->cs);
    MoraSelectWaiterNode **pp = &ch->waiters;
    while (*pp) {
        if (*pp == node) {
            *pp = node->next;
            break;
        }
        pp = &(*pp)->next;
    }
    LeaveCriticalSection(&ch->cs);
#else
    pthread_mutex_lock(&ch->mu);
    MoraSelectWaiterNode **pp = &ch->waiters;
    while (*pp) {
        if (*pp == node) {
            *pp = node->next;
            break;
        }
        pp = &(*pp)->next;
    }
    pthread_mutex_unlock(&ch->mu);
#endif
}

/* -------- Multiplexed select -------- */

static int64_t mora_select_try_poll_once(
    MoraSelectCase *cases,
    size_t n,
    size_t start,
    const int64_t *deadlines,
    int64_t now_ms
) {
    for (size_t step = 0u; step < n; step++) {
        size_t i = (start + step) % n;
        MoraSelectCase *c = &cases[i];
        switch (c->kind) {
            case MORA_SEL_CHAN_RECV:
                if (mora_chan_try_select_recv((MoraChan *)c->handle, c->val_out, c->tag_out)) {
                    return (int64_t)i;
                }
                break;
            case MORA_SEL_UNIX_ACCEPT:
#if defined(MORA_HAS_UNIX)
            {
                bool is_some = false;
                if (mora_unix_try_accept_nonblock(
                        (MoraUnixListener *)c->handle,
                        (MoraUnixStream **)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_UNIX_READ_LINE:
#if defined(MORA_HAS_UNIX)
            {
                bool is_some = false;
                if (mora_unix_try_read_line_nonblock(
                        (MoraUnixStream *)c->handle,
                        (const char **)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_TCP_ACCEPT:
#if defined(MORA_HAS_NET)
            {
                bool is_some = false;
                if (mora_tcp_try_accept_nonblock(
                        (MoraTcpListener *)c->handle,
                        (MoraTcpStream **)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_TCP_READ_LINE:
#if defined(MORA_HAS_NET)
            {
                bool is_some = false;
                if (mora_tcp_try_read_line_nonblock(
                        (MoraTcpStream *)c->handle,
                        (const char **)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_WS_ACCEPT:
#if defined(MORA_HAS_NET)
            {
                bool is_some = false;
                if (mora_ws_try_accept_nonblock(
                        (MoraWsListener *)c->handle,
                        (MoraWsConn **)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_WS_RECV:
#if defined(MORA_HAS_NET)
            {
                bool is_some = false;
                if (mora_ws_try_recv_nonblock(
                        (MoraWsConn *)c->handle,
                        (MoraBytes *)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_CHILD_READ_STDOUT:
            case MORA_SEL_CHILD_READ_STDERR:
#if defined(MORA_OS_RUNTIME_INCLUDED) && !defined(_WIN32)
            {
                bool is_some = false;
                bool is_err = (c->kind == MORA_SEL_CHILD_READ_STDERR);
                if (mora_child_try_read_line_nonblock(
                        &g_mora_sys_arena,
                        (MoraChildProc *)c->handle,
                        is_err,
                        (const char **)c->val_out,
                        &is_some
                    )) {
                    *c->tag_out = is_some ? 1u : 0u;
                    return (int64_t)i;
                }
            }
#endif
            break;
            case MORA_SEL_TIMEOUT:
                if (now_ms >= deadlines[i]) {
                    return (int64_t)i;
                }
                break;
            case MORA_SEL_DEFAULT:
                break;
        }
    }
    return -1;
}

static int64_t mora_select_wait(MoraSelectCase *cases, size_t n) {
    if (n == 0u) return 0;

    int64_t deadlines_stack[32];
    int64_t *deadlines = (n <= 32u) ? deadlines_stack : (int64_t *)calloc(n, sizeof(int64_t));
    MoraSelectWaiterNode nodes_stack[32];
    MoraSelectWaiterNode *nodes = (n <= 32u) ? nodes_stack : (MoraSelectWaiterNode *)calloc(n, sizeof(MoraSelectWaiterNode));
    if (!deadlines || !nodes) { fprintf(stderr, "mora native OOM (select)\n"); exit(1); }

    int64_t now_init = mora_rt_now_ms();
    int64_t default_idx = -1;
    bool has_unix = false;
    bool has_chan = false;
    for (size_t i = 0u; i < n; i++) {
        deadlines[i] = 0;
        if (cases[i].kind == MORA_SEL_TIMEOUT) {
            if (cases[i].timeout_ms < 0) {
                if (deadlines != deadlines_stack) free(deadlines);
                if (nodes != nodes_stack) free(nodes);
                fprintf(stderr, "error[E0401]: durasi 'timeout' di select tidak boleh negatif: %lld\n", (long long)cases[i].timeout_ms);
                exit(1);
            }
            deadlines[i] = now_init + cases[i].timeout_ms;
        } else if (cases[i].kind == MORA_SEL_DEFAULT) {
            default_idx = (int64_t)i;
        } else if (cases[i].kind == MORA_SEL_UNIX_ACCEPT || cases[i].kind == MORA_SEL_UNIX_READ_LINE
                   || cases[i].kind == MORA_SEL_TCP_ACCEPT || cases[i].kind == MORA_SEL_TCP_READ_LINE
                   || cases[i].kind == MORA_SEL_WS_ACCEPT || cases[i].kind == MORA_SEL_WS_RECV
                   || cases[i].kind == MORA_SEL_CHILD_READ_STDOUT || cases[i].kind == MORA_SEL_CHILD_READ_STDERR) {
            has_unix = true;
        } else if (cases[i].kind == MORA_SEL_CHAN_RECV) {
            has_chan = true;
        }
    }

    mora_rt_mutex_lock(&g_mora_select_rr_lock);
    size_t start = g_mora_select_rr % n;
    g_mora_select_rr++;
    mora_rt_mutex_unlock(&g_mora_select_rr_lock);

    int64_t fast = mora_select_try_poll_once(cases, n, start, deadlines, now_init);
    if (fast >= 0) {
        if (deadlines != deadlines_stack) free(deadlines);
        if (nodes != nodes_stack) free(nodes);
        return fast;
    }
    if (default_idx >= 0) {
        if (deadlines != deadlines_stack) free(deadlines);
        if (nodes != nodes_stack) free(nodes);
        return default_idx;
    }

    MoraSelectNotifier notifier;
    mora_select_notifier_init(&notifier, has_unix);
    for (size_t i = 0u; i < n; i++) {
        nodes[i].notifier = &notifier;
        nodes[i].next = NULL;
        if (cases[i].kind == MORA_SEL_CHAN_RECV) {
            mora_chan_add_waiter((MoraChan *)cases[i].handle, &nodes[i]);
        }
    }

    int64_t winner = -1;
    for (;;) {
        int64_t now_ms = mora_rt_now_ms();
        winner = mora_select_try_poll_once(cases, n, start, deadlines, now_ms);
        if (winner >= 0) break;

        int64_t rem_ms = -1;
        for (size_t i = 0u; i < n; i++) {
            if (cases[i].kind == MORA_SEL_TIMEOUT) {
                int64_t r = deadlines[i] - now_ms;
                if (r < 0) r = 0;
                if (rem_ms < 0 || r < rem_ms) rem_ms = r;
            }
        }

        if (!has_unix) {
#if defined(_WIN32)
            EnterCriticalSection(&notifier.cs);
            while (!notifier.signaled) {
                DWORD w = (rem_ms < 0) ? INFINITE : (DWORD)(rem_ms > 60000LL ? 60000LL : rem_ms);
                (void)SleepConditionVariableCS(&notifier.cv, &notifier.cs, w);
                if (rem_ms >= 0) break;
            }
            notifier.signaled = false;
            LeaveCriticalSection(&notifier.cs);
#else
            pthread_mutex_lock(&notifier.mu);
            while (!notifier.signaled) {
                if (rem_ms >= 0) {
                    struct timespec ts;
                    mora_conc_timespec_after_ms(&ts, rem_ms);
                    (void)pthread_cond_timedwait(&notifier.cv, &notifier.mu, &ts);
                    break;
                } else {
                    pthread_cond_wait(&notifier.cv, &notifier.mu);
                }
            }
            notifier.signaled = false;
            pthread_mutex_unlock(&notifier.mu);
#endif
        } else {
#if defined(_WIN32)
            int slice_ms = (has_chan && (rem_ms < 0 || rem_ms > 5)) ? 5 : (rem_ms < 0 ? 20 : (int)rem_ms);
            fd_set rfds;
            FD_ZERO(&rfds);
            bool any_fd = false;
#if defined(MORA_HAS_UNIX)
            for (size_t i = 0u; i < n; i++) {
                if (cases[i].kind == MORA_SEL_UNIX_ACCEPT) {
                    MoraUnixListener *ul = (MoraUnixListener *)cases[i].handle;
                    if (ul && mora_unix_fd_valid(ul->fd)) { FD_SET(ul->fd, &rfds); any_fd = true; }
                } else if (cases[i].kind == MORA_SEL_UNIX_READ_LINE) {
                    MoraUnixStream *us = (MoraUnixStream *)cases[i].handle;
                    if (us && mora_unix_fd_valid(us->fd)) { FD_SET(us->fd, &rfds); any_fd = true; }
                }
            }
#endif
#if defined(MORA_HAS_NET)
            for (size_t i = 0u; i < n; i++) {
                if (cases[i].kind == MORA_SEL_TCP_ACCEPT) {
                    MoraTcpListener *tl = (MoraTcpListener *)cases[i].handle;
                    if (tl && mora_net_fd_valid(tl->fd)) { FD_SET(tl->fd, &rfds); any_fd = true; }
                } else if (cases[i].kind == MORA_SEL_TCP_READ_LINE) {
                    MoraTcpStream *ts = (MoraTcpStream *)cases[i].handle;
                    if (ts && mora_net_fd_valid(ts->fd)) { FD_SET(ts->fd, &rfds); any_fd = true; }
                } else if (cases[i].kind == MORA_SEL_WS_ACCEPT) {
                    MoraWsListener *wl = (MoraWsListener *)cases[i].handle;
                    if (wl && mora_net_fd_valid(wl->fd)) { FD_SET(wl->fd, &rfds); any_fd = true; }
                } else if (cases[i].kind == MORA_SEL_WS_RECV) {
                    MoraWsConn *wc = (MoraWsConn *)cases[i].handle;
                    if (wc && mora_net_fd_valid(wc->fd)) { FD_SET(wc->fd, &rfds); any_fd = true; }
                }
            }
#endif
            if (any_fd) {
                struct timeval tv;
                tv.tv_sec = slice_ms / 1000;
                tv.tv_usec = (slice_ms % 1000) * 1000;
                (void)select(0, &rfds, NULL, NULL, &tv);
            } else {
                Sleep((DWORD)(slice_ms > 0 ? slice_ms : 1));
            }
            EnterCriticalSection(&notifier.cs);
            notifier.signaled = false;
            LeaveCriticalSection(&notifier.cs);
#else
            struct pollfd pfds_stack[64];
            size_t max_pfds = 1u + n * 2u;
            struct pollfd *pfds = (max_pfds <= 64u) ? pfds_stack : (struct pollfd *)malloc(max_pfds * sizeof(struct pollfd));
            nfds_t nfds = 0;
            bool already_signaled = false;
            pthread_mutex_lock(&notifier.mu);
            already_signaled = notifier.signaled;
            notifier.signaled = false;
            if (notifier.has_pipe && notifier.wake_pipe[0] >= 0) {
                char drain[64];
                while (read(notifier.wake_pipe[0], drain, sizeof(drain)) > 0) {}
                pfds[nfds].fd = notifier.wake_pipe[0];
                pfds[nfds].events = POLLIN;
                pfds[nfds].revents = 0;
                nfds++;
            }
            pthread_mutex_unlock(&notifier.mu);

            if (!already_signaled) {
#if defined(MORA_HAS_UNIX)
                for (size_t i = 0u; i < n; i++) {
                    if (cases[i].kind == MORA_SEL_UNIX_ACCEPT) {
                        MoraUnixListener *ul = (MoraUnixListener *)cases[i].handle;
                        if (ul) {
                            mora_rt_mutex_lock(&ul->lock);
                            if (ul->fd >= 0) {
                                pfds[nfds].fd = ul->fd;
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            if (ul->close_pipe[0] >= 0) {
                                pfds[nfds].fd = ul->close_pipe[0];
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            mora_rt_mutex_unlock(&ul->lock);
                        }
                    } else if (cases[i].kind == MORA_SEL_UNIX_READ_LINE) {
                        MoraUnixStream *us = (MoraUnixStream *)cases[i].handle;
                        if (us) {
                            if (us->fd >= 0) {
                                pfds[nfds].fd = us->fd;
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            if (us->close_pipe[0] >= 0) {
                                pfds[nfds].fd = us->close_pipe[0];
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                        }
                    }
                }
#endif
#if defined(MORA_HAS_NET)
                for (size_t i = 0u; i < n; i++) {
                    if (cases[i].kind == MORA_SEL_TCP_ACCEPT) {
                        MoraTcpListener *tl = (MoraTcpListener *)cases[i].handle;
                        if (tl) {
                            mora_rt_mutex_lock(&tl->lock);
                            if (tl->fd >= 0) {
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
                        }
                    } else if (cases[i].kind == MORA_SEL_TCP_READ_LINE) {
                        MoraTcpStream *ts = (MoraTcpStream *)cases[i].handle;
                        if (ts) {
                            if (ts->fd >= 0) {
                                pfds[nfds].fd = ts->fd;
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            if (ts->close_pipe[0] >= 0) {
                                pfds[nfds].fd = ts->close_pipe[0];
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                        }
                    } else if (cases[i].kind == MORA_SEL_WS_ACCEPT) {
                        MoraWsListener *wl = (MoraWsListener *)cases[i].handle;
                        if (wl) {
                            mora_rt_mutex_lock(&wl->lock);
                            if (wl->fd >= 0) {
                                pfds[nfds].fd = wl->fd;
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            if (wl->close_pipe[0] >= 0) {
                                pfds[nfds].fd = wl->close_pipe[0];
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            mora_rt_mutex_unlock(&wl->lock);
                        }
                    } else if (cases[i].kind == MORA_SEL_WS_RECV) {
                        MoraWsConn *wc = (MoraWsConn *)cases[i].handle;
                        if (wc) {
                            if (wc->fd >= 0) {
                                pfds[nfds].fd = wc->fd;
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                            if (wc->close_pipe[0] >= 0) {
                                pfds[nfds].fd = wc->close_pipe[0];
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                        }
                    }
                }
#endif
#if defined(MORA_OS_RUNTIME_INCLUDED) && !defined(_WIN32)
                for (size_t i = 0u; i < n; i++) {
                    if (cases[i].kind == MORA_SEL_CHILD_READ_STDOUT || cases[i].kind == MORA_SEL_CHILD_READ_STDERR) {
                        MoraChildProc *cp = (MoraChildProc *)cases[i].handle;
                        if (cp) {
                            int cfd = (cases[i].kind == MORA_SEL_CHILD_READ_STDERR) ? cp->stderr_fd : cp->stdout_fd;
                            if (cfd >= 0) {
                                pfds[nfds].fd = cfd;
                                pfds[nfds].events = POLLIN;
                                pfds[nfds].revents = 0;
                                nfds++;
                            }
                        }
                    }
                }
#endif
                int pwait = (rem_ms < 0) ? -1 : (rem_ms > 60000LL ? 60000 : (int)rem_ms);
                if (nfds > 0) {
                    (void)poll(pfds, nfds, pwait);
                }
                if (notifier.has_pipe && notifier.wake_pipe[0] >= 0) {
                    char drain[64];
                    while (read(notifier.wake_pipe[0], drain, sizeof(drain)) > 0) {}
                }
            }
            if (pfds != pfds_stack) free(pfds);
#endif
        }
    }

    for (size_t i = 0u; i < n; i++) {
        if (cases[i].kind == MORA_SEL_CHAN_RECV) {
            mora_chan_remove_waiter((MoraChan *)cases[i].handle, &nodes[i]);
        }
    }
    mora_select_notifier_destroy(&notifier);
    if (deadlines != deadlines_stack) free(deadlines);
    if (nodes != nodes_stack) free(nodes);
    return winner;
}

static void mora_conc_free(void) {
    /* First join any unjoined tasks so no worker thread remains alive during cleanup */
    for (;;) {
        mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
        MoraTask *t = g_mora_all_tasks;
        while (t && t->joined) t = t->alloc_next;
        mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);
        if (!t) break;
        mora_task_join(t);
    }

    mora_rt_mutex_lock(&g_mora_conc_alloc_lock);
    MoraTask *tcur = g_mora_all_tasks;
    g_mora_all_tasks = NULL;
    MoraChan *ccur = g_mora_all_chans;
    g_mora_all_chans = NULL;
    MoraMutex *mcur = g_mora_all_mutexes;
    g_mora_all_mutexes = NULL;
    mora_rt_mutex_unlock(&g_mora_conc_alloc_lock);

    while (tcur) {
        MoraTask *nxt = tcur->alloc_next;
#if defined(_WIN32)
        DeleteCriticalSection(&tcur->join_cs);
#else
        pthread_mutex_destroy(&tcur->join_mu);
#endif
        free(tcur);
        tcur = nxt;
    }
    while (ccur) {
        MoraChan *nxt = ccur->alloc_next;
#if defined(_WIN32)
        DeleteCriticalSection(&ccur->cs);
#else
        pthread_cond_destroy(&ccur->not_empty);
        pthread_cond_destroy(&ccur->not_full);
        pthread_mutex_destroy(&ccur->mu);
#endif
        free(ccur->buf);
        free(ccur);
        ccur = nxt;
    }
    while (mcur) {
        MoraMutex *nxt = mcur->alloc_next;
#if defined(_WIN32)
        DeleteCriticalSection(&mcur->cs);
#else
        pthread_mutex_destroy(&mcur->mu);
#endif
        free(mcur->val);
        free(mcur);
        mcur = nxt;
    }
}

/* ==== Native AOT os.signal_chan (Self-Pipe + Detached Dispatcher) ==== */

#ifdef _WIN32

static MoraChan *mora_os_signal_chan(MoraList signals) {
    (void)signals;
    return mora_chan_new(sizeof(const char *), true, 64LL);
}

#else

#include <signal.h>

typedef struct MoraSigSub {
    MoraChan *ch;
    uint32_t mask;
    struct MoraSigSub *next;
} MoraSigSub;

static int g_mora_sig_pipe[2] = { -1, -1 };
static MoraRtMutex g_mora_sig_lock = MORA_RT_MUTEX_INIT;
static MoraSigSub *g_mora_sig_subs = NULL;
static bool g_mora_sig_started = false;

static int mora_sig_num_by_name(const char *name, size_t *out_idx, const char **out_canon) {
    if (!name) return -1;
    if (strcasecmp(name, "SIGINT") == 0) { *out_idx = 0u; *out_canon = "SIGINT"; return SIGINT; }
    if (strcasecmp(name, "SIGTERM") == 0) { *out_idx = 1u; *out_canon = "SIGTERM"; return SIGTERM; }
    if (strcasecmp(name, "SIGHUP") == 0) { *out_idx = 2u; *out_canon = "SIGHUP"; return SIGHUP; }
    if (strcasecmp(name, "SIGUSR1") == 0) { *out_idx = 3u; *out_canon = "SIGUSR1"; return SIGUSR1; }
    if (strcasecmp(name, "SIGUSR2") == 0) { *out_idx = 4u; *out_canon = "SIGUSR2"; return SIGUSR2; }
#ifdef SIGWINCH
    if (strcasecmp(name, "SIGWINCH") == 0) { *out_idx = 5u; *out_canon = "SIGWINCH"; return SIGWINCH; }
#endif
#ifdef SIGCHLD
    if (strcasecmp(name, "SIGCHLD") == 0) { *out_idx = 6u; *out_canon = "SIGCHLD"; return SIGCHLD; }
#endif
    return -1;
}

static void mora_sig_async_handler(int sig) {
    uint8_t code = 255u;
    if (sig == SIGINT) code = 0u;
    else if (sig == SIGTERM) code = 1u;
    else if (sig == SIGHUP) code = 2u;
    else if (sig == SIGUSR1) code = 3u;
    else if (sig == SIGUSR2) code = 4u;
#ifdef SIGWINCH
    else if (sig == SIGWINCH) code = 5u;
#endif
#ifdef SIGCHLD
    else if (sig == SIGCHLD) code = 6u;
#endif
    if (code < 7u && g_mora_sig_pipe[1] >= 0) {
        ssize_t unused = write(g_mora_sig_pipe[1], &code, 1u);
        (void)unused;
    }
}

static void *mora_sig_dispatcher_thread(void *arg) {
    (void)arg;
    static const char *NAMES[7] = { "SIGINT", "SIGTERM", "SIGHUP", "SIGUSR1", "SIGUSR2", "SIGWINCH", "SIGCHLD" };
    uint8_t buf[64];
    for (;;) {
        ssize_t n = read(g_mora_sig_pipe[0], buf, sizeof(buf));
        if (n < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (n == 0) break;
        for (ssize_t i = 0; i < n; i++) {
            uint8_t code = buf[i];
            if (code >= 7u) continue;
            const char *sname = NAMES[code];
            mora_rt_mutex_lock(&g_mora_sig_lock);
            for (MoraSigSub *sub = g_mora_sig_subs; sub; sub = sub->next) {
                if ((sub->mask & (1u << code)) != 0u && !sub->ch->closed) {
                    (void)mora_chan_send(sub->ch, &sname, true);
                }
            }
            mora_rt_mutex_unlock(&g_mora_sig_lock);
        }
    }
    return NULL;
}

static MoraChan *mora_os_signal_chan(MoraList signals) {
    size_t n = signals.buf ? signals.buf->len : 0u;
    if (n == 0u) {
        fprintf(stderr, "error[E0401]: daftar sinyal 'os.signal_chan' tidak boleh kosong\n");
        exit(1);
    }
    const char **items = (const char **)signals.buf->data;
    MoraChan *ch = mora_chan_new(sizeof(const char *), true, 64LL);
    uint32_t mask = 0u;

    mora_rt_mutex_lock(&g_mora_sig_lock);
    if (!g_mora_sig_started) {
        if (pipe(g_mora_sig_pipe) != 0) {
            mora_rt_mutex_unlock(&g_mora_sig_lock);
            fprintf(stderr, "error[E0401]: os.signal_chan pipe gagal\n");
            exit(1);
        }
        int wf = fcntl(g_mora_sig_pipe[1], F_GETFL, 0);
        if (wf >= 0) (void)fcntl(g_mora_sig_pipe[1], F_SETFL, wf | O_NONBLOCK);
        pthread_t th;
        if (pthread_create(&th, NULL, mora_sig_dispatcher_thread, NULL) == 0) {
            pthread_detach(th);
        }
        g_mora_sig_started = true;
    }

    for (size_t i = 0u; i < n; i++) {
        size_t idx = 0u;
        const char *canon = NULL;
        int signum = mora_sig_num_by_name(items[i], &idx, &canon);
        if (signum < 0) {
            mora_rt_mutex_unlock(&g_mora_sig_lock);
            fprintf(stderr, "error[E0401]: sinyal '%s' tidak dikenal\n", items[i] ? items[i] : "");
            exit(1);
        }
        mask |= (1u << idx);
        struct sigaction sa;
        memset(&sa, 0, sizeof(sa));
        sa.sa_handler = mora_sig_async_handler;
        sigemptyset(&sa.sa_mask);
        sa.sa_flags = SA_RESTART;
        (void)sigaction(signum, &sa, NULL);
    }

    MoraSigSub *sub = (MoraSigSub *)malloc(sizeof(MoraSigSub));
    if (!sub) { fprintf(stderr, "mora native OOM (SigSub)\n"); exit(1); }
    sub->ch = ch;
    sub->mask = mask;
    sub->next = g_mora_sig_subs;
    g_mora_sig_subs = sub;
    mora_rt_mutex_unlock(&g_mora_sig_lock);
    return ch;
}

#endif

/* ==== fs.watch (native inotify on Linux, snapshot diff fallback elsewhere) ==== */
#include <sys/stat.h>
#if defined(__linux__)
#include <sys/inotify.h>
#endif

typedef struct {
    MoraChan *ch;
    char *path;
} MoraFsWatchCtx;

static void mora_fs_watch_emit(MoraChan *ch, const char *kind, const char *ev_path) {
    MoraMap m = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof(const char *));
    size_t kl = strlen(kind);
    size_t pl = strlen(ev_path);
    char *kc = (char *)mora_arena_alloc(&g_mora_sys_arena, kl + 1u);
    char *pc = (char *)mora_arena_alloc(&g_mora_sys_arena, pl + 1u);
    memcpy(kc, kind, kl + 1u);
    memcpy(pc, ev_path, pl + 1u);
    const char *k1 = "kind", *v1 = kc;
    const char *k2 = "path", *v2 = pc;
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k1, &v1, NULL);
    mora_map_set_raw(&m, MORA_KEY_STR, sizeof(const char *), sizeof(const char *), &k2, &v2, NULL);
    (void)mora_chan_send(ch, &m, false);
}

static void mora_fs_watch_run(MoraFsWatchCtx *ctx) {
#if defined(__linux__)
    int ifd = inotify_init1(IN_NONBLOCK | IN_CLOEXEC);
    if (ifd >= 0) {
        uint32_t mask = IN_CREATE | IN_MODIFY | IN_CLOSE_WRITE | IN_DELETE | IN_MOVED_FROM | IN_MOVED_TO;
        int wd = inotify_add_watch(ifd, ctx->path, mask);
        if (wd >= 0) {
            char buf[4096];
            size_t hdr_sz = sizeof(struct inotify_event);
            while (!ctx->ch->closed) {
                struct pollfd pfd;
                pfd.fd = ifd;
                pfd.events = POLLIN;
                pfd.revents = 0;
                int prc = poll(&pfd, 1, 50);
                if (prc < 0) {
                    if (errno == EINTR) continue;
                    break;
                }
                if (prc == 0 || !(pfd.revents & POLLIN)) continue;
                ssize_t n = read(ifd, buf, sizeof(buf));
                if (n <= 0) continue;
                size_t off = 0u;
                size_t total = (size_t)n;
                while (off + hdr_sz <= total && !ctx->ch->closed) {
                    const struct inotify_event *ev = (const struct inotify_event *)(buf + off);
                    const char *kind = (ev->mask & IN_CREATE) ? "create"
                        : ((ev->mask & IN_DELETE) ? "delete"
                        : ((ev->mask & (IN_MOVED_FROM | IN_MOVED_TO)) ? "rename" : "modify"));
                    if (ev->len > 0u && ev->name[0] != '\0') {
                        size_t pl = strlen(ctx->path);
                        size_t nl = strnlen(ev->name, ev->len);
                        bool has_sep = (pl > 0u && ctx->path[pl - 1u] == '/');
                        char *full = (char *)malloc(pl + (has_sep ? 0u : 1u) + nl + 1u);
                        if (full) {
                            memcpy(full, ctx->path, pl);
                            size_t pos = pl;
                            if (!has_sep) full[pos++] = '/';
                            memcpy(full + pos, ev->name, nl);
                            full[pos + nl] = '\0';
                            mora_fs_watch_emit(ctx->ch, kind, full);
                            free(full);
                        }
                    } else {
                        mora_fs_watch_emit(ctx->ch, kind, ctx->path);
                    }
                    off += hdr_sz + (size_t)ev->len;
                }
            }
        }
        close(ifd);
    }
#else
    typedef struct {
        char name[512];
        uint64_t mtime;
        uint64_t size;
    } MoraFsSnapEntry;

    size_t prev_cap = 32u, prev_len = 0u;
    MoraFsSnapEntry *prev = (MoraFsSnapEntry *)malloc(prev_cap * sizeof(MoraFsSnapEntry));
    bool first_scan = true;
    while (!ctx->ch->closed && prev) {
        size_t cur_cap = 32u, cur_len = 0u;
        MoraFsSnapEntry *cur = (MoraFsSnapEntry *)malloc(cur_cap * sizeof(MoraFsSnapEntry));
        if (!cur) break;
#if defined(_WIN32)
        char pat[1024];
        snprintf(pat, sizeof(pat), "%s\\*", ctx->path);
        WIN32_FIND_DATAA fd;
        HANDLE fh = FindFirstFileA(pat, &fd);
        if (fh != INVALID_HANDLE_VALUE) {
            do {
                if (strcmp(fd.cFileName, ".") == 0 || strcmp(fd.cFileName, "..") == 0) continue;
                if (cur_len == cur_cap) {
                    cur_cap *= 2u;
                    MoraFsSnapEntry *tmp = (MoraFsSnapEntry *)realloc(cur, cur_cap * sizeof(MoraFsSnapEntry));
                    if (!tmp) break;
                    cur = tmp;
                }
                snprintf(cur[cur_len].name, sizeof(cur[cur_len].name), "%s\\%s", ctx->path, fd.cFileName);
                cur[cur_len].mtime = (((uint64_t)fd.ftLastWriteTime.dwHighDateTime) << 32) | (uint64_t)fd.ftLastWriteTime.dwLowDateTime;
                cur[cur_len].size = (((uint64_t)fd.nFileSizeHigh) << 32) | (uint64_t)fd.nFileSizeLow;
                cur_len++;
            } while (FindNextFileA(fh, &fd));
            FindClose(fh);
        }
#else
        DIR *dp = opendir(ctx->path);
        if (dp) {
            struct dirent *de;
            while ((de = readdir(dp)) != NULL) {
                if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) continue;
                if (cur_len == cur_cap) {
                    cur_cap *= 2u;
                    MoraFsSnapEntry *tmp = (MoraFsSnapEntry *)realloc(cur, cur_cap * sizeof(MoraFsSnapEntry));
                    if (!tmp) break;
                    cur = tmp;
                }
                snprintf(cur[cur_len].name, sizeof(cur[cur_len].name), "%s/%s", ctx->path, de->d_name);
                struct stat st;
                if (stat(cur[cur_len].name, &st) == 0) {
                    cur[cur_len].mtime = (uint64_t)st.st_mtime;
                    cur[cur_len].size = (uint64_t)st.st_size;
                } else {
                    cur[cur_len].mtime = 0u;
                    cur[cur_len].size = 0u;
                }
                cur_len++;
            }
            closedir(dp);
        }
#endif
        if (!first_scan) {
            for (size_t i = 0; i < cur_len && !ctx->ch->closed; i++) {
                bool found = false;
                for (size_t j = 0; j < prev_len; j++) {
                    if (strcmp(cur[i].name, prev[j].name) == 0) {
                        found = true;
                        if (cur[i].mtime != prev[j].mtime || cur[i].size != prev[j].size) {
                            mora_fs_watch_emit(ctx->ch, "modify", cur[i].name);
                        }
                        break;
                    }
                }
                if (!found) {
                    mora_fs_watch_emit(ctx->ch, "create", cur[i].name);
                }
            }
            for (size_t j = 0; j < prev_len && !ctx->ch->closed; j++) {
                bool found = false;
                for (size_t i = 0; i < cur_len; i++) {
                    if (strcmp(prev[j].name, cur[i].name) == 0) {
                        found = true;
                        break;
                    }
                }
                if (!found) {
                    mora_fs_watch_emit(ctx->ch, "delete", prev[j].name);
                }
            }
        }
        free(prev);
        prev = cur;
        prev_len = cur_len;
        prev_cap = cur_cap;
        first_scan = false;
#if defined(_WIN32)
        Sleep(50);
#else
        usleep(50000);
#endif
    }
    free(prev);
#endif
    mora_chan_close(ctx->ch);
    free(ctx->path);
    free(ctx);
}

#if defined(_WIN32)
static unsigned __stdcall mora_fs_watch_win_entry(void *arg) {
    mora_fs_watch_run((MoraFsWatchCtx *)arg);
    return 0u;
}
#else
static void *mora_fs_watch_posix_entry(void *arg) {
    mora_fs_watch_run((MoraFsWatchCtx *)arg);
    return NULL;
}
#endif

static MoraChan *mora_fs_watch(const char *path) {
    const char *p = (path && path[0]) ? path : ".";
    struct stat st;
    if (stat(p, &st) != 0) {
        fprintf(stderr, "error[E0401]: path fs.watch '%s' tidak ditemukan\n", p);
        exit(1);
    }
    MoraChan *ch = mora_chan_new(sizeof(MoraMap), true, 64LL);
    MoraFsWatchCtx *ctx = (MoraFsWatchCtx *)malloc(sizeof(MoraFsWatchCtx));
    if (!ctx) { fprintf(stderr, "mora native OOM (fs.watch)\n"); exit(1); }
    ctx->ch = ch;
    size_t pl = strlen(p);
    ctx->path = (char *)malloc(pl + 1u);
    memcpy(ctx->path, p, pl + 1u);
#if defined(_WIN32)
    uintptr_t h = _beginthreadex(NULL, 0, mora_fs_watch_win_entry, ctx, 0, NULL);
    if (h) CloseHandle((HANDLE)h);
    else { mora_chan_close(ch); free(ctx->path); free(ctx); }
#else
    pthread_t th;
    if (pthread_create(&th, NULL, mora_fs_watch_posix_entry, ctx) == 0) {
        pthread_detach(th);
    } else {
        mora_chan_close(ch);
        free(ctx->path);
        free(ctx);
    }
#endif
    return ch;
}

#ifdef MORA_HAS_OS
typedef struct {
    MoraChan *ch;
    int fd;
} MoraPtyOutCtx;

static void mora_pty_out_run(MoraPtyOutCtx *ctx) {
#if !defined(_WIN32)
    uint8_t buf[4096];
    while (!ctx->ch->closed) {
        struct pollfd pfd;
        pfd.fd = ctx->fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int rc = poll(&pfd, 1, 50);
        if (rc < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (rc == 0) continue;
        if (pfd.revents & POLLIN) {
            ssize_t n = read(ctx->fd, buf, sizeof(buf));
            if (n <= 0) break;
            MoraBytes chunk = mora_bytes_from_raw(buf, (size_t)n);
            if (!mora_chan_send(ctx->ch, &chunk, false)) break;
        } else if (pfd.revents & POLLHUP) {
            break;
        }
    }
    if (ctx->fd >= 0) close(ctx->fd);
#endif
    mora_chan_close(ctx->ch);
    free(ctx);
}

#if defined(_WIN32)
static unsigned __stdcall mora_pty_out_win_entry(void *arg) {
    mora_pty_out_run((MoraPtyOutCtx *)arg);
    return 0u;
}
#else
static void *mora_pty_out_posix_entry(void *arg) {
    mora_pty_out_run((MoraPtyOutCtx *)arg);
    return NULL;
}
#endif

static MoraChan *mora_pty_output(int64_t id) {
    int dup_fd = mora_pty_dup_fd(id);
    MoraChan *ch = mora_chan_new(sizeof(MoraBytes), true, 64LL);
    if (dup_fd < 0) {
        mora_chan_close(ch);
        return ch;
    }
    MoraPtyOutCtx *ctx = (MoraPtyOutCtx *)malloc(sizeof(MoraPtyOutCtx));
    if (!ctx) { fprintf(stderr, "mora native OOM (pty.output)\n"); exit(1); }
    ctx->ch = ch;
    ctx->fd = dup_fd;
#if defined(_WIN32)
    uintptr_t h = _beginthreadex(NULL, 0, mora_pty_out_win_entry, ctx, 0, NULL);
    if (h) CloseHandle((HANDLE)h);
    else { mora_chan_close(ch); free(ctx); }
#else
    pthread_t th;
    if (pthread_create(&th, NULL, mora_pty_out_posix_entry, ctx) == 0) {
        pthread_detach(th);
    } else {
        close(dup_fd);
        mora_chan_close(ch);
        free(ctx);
    }
#endif
    return ch;
}
#endif
