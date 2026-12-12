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
                               int64_t y, int64_t code);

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

int64_t mora_host_fill(int64_t window, int64_t r, int64_t g, int64_t b) {
    ANativeWindow *native = (ANativeWindow *)(intptr_t)window;
    if (native == NULL) {
        return 0;
    }
    ANativeWindow_Buffer buffer;
    if (ANativeWindow_lock(native, &buffer, NULL) != 0) {
        return 0;
    }
    uint32_t color = 0xFF000000u | ((uint32_t)r << 16) | ((uint32_t)g << 8) |
                     (uint32_t)b;
    uint32_t *pixels = (uint32_t *)buffer.bits;
    for (int32_t y = 0; y < buffer.height; y++) {
        for (int32_t x = 0; x < buffer.width; x++) {
            pixels[y * buffer.stride + x] = color;
        }
    }
    ANativeWindow_unlockAndPost(native);
    return 1;
}

static void on_app_cmd(struct android_app *app, int32_t cmd) {
    mora_android_command(cmd, (int64_t)(intptr_t)app->window);
}

static int32_t on_input(struct android_app *app, AInputEvent *event) {
    (void)app;
    int32_t type = AInputEvent_getType(event);
    if (type == AINPUT_EVENT_TYPE_MOTION) {
        int32_t action = AMotionEvent_getAction(event) & AMOTION_EVENT_ACTION_MASK;
        mora_android_input(type, action, (int64_t)AMotionEvent_getX(event, 0),
                           (int64_t)AMotionEvent_getY(event, 0), 0);
        return 1;
    }
    if (type == AINPUT_EVENT_TYPE_KEY) {
        mora_android_input(type, AKeyEvent_getAction(event), 0, 0,
                           AKeyEvent_getKeyCode(event));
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
