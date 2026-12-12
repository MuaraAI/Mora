// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// Minimal Android foundation: NativeActivity + native_app_glue forward the
// process entry and app commands into the .mr library. No app Java/Kotlin.
#include <android/log.h>
#include <android_native_app_glue.h>
#include <stdint.h>

extern void mora_android_start(void);
extern void mora_android_command(int64_t cmd);

int64_t mora_host_log(const char *message) {
    __android_log_print(ANDROID_LOG_INFO, "MoraNative", "%s",
                        message ? message : "(null)");
    return 1;
}

static void on_app_cmd(struct android_app *app, int32_t cmd) {
    (void)app;
    mora_android_command(cmd);
}

void android_main(struct android_app *app) {
    app_dummy();
    app->onAppCmd = on_app_cmd;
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
