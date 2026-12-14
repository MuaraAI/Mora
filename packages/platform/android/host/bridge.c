// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Shared NativeActivity host. The .mr application implements the callbacks below.
#include <android/api-level.h>
#include <android/asset_manager.h>
#include <android/choreographer.h>
#include <android/input.h>
#include <android/keycodes.h>
#include <android/log.h>
#include <android/native_window.h>
#include <android_native_app_glue.h>
#include <jni.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "canvas_ops.h"
#include "font_ops.h"
#include "image_ops.h"
#include "ime.h"

extern void mora_android_start(void);
extern void mora_android_command(int64_t cmd, int64_t window);
extern void mora_android_input(int64_t kind, int64_t action, int64_t x,
                               int64_t y, int64_t code, int64_t window);
extern void mora_android_text(int64_t codepoint, int64_t window);

// Process-wide so a spawned worker can read assets and the files dir. Set and cleared on the event thread.
static struct android_app *g_app;
static _Thread_local int64_t g_slots[16];
// Cross-thread state for workers: g_slots is per thread, these are shared.
static _Atomic int64_t g_shared[16];
static _Thread_local char g_text[MORA_TEXT_CAPACITY];
static _Thread_local size_t g_text_len;

int64_t mora_host_slot_get(int64_t slot) {
    if (slot < 0 || slot >= 16) {
        return 0;
    }
    return g_slots[slot];
}

int64_t mora_host_slot_set(int64_t slot, int64_t value) {
    if (slot < 0 || slot >= 16) {
        return 0;
    }
    g_slots[slot] = value;
    return 1;
}

int64_t mora_host_shared_get(int64_t slot) {
    if (slot < 0 || slot >= 16) {
        return 0;
    }
    return atomic_load_explicit(&g_shared[slot], memory_order_acquire);
}

int64_t mora_host_shared_set(int64_t slot, int64_t value) {
    if (slot < 0 || slot >= 16) {
        return 0;
    }
    atomic_store_explicit(&g_shared[slot], value, memory_order_release);
    return 1;
}

int64_t mora_host_text_append(int64_t codepoint) {
    if (mora_ime_is_editing() || codepoint <= 0 || codepoint > 0x10FFFF ||
        (codepoint >= 0xD800 && codepoint <= 0xDFFF)) {
        return 0;
    }
    uint32_t cp = (uint32_t)codepoint;
    size_t width = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    if (width >= sizeof(g_text) - g_text_len) {
        return 0;
    }
    if (width == 1) {
        g_text[g_text_len++] = (char)cp;
    } else {
        static const uint8_t lead[] = {0, 0, 0xC0, 0xE0, 0xF0};
        g_text[g_text_len++] = (char)(lead[width] | (cp >> ((width - 1) * 6)));
        for (size_t i = width - 1; i > 0; i--) {
            g_text[g_text_len++] = (char)(0x80 | ((cp >> ((i - 1) * 6)) & 0x3F));
        }
    }
    g_text[g_text_len] = '\0';
    return 1;
}

const char *mora_host_text_get(void) {
    return g_text;
}

int64_t mora_host_text_clear(void) {
    if (mora_ime_is_editing()) {
        return 0;
    }
    g_text_len = 0;
    g_text[0] = '\0';
    return 1;
}

int64_t mora_host_text_backspace(void) {
    if (mora_ime_is_editing()) {
        return 0;
    }
    if (g_text_len == 0) {
        return 1;
    }
    g_text_len--;
    while (g_text_len > 0 && ((unsigned char)g_text[g_text_len] & 0xC0) == 0x80) {
        g_text_len--;
    }
    g_text[g_text_len] = '\0';
    return 1;
}

