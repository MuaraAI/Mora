/* Shared by hosted and freestanding generated C. */
#if defined(MORA_INTEGER_FREESTANDING) && defined(_MSC_VER)
#include <intrin.h>
#endif
static void mora_integer_fail(const char *message) {
#if !defined(MORA_INTEGER_FREESTANDING)
    fprintf(stderr, "error[E0401]: %s\n", message);
    exit(1);
#else
    (void)message;
#if defined(_MSC_VER)
    __fastfail(7);
#elif defined(__GNUC__) || defined(__clang__)
    __builtin_trap();
#else
    for (;;) {}
#endif
#endif
}

static int64_t mora_i64_add(int64_t a, int64_t b) {
    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b))
        mora_integer_fail("integer overflow pada '+'");
    return a + b;
}

static int64_t mora_i64_sub(int64_t a, int64_t b) {
    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b))
        mora_integer_fail("integer overflow pada '-'");
    return a - b;
}

static int64_t mora_i64_mul(int64_t a, int64_t b) {
    if ((a > 0 && ((b > 0 && a > INT64_MAX / b) || (b < 0 && b < INT64_MIN / a))) ||
        (a < 0 && ((b > 0 && a < INT64_MIN / b) || (b < 0 && a < INT64_MAX / b))))
        mora_integer_fail("integer overflow pada '*'");
    return a * b;
}

static int64_t mora_i64_div(int64_t a, int64_t b) {
    if (b == 0) mora_integer_fail("pembagian integer dengan 0");
    if (a == INT64_MIN && b == -1) mora_integer_fail("integer overflow pada '/'");
    return a / b;
}

static int64_t mora_i64_mod(int64_t a, int64_t b) {
    if (b == 0) mora_integer_fail("modulo integer dengan 0");
    if (a == INT64_MIN && b == -1) mora_integer_fail("integer overflow pada '%'");
    return a % b;
}
