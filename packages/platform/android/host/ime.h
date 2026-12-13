// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
#ifndef MORA_ANDROID_IME_H
#define MORA_ANDROID_IME_H

#include <android_native_app_glue.h>
#include <stdbool.h>
#include <stddef.h>

enum { MORA_TEXT_CAPACITY = 2048, MORA_APP_CMD_TEXT_CHANGED = 1000,
       MORA_APP_CMD_PERMISSION_RESULT = 1001, MORA_APP_CMD_FRAME = 1002 };

void mora_ime_bind(struct android_app *app);
void mora_ime_unbind(struct android_app *app);
bool mora_ime_is_editing(void);
bool mora_ime_take_text(char *text, size_t *len);
bool mora_permission_dispatch(void);
bool mora_ime_request(ANativeActivity *activity, const char *text, size_t len, bool multiline);

#endif