static int32_t key_to_codepoint(int32_t keycode, int32_t meta) {
    int32_t shift = (meta & AMETA_SHIFT_ON) != 0;
    if (keycode >= AKEYCODE_A && keycode <= AKEYCODE_Z) {
        int32_t base = 'a' + (keycode - AKEYCODE_A);
        return shift ? base - 32 : base;
    }
    if (keycode >= AKEYCODE_0 && keycode <= AKEYCODE_9) {
        return '0' + (keycode - AKEYCODE_0);
    }
    if (keycode == AKEYCODE_SPACE) {
        return ' ';
    }
    if (keycode == AKEYCODE_ENTER) {
        return '\n';
    }
    if (keycode == AKEYCODE_DEL) {
        return 8;
    }
    return 0;
}

int64_t mora_host_content_size(void) {
    if (g_app == NULL) {
        return 0;
    }
    int32_t w = g_app->contentRect.right - g_app->contentRect.left;
    int32_t h = g_app->contentRect.bottom - g_app->contentRect.top;
    if (w <= 0 || h <= 0) {
        return 0;
    }
    return ((int64_t)w << 32) | (int64_t)h;
}

static jobject call_object(JNIEnv *env, jobject target, const char *name, const char *signature) {
    jclass cls = (*env)->GetObjectClass(env, target);
    jmethodID method = cls ? (*env)->GetMethodID(env, cls, name, signature) : NULL;
    jobject result = method ? (*env)->CallObjectMethod(env, target, method) : NULL;
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        result = NULL;
    }
    if (cls) {
        (*env)->DeleteLocalRef(env, cls);
    }
    return result;
}

static int32_t call_int(JNIEnv *env, jobject target, const char *name) {
    jclass cls = (*env)->GetObjectClass(env, target);
    jmethodID method = cls ? (*env)->GetMethodID(env, cls, name, "()I") : NULL;
    jint result = method ? (*env)->CallIntMethod(env, target, method) : 0;
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        result = 0;
    }
    if (cls) {
        (*env)->DeleteLocalRef(env, cls);
    }
    return result;
}

static int32_t max_inset(int32_t a, int32_t b) {
    return a > b ? a : b;
}

static int64_t pack_inset(int32_t value) {
    return value < 0 ? 0 : (value > 65535 ? 65535 : value);
}

// Safe-area insets packed left|top|right|bottom as 16 bits each; 0 when the
// window insets are not available (before the first layout or on API < 23).
int64_t mora_host_insets(void) {
    if (g_app == NULL || android_get_device_api_level() < 23) {
        return 0;
    }
    JavaVM *vm = g_app->activity->vm;
    JNIEnv *env = NULL;
    bool attached = false;
    if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) != JNI_OK) {
        if ((*vm)->AttachCurrentThread(vm, &env, NULL) != JNI_OK) {
            return 0;
        }
        attached = true;
    }
    int32_t edge[4] = {0, 0, 0, 0};
    jobject window = call_object(env, g_app->activity->clazz, "getWindow",
                                 "()Landroid/view/Window;");
    jobject decor = window ? call_object(env, window, "getDecorView", "()Landroid/view/View;") : NULL;
    jobject insets = decor ? call_object(env, decor, "getRootWindowInsets",
                                         "()Landroid/view/WindowInsets;") : NULL;
    if (insets) {
        edge[0] = call_int(env, insets, "getSystemWindowInsetLeft");
        edge[1] = call_int(env, insets, "getSystemWindowInsetTop");
        edge[2] = call_int(env, insets, "getSystemWindowInsetRight");
        edge[3] = call_int(env, insets, "getSystemWindowInsetBottom");
        if (android_get_device_api_level() >= 28) {
            jobject cutout = call_object(env, insets, "getDisplayCutout",
                                         "()Landroid/view/DisplayCutout;");
            if (cutout) {
                edge[0] = max_inset(edge[0], call_int(env, cutout, "getSafeInsetLeft"));
                edge[1] = max_inset(edge[1], call_int(env, cutout, "getSafeInsetTop"));
                edge[2] = max_inset(edge[2], call_int(env, cutout, "getSafeInsetRight"));
                edge[3] = max_inset(edge[3], call_int(env, cutout, "getSafeInsetBottom"));
                (*env)->DeleteLocalRef(env, cutout);
            }
        }
        (*env)->DeleteLocalRef(env, insets);
    }
    if (decor) {
        (*env)->DeleteLocalRef(env, decor);
    }
    if (window) {
        (*env)->DeleteLocalRef(env, window);
    }
    if (attached) {
        (*vm)->DetachCurrentThread(vm);
    }
    return (pack_inset(edge[0]) << 48) | (pack_inset(edge[1]) << 32) |
           (pack_inset(edge[2]) << 16) | pack_inset(edge[3]);
}

