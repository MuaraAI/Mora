#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif
#if !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif
#if !defined(_DEFAULT_SOURCE)
#define _DEFAULT_SOURCE
#endif
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <math.h>
#include <errno.h>
#include <time.h>
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <fcntl.h>
#include <io.h>
#include <process.h>
#else
#include <stdatomic.h>
#include <pthread.h>
#include <unistd.h>
#endif

#if defined(__AVX2__)
#include <immintrin.h>
#elif defined(__ARM_NEON)
#include <arm_neon.h>
#endif

#if defined(_MSC_VER)
#define MORA_RESTRICT __restrict
#elif defined(__GNUC__) || defined(__clang__)
#define MORA_RESTRICT __restrict__
#else
#define MORA_RESTRICT
#endif

#if defined(_WIN32)
#define MORA_EXPORT __declspec(dllexport)
#elif defined(__GNUC__) || defined(__clang__)
#define MORA_EXPORT __attribute__((visibility("default")))
#else
#define MORA_EXPORT
#endif

#ifndef MORA_RT_API
#  if defined(MORA_RT_IMPL)
#    define MORA_RT_API
#  elif defined(MORA_RT_DECL_ONLY)
#    define MORA_RT_API extern
#  else
#    define MORA_RT_API static
#  endif
#endif

#if defined(_WIN32)
typedef SRWLOCK MoraRtMutex;
#define MORA_RT_MUTEX_INIT SRWLOCK_INIT
static inline void mora_rt_mutex_lock(MoraRtMutex *m) {
    AcquireSRWLockExclusive(m);
}
static inline void mora_rt_mutex_unlock(MoraRtMutex *m) {
    ReleaseSRWLockExclusive(m);
}
#else
typedef pthread_mutex_t MoraRtMutex;
#define MORA_RT_MUTEX_INIT PTHREAD_MUTEX_INITIALIZER
static inline void mora_rt_mutex_lock(MoraRtMutex *m) {
    pthread_mutex_lock(m);
}
static inline void mora_rt_mutex_unlock(MoraRtMutex *m) {
    pthread_mutex_unlock(m);
}
#endif

static inline int64_t mora_rt_now_ms(void) {
#if defined(_WIN32)
    return (int64_t)GetTickCount64();
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000LL + (int64_t)(ts.tv_nsec / 1000000L);
#endif
}

typedef struct {
    uint8_t *buf;
    size_t cap;
    size_t used;
} MoraSlab;

typedef struct {
    MoraSlab *slabs;
    size_t num_slabs;
    size_t cap_slabs;
    size_t cur_slab;
    bool use_lock;
    MoraRtMutex lock;
} MoraArena;

typedef struct {
    size_t slab_idx;
    size_t used;
} MoraMark;

typedef struct {
    MoraArena *arenas;
    size_t cap;
} MoraArenaPool;

#ifndef MORA_TENSOR_DEFINED
#define MORA_TENSOR_DEFINED
typedef struct {
    int64_t dims[8];
    size_t rank;
    size_t len;
    float *data;
} MoraTensor;
#endif

typedef struct {
    int64_t dims[8];
    size_t len;
} MoraShape;

MORA_RT_API void *mora_arena_alloc(MoraArena *a, size_t bytes);
MORA_RT_API MoraMark mora_arena_mark(MoraArena *a);
MORA_RT_API void mora_arena_reset(MoraArena *a, MoraMark m);
MORA_RT_API MoraArena *mora_pool_get(MoraArenaPool *p, size_t depth);
MORA_RT_API void mora_pool_free(MoraArenaPool *p);

MORA_RT_API MoraTensor mora_tensor_alloc(MoraArena *a, size_t rank, const int64_t *dims);
MORA_RT_API MoraTensor mora_zeros(MoraArena *a, size_t rank, const int64_t *dims);
MORA_RT_API MoraTensor mora_ones(MoraArena *a, size_t rank, const int64_t *dims);
MORA_RT_API MoraTensor mora_rand(MoraArena *a, size_t rank, const int64_t *dims);
MORA_RT_API MoraTensor mora_tensor_from_const(MoraArena *a, size_t rank, const int64_t *dims, size_t len, const float *src_data);
MORA_RT_API MoraTensor mora_tensor_promote(MoraArena *caller, MoraTensor src);
MORA_RT_API const char *mora_str_promote(MoraArena *caller, const char *src);

