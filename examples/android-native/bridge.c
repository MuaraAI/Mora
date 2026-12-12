// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Android foundation level 2: NativeActivity + native_app_glue forward the
// process entry, lifecycle commands, window surface, and input events into
// the .mr library. No app Java/Kotlin.
#include <android/input.h>
#include <android/keycodes.h>
#include <android/log.h>
#include <android/native_window.h>
#include <android_native_app_glue.h>
#include <stdint.h>

extern void mora_android_start(void);
extern void mora_android_command(int64_t cmd, int64_t window);
extern void mora_android_input(int64_t kind, int64_t action, int64_t x,
                               int64_t y, int64_t code, int64_t window);
extern void mora_android_text(int64_t codepoint, int64_t window);

static struct android_app *g_app = NULL;
static int64_t g_slots[16];
static char g_text[256];
static size_t g_text_len = 0;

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

static void append_utf8(int64_t codepoint) {
    uint32_t cp = (uint32_t)codepoint;
    if (g_text_len + 4 >= sizeof(g_text)) {
        return;
    }
    if (cp < 0x80) {
        g_text[g_text_len++] = (char)cp;
    } else if (cp < 0x800) {
        g_text[g_text_len++] = (char)(0xC0 | (cp >> 6));
        g_text[g_text_len++] = (char)(0x80 | (cp & 0x3F));
    } else {
        g_text[g_text_len++] = (char)(0xE0 | (cp >> 12));
        g_text[g_text_len++] = (char)(0x80 | ((cp >> 6) & 0x3F));
        g_text[g_text_len++] = (char)(0x80 | (cp & 0x3F));
    }
    g_text[g_text_len] = '\0';
}

int64_t mora_host_text_append(int64_t codepoint) {
    append_utf8(codepoint);
    return 1;
}

const char *mora_host_text_get(void) {
    return g_text;
}

int64_t mora_host_text_clear(void) {
    g_text_len = 0;
    g_text[0] = '\0';
    return 1;
}

int64_t mora_host_text_backspace(void) {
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

int64_t mora_host_show_keyboard(int64_t window) {
    (void)window;
    if (g_app != NULL && g_app->activity != NULL) {
        ANativeActivity_showSoftInput(g_app->activity, ANATIVEACTIVITY_SHOW_SOFT_INPUT_IMPLICIT);
        return 1;
    }
    return 0;
}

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
        int32_t key_action = AKeyEvent_getAction(event);
        if (key_action == AKEY_EVENT_ACTION_DOWN) {
            int32_t cp = key_to_codepoint(AKeyEvent_getKeyCode(event),
                                          AKeyEvent_getMetaState(event));
            if (cp > 0) {
                mora_android_text(cp, window);
            }
        }
        mora_android_input(type, key_action, 0, 0,
                           AKeyEvent_getKeyCode(event), window);
        return 1;
    }
    return 0;
}

void android_main(struct android_app *app) {
    app_dummy();
    g_app = app;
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