static float font_scale(JNIEnv *env, jobject activity) {
    float scale = 1.0f;
    jobject resources = call_object(env, activity, "getResources", "()Landroid/content/res/Resources;");
    jobject config = resources ? call_object(env, resources, "getConfiguration",
                                             "()Landroid/content/res/Configuration;") : NULL;
    if (config) {
        jclass cls = (*env)->GetObjectClass(env, config);
        jfieldID field = cls ? (*env)->GetFieldID(env, cls, "fontScale", "F") : NULL;
        if (field) {
            scale = (*env)->GetFloatField(env, config, field);
        }
        (*env)->ExceptionClear(env);
        if (cls) {
            (*env)->DeleteLocalRef(env, cls);
        }
        (*env)->DeleteLocalRef(env, config);
    }
    if (resources) {
        (*env)->DeleteLocalRef(env, resources);
    }
    return scale;
}

// Screen density in dpi shifted left 16 bits, plus the user font scale in percent; 0 if unknown.
int64_t mora_host_density(void) {
    if (g_app == NULL || g_app->config == NULL) {
        return 0;
    }
    int32_t dpi = AConfiguration_getDensity(g_app->config);
    if (dpi <= 0 || dpi == ACONFIGURATION_DENSITY_ANY || dpi == ACONFIGURATION_DENSITY_NONE) {
        return 0;
    }
    int64_t percent = 100;
    JavaVM *vm = g_app->activity->vm;
    JNIEnv *env = NULL;
    bool attached = false;
    if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) == JNI_OK ||
        ((*vm)->AttachCurrentThread(vm, &env, NULL) == JNI_OK && (attached = true))) {
        float scale = font_scale(env, g_app->activity->clazz);
        percent = (int64_t)(scale * 100.0f + 0.5f);
        if (percent < 50 || percent > 400) {
            percent = 100;
        }
        if (attached) {
            (*vm)->DetachCurrentThread(vm);
        }
    }
    return ((int64_t)dpi << 16) | percent;
}

// Configuration.uiMode of the activity resources, which follows night mode changes right away.
static int32_t ui_mode(JNIEnv *env, jobject activity) {
    int32_t mode = 0;
    jobject resources = call_object(env, activity, "getResources", "()Landroid/content/res/Resources;");
    jobject config = resources ? call_object(env, resources, "getConfiguration",
                                             "()Landroid/content/res/Configuration;") : NULL;
    if (config) {
        jclass cls = (*env)->GetObjectClass(env, config);
        jfieldID field = cls ? (*env)->GetFieldID(env, cls, "uiMode", "I") : NULL;
        if (field) {
            mode = (*env)->GetIntField(env, config, field);
        }
        (*env)->ExceptionClear(env);
        if (cls) {
            (*env)->DeleteLocalRef(env, cls);
        }
        (*env)->DeleteLocalRef(env, config);
    }
    if (resources) {
        (*env)->DeleteLocalRef(env, resources);
    }
    return mode;
}

// 1 when the system is in night mode, else 0. Read through JNI because the native config copy lags.
int64_t mora_host_dark_mode(void) {
    if (g_app == NULL) {
        return 0;
    }
    JavaVM *vm = g_app->activity->vm;
    JNIEnv *env = NULL;
    bool attached = false;
    int32_t mode = 0;
    if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) == JNI_OK ||
        ((*vm)->AttachCurrentThread(vm, &env, NULL) == JNI_OK && (attached = true))) {
        mode = ui_mode(env, g_app->activity->clazz);
        if (attached) {
            (*vm)->DetachCurrentThread(vm);
        }
    }
    return (mode & 0x30) == 0x20 ? 1 : 0;
}

