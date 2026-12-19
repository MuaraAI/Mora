#if !defined(_WIN32)
#include <dlfcn.h>
typedef struct {
    bool tried;
    bool loaded;
    const void *(*TLS_client_method)(void);
    void *(*SSL_CTX_new)(const void *);
    void (*SSL_CTX_free)(void *);
    int (*SSL_CTX_set_default_verify_paths)(void *);
    int (*SSL_CTX_load_verify_locations)(void *, const char *, const char *);
    void (*SSL_CTX_set_verify)(void *, int, void *);
    void *(*SSL_new)(void *);
    void (*SSL_free)(void *);
    int (*SSL_set_fd)(void *, int);
    long (*SSL_ctrl)(void *, int, long, void *);
    int (*SSL_set1_host)(void *, const char *);
    int (*SSL_connect)(void *);
    int (*SSL_write)(void *, const void *, int);
    int (*SSL_read)(void *, void *, int);
    int (*SSL_shutdown)(void *);
    int (*SSL_get_error)(const void *, int);
} MoraSslApi;

static MoraRtMutex g_mora_ssl_lock = MORA_RT_MUTEX_INIT;
static MoraSslApi g_mora_ssl = {0};

static bool mora_ssl_ensure_loaded(void) {
    mora_rt_mutex_lock(&g_mora_ssl_lock);
    if (!g_mora_ssl.tried) {
        g_mora_ssl.tried = true;
        const char *cands[] = {
            "libssl.so.3",
            "libssl.so.1.1",
            "libssl.so",
            "libssl.dylib",
            "/opt/homebrew/opt/openssl@3/lib/libssl.dylib",
            "/usr/local/opt/openssl@3/lib/libssl.dylib",
            "/opt/homebrew/opt/openssl/lib/libssl.dylib"
        };
        void *h = NULL;
        for (size_t i = 0u; i < sizeof(cands) / sizeof(cands[0]); i++) {
            h = dlopen(cands[i], RTLD_LAZY | RTLD_LOCAL);
            if (h) break;
        }
        if (h) {
#define MORA_SSL_SYM(field) do { void *_sym = dlsym(h, #field); memcpy(&g_mora_ssl.field, &_sym, sizeof(_sym)); } while (0)
            MORA_SSL_SYM(TLS_client_method);
            MORA_SSL_SYM(SSL_CTX_new);
            MORA_SSL_SYM(SSL_CTX_free);
            MORA_SSL_SYM(SSL_CTX_set_default_verify_paths);
            MORA_SSL_SYM(SSL_CTX_load_verify_locations);
            MORA_SSL_SYM(SSL_CTX_set_verify);
            MORA_SSL_SYM(SSL_new);
            MORA_SSL_SYM(SSL_free);
            MORA_SSL_SYM(SSL_set_fd);
            MORA_SSL_SYM(SSL_ctrl);
            MORA_SSL_SYM(SSL_set1_host);
            MORA_SSL_SYM(SSL_connect);
            MORA_SSL_SYM(SSL_write);
            MORA_SSL_SYM(SSL_read);
            MORA_SSL_SYM(SSL_shutdown);
            MORA_SSL_SYM(SSL_get_error);
#undef MORA_SSL_SYM
            g_mora_ssl.loaded =
                g_mora_ssl.TLS_client_method &&
                g_mora_ssl.SSL_CTX_new &&
                g_mora_ssl.SSL_CTX_free &&
                g_mora_ssl.SSL_new &&
                g_mora_ssl.SSL_free &&
                g_mora_ssl.SSL_set_fd &&
                g_mora_ssl.SSL_connect &&
                g_mora_ssl.SSL_write &&
                g_mora_ssl.SSL_read;
        }
    }
    bool ok = g_mora_ssl.loaded;
    mora_rt_mutex_unlock(&g_mora_ssl_lock);
    return ok;
}
#endif
