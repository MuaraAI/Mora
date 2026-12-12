// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Android foundation level 2: NativeActivity + native_app_glue forward the
// process entry, lifecycle commands, window surface, and input events into
// the .mr library. No app Java/Kotlin.
#include <android/input.h>
#include <android/log.h>
#include <android/native_window.h>
#include <android_native_app_glue.h>
#include <stdint.h>

extern void mora_android_start(void);
extern void mora_android_command(int64_t cmd, int64_t window);
extern void mora_android_input(int64_t kind, int64_t action, int64_t x,
                               int64_t y, int64_t code, int64_t window);

int64_t mora_host_log(const char *message) {
    __android_log_print(ANDROID_LOG_INFO, "MoraNative", "%s",
                        message ? message : "(null)");
    return 1;
}

int64_t mora_host_window_size(int64_t window) {
    ANativeWindow *native = (ANativeWindow *)(intptr_t)window;
    if (native == NULL) {
        return 0;
    }
    return ((int64_t)ANativeWindow_getWidth(native) << 32) |
           (int64_t)ANativeWindow_getHeight(native);
}

static ANativeWindow *g_frame_window = NULL;
static ANativeWindow_Buffer g_frame_buffer;

int64_t mora_host_frame_begin(int64_t window) {
    ANativeWindow *native = (ANativeWindow *)(intptr_t)window;
    if (native == NULL || g_frame_window != NULL) {
        return 0;
    }
    if (ANativeWindow_lock(native, &g_frame_buffer, NULL) != 0) {
        return 0;
    }
    g_frame_window = native;
    return 1;
}

int64_t mora_host_frame_rect(int64_t window, int64_t x, int64_t y, int64_t w,
                             int64_t h, int64_t r, int64_t g, int64_t b) {
    if (g_frame_window == NULL || (int64_t)(intptr_t)g_frame_window != window) {
        return 0;
    }
    int64_t x0 = x < 0 ? 0 : x;
    int64_t y0 = y < 0 ? 0 : y;
    int64_t x1 = x + w;
    int64_t y1 = y + h;
    if (x1 > g_frame_buffer.width) {
        x1 = g_frame_buffer.width;
    }
    if (y1 > g_frame_buffer.height) {
        y1 = g_frame_buffer.height;
    }
    uint32_t color = 0xFF000000u | ((uint32_t)b << 16) | ((uint32_t)g << 8) |
                     (uint32_t)r;
    uint32_t *pixels = (uint32_t *)g_frame_buffer.bits;
    for (int64_t py = y0; py < y1; py++) {
        for (int64_t px = x0; px < x1; px++) {
            pixels[py * g_frame_buffer.stride + px] = color;
        }
    }
    return 1;
}

int64_t mora_host_frame_end(int64_t window) {
    if (g_frame_window == NULL || (int64_t)(intptr_t)g_frame_window != window) {
        return 0;
    }
    ANativeWindow_unlockAndPost(g_frame_window);
    g_frame_window = NULL;
    return 1;
}

static void on_app_cmd(struct android_app *app, int32_t cmd) {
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
        mora_android_input(type, AKeyEvent_getAction(event), 0, 0,
                           AKeyEvent_getKeyCode(event), window);
        return 1;
    }
    return 0;
}

void android_main(struct android_app *app) {
    app_dummy();
    app->onAppCmd = on_app_cmd;
    app->onInputEvent = on_input;
    mora_android_start();

    while (!app->destroyRequested) {
        int events = 0;
        struct android_poll_source *source = NULL;
        while (ALooper_pollOnce(0, NULL, &events, (void **)&source) >= 0) {
            if (source != NULL) {
                source->process(app, source);
            }
            if (app->destroyRequested) {
                break;
            }
        }
    }
}