int64_t mora_host_show_keyboard(int64_t window) {
    return g_app != NULL && window != 0 && window == (int64_t)(intptr_t)g_app->window &&
           mora_ime_request(g_app->activity, g_text, g_text_len, false);
}

// Same as mora_host_show_keyboard, but Enter inserts a newline instead of closing the keyboard.
int64_t mora_host_show_keyboard_multiline(int64_t window) {
    return g_app != NULL && window != 0 && window == (int64_t)(intptr_t)g_app->window &&
           mora_ime_request(g_app->activity, g_text, g_text_len, true);
}

int64_t mora_host_hide_keyboard(int64_t window) {
    return g_app != NULL && window != 0 && window == (int64_t)(intptr_t)g_app->window &&
           mora_ime_request(g_app->activity, NULL, 0, false);
}

int64_t mora_host_log(const char *message) {
    __android_log_print(ANDROID_LOG_INFO, "MoraNative", "%s",
                        message ? message : "(null)");
    return 1;
}

static bool valid_asset_path(const char *path) {
    if (!path || strchr(path, '\\')) {
        return false;
    }
    for (const char *part = path;;) {
        size_t len = strcspn(part, "/");
        if (len == 0 || (len == 1 && part[0] == '.') ||
            (len == 2 && part[0] == '.' && part[1] == '.')) {
            return false;
        }
        if (part[len] == '\0') {
            return true;
        }
        part += len + 1;
    }
}

static bool encode_asset(AAsset *asset, char *encoded, size_t len) {
    static const char digits[] = "0123456789abcdef";
    uint8_t chunk[4096];
    size_t offset = 0;
    while (offset < len) {
        size_t remaining = len - offset;
        int n = AAsset_read(asset, chunk, remaining < sizeof(chunk) ? remaining : sizeof(chunk));
        if (n <= 0) {
            return false;
        }
        for (int i = 0; i < n; i++, offset++) {
            encoded[2 * offset] = digits[chunk[i] >> 4];
            encoded[2 * offset + 1] = digits[chunk[i] & 15];
        }
    }
    encoded[2 * len] = '\0';
    return true;
}

int64_t mora_host_asset_read(const char *path) {
    if (!g_app || !valid_asset_path(path)) {
        return 0;
    }
    AAsset *asset = AAssetManager_open(g_app->activity->assetManager, path, AASSET_MODE_STREAMING);
    if (!asset) {
        return 0;
    }
    static const int64_t max_bytes = 16 * 1024 * 1024;
    int64_t len = AAsset_getLength64(asset);
    char *encoded = NULL;
    if (len >= 0 && len <= max_bytes) {
        encoded = malloc((size_t)len * 2 + 1);
        if (encoded && !encode_asset(asset, encoded, (size_t)len)) {
            free(encoded);
            encoded = NULL;
        }
    }
    AAsset_close(asset);
    return (int64_t)(intptr_t)encoded;
}

const char *mora_host_asset_hex(int64_t handle) {
    return (const char *)(intptr_t)handle;
}

void mora_host_asset_release(int64_t handle) {
    free((void *)(intptr_t)handle);
}

const char *mora_host_private_files_dir(void) {
    return g_app && g_app->activity->internalDataPath ? g_app->activity->internalDataPath : "";
}

int64_t mora_host_window_size(int64_t window) {
    ANativeWindow *native = (ANativeWindow *)(intptr_t)window;
    if (native == NULL) {
        return 0;
    }
    return ((int64_t)ANativeWindow_getWidth(native) << 32) |
           (int64_t)ANativeWindow_getHeight(native);
}

static _Thread_local ANativeWindow *g_frame_window;
static _Thread_local ANativeWindow_Buffer g_frame_buffer;
static _Thread_local MoraClipStack g_frame_clips;