MORA_RT_API MoraTensor mora_tensor_neg(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_relu(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_transpose(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_reshape(MoraArena *a, MoraTensor src, size_t rank, const int64_t *dims);
MORA_RT_API MoraTensor mora_tensor_permute(MoraArena *a, MoraTensor src, size_t rank, const int64_t *axes);
MORA_RT_API MoraTensor mora_tensor_concat(MoraArena *a, MoraTensor ta, MoraTensor tb, int64_t axis);
MORA_RT_API MoraTensor mora_tensor_exp(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_log(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_sigmoid(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_tanh(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_softmax(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_silu(MoraArena *a, MoraTensor src);
MORA_RT_API MoraTensor mora_tensor_rmsnorm(MoraArena *a, MoraTensor x, MoraTensor weight, float eps);
MORA_RT_API MoraTensor mora_tensor_embed(MoraArena *a, MoraTensor table, int64_t id);
MORA_RT_API MoraTensor mora_tensor_rope(MoraArena *a, MoraTensor x, int64_t pos, float theta_base);
MORA_RT_API MoraTensor mora_tensor_cache_write(MoraArena *a, MoraTensor cache, int64_t pos, MoraTensor row);
MORA_RT_API MoraTensor mora_tensor_kv_attention(MoraArena *a, MoraTensor q, MoraTensor k_cache, MoraTensor v_cache, int64_t kv_len);
MORA_RT_API MoraTensor mora_tensor_causal_attention(MoraArena *a, MoraTensor q, MoraTensor k, MoraTensor v);

MORA_RT_API float mora_tensor_sum(MoraTensor src);
MORA_RT_API float mora_tensor_mean(MoraTensor src);
MORA_RT_API float mora_tensor_mse_loss(MoraTensor pred, MoraTensor target);
MORA_RT_API float mora_tensor_cross_entropy(MoraTensor logits, MoraTensor targets);
MORA_RT_API int64_t mora_tensor_argmax(MoraTensor src);
MORA_RT_API MoraShape mora_tensor_shape(MoraTensor src);
MORA_RT_API int64_t mora_shape_index(MoraShape s, int64_t idx);

MORA_RT_API MoraTensor mora_scalar_op(MoraArena *a, MoraTensor t, float s, bool scalar_left, int op);
MORA_RT_API void mora_compute_bcast_strides(const int64_t *dims, size_t rank, size_t max_rank, size_t *out_strides);
MORA_RT_API MoraTensor mora_broadcast_op(MoraArena *a, MoraTensor lhs, MoraTensor rhs, int op);
MORA_RT_API MoraTensor mora_matmul_tensor(MoraArena *a, MoraTensor lhs, MoraTensor rhs);
MORA_RT_API float mora_matmul_scalar(MoraTensor lhs, MoraTensor rhs);

MORA_RT_API const char *mora_str_concat(MoraArena *a, const char *x, const char *y);
MORA_RT_API const char *mora_i64_to_str(MoraArena *a, int64_t v);
MORA_RT_API const char *mora_f32_to_str(MoraArena *a, float v);
MORA_RT_API const char *mora_f64_to_str(MoraArena *a, double v);
MORA_RT_API const char *mora_shape_to_str(MoraArena *a, MoraShape s);
MORA_RT_API void mora_print_shape(MoraShape s);
MORA_RT_API void mora_print_tensor(MoraTensor t);
MORA_RT_API const char *mora_env_get(MoraArena *a, const char *key);
MORA_RT_API const char *mora_env_get_or(MoraArena *a, const char *key, const char *def);
MORA_RT_API void mora_assert_tensor_shape(MoraTensor t, size_t expected_rank, const int64_t *expected_dims);

static inline int64_t mora_shl_i64(int64_t a, int64_t b) {
    if (b < 0 || b >= 64) {
        fprintf(stderr, "error[E0401]: shift count %lld di luar rentang 0..63\n", (long long)b);
        exit(1);
    }
    return (int64_t)((uint64_t)a << (unsigned)b);
}

static inline int64_t mora_shr_i64(int64_t a, int64_t b) {
    if (b < 0 || b >= 64) {
        fprintf(stderr, "error[E0401]: shift count %lld di luar rentang 0..63\n", (long long)b);
        exit(1);
    }
    if (a >= 0 || b == 0) {
        return (int64_t)((uint64_t)a >> (unsigned)b);
    }
    uint64_t ua = (uint64_t)a;
    uint64_t fill = ~((~(uint64_t)0) >> (unsigned)b);
    return (int64_t)((ua >> (unsigned)b) | fill);
}