int64_t mora_host_frame_begin(int64_t window) {
    ANativeWindow *native = (ANativeWindow *)(intptr_t)window;
    if (native == NULL || g_frame_window != NULL) {
        return 0;
    }
    if (ANativeWindow_getFormat(native) != WINDOW_FORMAT_RGBA_8888 &&
        ANativeWindow_setBuffersGeometry(native, 0, 0,
                                         WINDOW_FORMAT_RGBA_8888) != 0) {
        return 0;
    }
    if (ANativeWindow_lock(native, &g_frame_buffer, NULL) != 0) {
        return 0;
    }
    if (g_frame_buffer.format != WINDOW_FORMAT_RGBA_8888 &&
        g_frame_buffer.format != WINDOW_FORMAT_RGBX_8888) {
        ANativeWindow_unlockAndPost(native);
        return 0;
    }
    g_frame_window = native;
    MoraCanvas canvas = {g_frame_buffer.bits, g_frame_buffer.stride, g_frame_buffer.width,
                         g_frame_buffer.height};
    mora_clip_reset(&g_frame_clips, &canvas);
    return 1;
}

static int frame_ready(int64_t window) {
    return g_frame_window != NULL && (int64_t)(intptr_t)g_frame_window == window;
}

static MoraCanvas frame_canvas(void) {
    return (MoraCanvas){g_frame_buffer.bits, g_frame_buffer.stride, g_frame_buffer.width,
                        g_frame_buffer.height};
}

int64_t mora_host_frame_rect_alpha(int64_t window, int64_t x, int64_t y, int64_t w,
                                   int64_t h, int64_t r, int64_t g, int64_t b,
                                   int64_t a) {
    if (!frame_ready(window)) {
        return 0;
    }
    MoraCanvas canvas = frame_canvas();
    mora_canvas_fill(&canvas, mora_clip_top(&g_frame_clips), x, y, w, h, r, g, b, a);
    return 1;
}

int64_t mora_host_frame_rect(int64_t window, int64_t x, int64_t y, int64_t w,
                             int64_t h, int64_t r, int64_t g, int64_t b) {
    return mora_host_frame_rect_alpha(window, x, y, w, h, r, g, b, 255);
}

int64_t mora_host_frame_round_rect(int64_t window, int64_t x, int64_t y, int64_t w,
                                   int64_t h, int64_t radius, int64_t r, int64_t g,
                                   int64_t b, int64_t a) {
    if (!frame_ready(window)) {
        return 0;
    }
    MoraCanvas canvas = frame_canvas();
    mora_canvas_round(&canvas, mora_clip_top(&g_frame_clips), x, y, w, h, radius, r, g, b, a);
    return 1;
}

int64_t mora_host_frame_clip_push(int64_t window, int64_t x, int64_t y, int64_t w,
                                  int64_t h) {
    return frame_ready(window) && mora_clip_push(&g_frame_clips, x, y, w, h);
}

int64_t mora_host_frame_clip_pop(int64_t window) {
    return frame_ready(window) && mora_clip_pop(&g_frame_clips);
}

// rgba points at w*h*4 straight-alpha bytes; len is checked against that size.
int64_t mora_host_frame_image(int64_t window, int64_t x, int64_t y, int64_t w, int64_t h,
                              const uint8_t *rgba, int64_t len) {
    if (!frame_ready(window)) {
        return 0;
    }
    MoraCanvas canvas = frame_canvas();
    return mora_canvas_image(&canvas, mora_clip_top(&g_frame_clips), x, y, w, h, rgba, len);
}

int64_t mora_host_frame_end(int64_t window) {
    if (g_frame_window == NULL || (int64_t)(intptr_t)g_frame_window != window) {
        return 0;
    }
    ANativeWindow_unlockAndPost(g_frame_window);
    g_frame_window = NULL;
    return 1;
}

// Frame ticks reach .mr as MORA_APP_CMD_FRAME, like TextChanged does.
static _Thread_local int g_frame_pending;
static _Thread_local int g_resumed;
static _Thread_local int64_t g_frame_time_ns;

static void on_frame(long frame_time_nanos, void *data) {
    (void)data;
    g_frame_pending = 0;
    g_frame_time_ns = (int64_t)frame_time_nanos;
    if (g_app == NULL || g_app->window == NULL || g_app->destroyRequested || !g_resumed) {
        return;
    }
    mora_android_command(MORA_APP_CMD_FRAME, (int64_t)(intptr_t)g_app->window);
}

// Requests one tick at the next vsync; call again from each Frame command to keep going.
// Returns 0 when paused, windowless or without a choreographer.
int64_t mora_host_request_frame(void) {
    if (g_app == NULL || g_app->window == NULL || !g_resumed) {
        return 0;
    }
    if (g_frame_pending) {
        return 1;
    }
    AChoreographer *choreographer = AChoreographer_getInstance();
    if (choreographer == NULL) {
        return 0;
    }
    AChoreographer_postFrameCallback(choreographer, on_frame, NULL);
    g_frame_pending = 1;
    return 1;
}

int64_t mora_host_frame_time(void) {
    return g_frame_time_ns;
}

static void on_app_cmd(struct android_app *app, int32_t cmd) {
    if (cmd == APP_CMD_RESUME) {
        g_resumed = 1;
    } else if (cmd == APP_CMD_PAUSE) {
        g_resumed = 0;
    }
    mora_android_command(cmd, (int64_t)(intptr_t)app->window);
}

static int32_t on_input(struct android_app *app, AInputEvent *event) {
    int32_t type = AInputEvent_getType(event);
    int64_t window = (int64_t)(intptr_t)app->window;
    if (type == AINPUT_EVENT_TYPE_MOTION) {
        int32_t action = AMotionEvent_getAction(event) & AMOTION_EVENT_ACTION_MASK;
        mora_android_input(type, action, (int64_t)AMotionEvent_getX(event, 0),
                           (int64_t)AMotionEvent_getY(event, 0), 0, window);
        return 1;
    }
    if (type == AINPUT_EVENT_TYPE_KEY) {
        int32_t key_action = AKeyEvent_getAction(event);
        bool editing = mora_ime_is_editing();
        if (!editing && key_action == AKEY_EVENT_ACTION_DOWN) {
            int32_t cp = key_to_codepoint(AKeyEvent_getKeyCode(event),
                                          AKeyEvent_getMetaState(event));
            if (cp > 0) {
                mora_android_text(cp, window);
            }
        }
        mora_android_input(type, key_action, 0, 0,
                           AKeyEvent_getKeyCode(event), window);
        return !editing;
    }
    return 0;
}

void android_main(struct android_app *app) {
    app_dummy();
    g_app = app;
    mora_ime_bind(app);
    app->onAppCmd = on_app_cmd;
    app->onInputEvent = on_input;
    mora_android_start();

    while (!app->destroyRequested) {
        struct android_poll_source *source = NULL;
        int ready = ALooper_pollOnce(-1, NULL, NULL, (void **)&source);
        if (ready == ALOOPER_POLL_ERROR) {
            __android_log_write(ANDROID_LOG_ERROR, "MoraNative", "Android looper failed");
            break;
        }
        if (mora_ime_take_text(g_text, &g_text_len)) {
            mora_android_command(MORA_APP_CMD_TEXT_CHANGED, (int64_t)(intptr_t)app->window);
        }
        if (mora_permission_dispatch()) {
            mora_android_command(MORA_APP_CMD_PERMISSION_RESULT, (int64_t)(intptr_t)app->window);
        }
        if (ready >= 0 && source != NULL) {
            source->process(app, source);
        }
    }
    mora_ime_unbind(app);
    g_app = NULL;
}

#define MORA_FONT_SLOTS 4
#define MORA_FONT_MAX_BYTES (32 * 1024 * 1024)
static MoraFont g_fonts[MORA_FONT_SLOTS];
static char *g_font_paths[MORA_FONT_SLOTS];
static int g_font_count;

static MoraFont *font_at(int64_t handle) {
    return handle >= 1 && handle <= g_font_count ? &g_fonts[handle - 1] : NULL;
}

// Returns a font handle (1 or more) or 0. Loading the same path again returns the same handle.
int64_t mora_host_font_load(const char *path) {
    if (!path) {
        return 0;
    }
    for (int i = 0; i < g_font_count; i++) {
        if (strcmp(g_font_paths[i], path) == 0) {
            return i + 1;
        }
    }
    if (g_font_count >= MORA_FONT_SLOTS) {
        return 0;
    }
    FILE *file = fopen(path, "rb");
    if (!file) {
        return 0;
    }
    fseek(file, 0, SEEK_END);
    long len = ftell(file);
    fseek(file, 0, SEEK_SET);
    unsigned char *data = len > 0 && len <= MORA_FONT_MAX_BYTES ? malloc((size_t)len) : NULL;
    if (data && fread(data, 1, (size_t)len, file) != (size_t)len) {
        free(data);
        data = NULL;
    }
    fclose(file);
    if (!data) {
        return 0;
    }
    char *copy = strdup(path);
    if (!copy || !mora_font_init(&g_fonts[g_font_count], data)) {
        free(copy);
        free(data);
        return 0;
    }
    g_font_paths[g_font_count] = copy;
    return ++g_font_count;
}

int64_t mora_host_text_width(int64_t font, int64_t px, const char *text) {
    MoraFont *f = font_at(font);
    return f && text && px > 0 ? mora_font_width(f, px, text) : 0;
}

int64_t mora_host_text_line_height(int64_t font, int64_t px) {
    MoraFont *f = font_at(font);
    return f && px > 0 ? mora_font_line_height(f, px) : 0;
}

int64_t mora_host_frame_text(int64_t window, int64_t font, int64_t px, int64_t x, int64_t y,
                             const char *text, int64_t r, int64_t g, int64_t b, int64_t a) {
    MoraFont *f = font_at(font);
    if (!f || !text || px <= 0 || !frame_ready(window)) {
        return 0;
    }
    MoraCanvas canvas = frame_canvas();
    mora_font_draw(&canvas, mora_clip_top(&g_frame_clips), f, px, x, y, text, mora_clamp255(r),
                   mora_clamp255(g), mora_clamp255(b), mora_clamp255(a));
    return 1;
}

#define MORA_IMAGE_SLOTS 16
static MoraImage g_images[MORA_IMAGE_SLOTS];

static MoraImage *image_at(int64_t handle) {
    return handle >= 1 && handle <= MORA_IMAGE_SLOTS && g_images[handle - 1].rgba
               ? &g_images[handle - 1]
               : NULL;
}

// Decodes PNG or JPEG bytes. Returns an image handle (1 or more) or 0 when the bytes are not an
// image or all 16 slots are taken.
int64_t mora_host_image_decode(const uint8_t *data, int64_t len) {
    for (int i = 0; i < MORA_IMAGE_SLOTS; i++) {
        if (!g_images[i].rgba) {
            return mora_image_decode(data, len, &g_images[i]) ? i + 1 : 0;
        }
    }
    return 0;
}

// Width in the high 32 bits, height in the low 32; 0 for an unknown handle.
int64_t mora_host_image_size(int64_t handle) {
    MoraImage *img = image_at(handle);
    return img ? (img->width << 32) | img->height : 0;
}

int64_t mora_host_image_free(int64_t handle) {
    MoraImage *img = image_at(handle);
    if (!img) {
        return 0;
    }
    mora_image_free(img);
    return 1;
}

int64_t mora_host_frame_image_scaled(int64_t window, int64_t handle, int64_t x, int64_t y,
                                     int64_t w, int64_t h) {
    MoraImage *img = image_at(handle);
    if (!img || !frame_ready(window)) {
        return 0;
    }
    MoraCanvas canvas = frame_canvas();
    return mora_canvas_image_scaled(&canvas, mora_clip_top(&g_frame_clips), x, y, w, h, img);
}
