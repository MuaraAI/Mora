// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
#include "ime.h"
#include <android/log.h>
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static pthread_mutex_t ime_lock = PTHREAD_MUTEX_INITIALIZER;
typedef struct ImeSession {
    struct ImeSession *next;
    struct android_app *app;
    bool editing;
    unsigned requests;
    bool pending;
    bool permission_pending;
    int permission_next;
    int permission_result;
    size_t pending_len;
    char pending_text[MORA_TEXT_CAPACITY];
} ImeSession;

// Android callbacks have no Mora thread context. Match their Activity under the lock.
static ImeSession *ime_sessions;
static _Thread_local ImeSession session;

static ImeSession *find_session(JNIEnv *env, jobject activity) {
    for (ImeSession *entry = ime_sessions; entry != NULL; entry = entry->next) {
        if ((*env)->IsSameObject(env, activity, entry->app->activity->clazz)) {
            return entry;
        }
    }
    return NULL;
}

void mora_ime_bind(struct android_app *app) {
    pthread_mutex_lock(&ime_lock);
    session = (ImeSession){.next = ime_sessions, .app = app};
    ime_sessions = &session;
    pthread_mutex_unlock(&ime_lock);
}

void mora_ime_unbind(struct android_app *app) {
    pthread_mutex_lock(&ime_lock);
    ImeSession **entry = &ime_sessions;
    while (*entry != NULL && (*entry)->app != app) {
        entry = &(*entry)->next;
    }
    if (*entry != NULL) {
        *entry = (*entry)->next;
    }
    pthread_mutex_unlock(&ime_lock);
}

bool mora_ime_is_editing(void) {
    pthread_mutex_lock(&ime_lock);
    bool editing = session.editing || session.requests != 0 || session.pending;
    pthread_mutex_unlock(&ime_lock);
    return editing;
}

bool mora_ime_take_text(char *text, size_t *len) {
    pthread_mutex_lock(&ime_lock);
    bool changed = session.pending;
    if (changed) {
        memcpy(text, session.pending_text, session.pending_len + 1);
        *len = session.pending_len;
        session.pending = false;
    }
    pthread_mutex_unlock(&ime_lock);
    return changed;
}

JNIEXPORT void JNICALL Java_ai_muara_mora_android_MoraImeActivity_nativeImeEdit(
    JNIEnv *env, jobject activity, jbyteArray value, jboolean focused) {
    char text[MORA_TEXT_CAPACITY];
    jsize len = value == NULL ? 0 : (*env)->GetArrayLength(env, value);
    if (len >= MORA_TEXT_CAPACITY) {
        return;
    }
    if (len > 0) {
        (*env)->GetByteArrayRegion(env, value, 0, len, (jbyte *)text);
        if ((*env)->ExceptionCheck(env) || memchr(text, '\0', (size_t)len) != NULL) {
            return;
        }
    }
    text[len] = '\0';

    pthread_mutex_lock(&ime_lock);
    ImeSession *entry = find_session(env, activity);
    if (entry != NULL) {
        entry->editing = focused;
        if (value != NULL) {
            memcpy(entry->pending_text, text, (size_t)len + 1);
            entry->pending_len = (size_t)len;
            entry->pending = true;
            ALooper_wake(entry->app->looper);
        }
    }
    pthread_mutex_unlock(&ime_lock);
}

JNIEXPORT void JNICALL Java_ai_muara_mora_android_MoraImeActivity_nativeImeDone(
    JNIEnv *env, jobject activity, jboolean focused) {
    pthread_mutex_lock(&ime_lock);
    ImeSession *entry = find_session(env, activity);
    if (entry != NULL) {
        entry->editing = focused;
        if (entry->requests != 0) {
            entry->requests--;
        }
    }
    pthread_mutex_unlock(&ime_lock);
}

JNIEXPORT void JNICALL Java_ai_muara_mora_android_MoraImeActivity_nativePermissionResult(
    JNIEnv *env, jobject activity, jint result) {
    pthread_mutex_lock(&ime_lock);
    ImeSession *entry = find_session(env, activity);
    if (entry && entry->permission_pending && !entry->permission_next) {
        entry->permission_next = result;
        ALooper_wake(entry->app->looper);
    }
    pthread_mutex_unlock(&ime_lock);
}

bool mora_permission_dispatch(void) {
    pthread_mutex_lock(&ime_lock);
    bool ready = session.permission_next != 0;
    if (ready) {
        session.permission_result = session.permission_next;
        session.permission_next = 0;
        session.permission_pending = false;
    }
    pthread_mutex_unlock(&ime_lock);
    return ready;
}

static bool call_service(int operation, const char *input, char **text, int64_t *status) {
    if (!session.app) return false;
    size_t length = input ? strlen(input) : 0;
    if (length > 64 * 1024 || (operation >= 2 && (length == 0 || length > 255))) return false;
    ANativeActivity *activity = session.app->activity;
    JavaVM *vm = activity->vm;
    JNIEnv *env = NULL;
    jint state = (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6);
    bool attached = state == JNI_EDETACHED;
    if (attached) state = (*vm)->AttachCurrentThread(vm, &env, NULL);
    if (state != JNI_OK) return false;

    bool ok = false;
    jclass type = (*env)->GetObjectClass(env, activity->clazz);
    jmethodID method = type ? (*env)->GetMethodID(env, type, "moraService", "(I[B)[B") : NULL;
    jbyteArray payload = NULL;
    jbyteArray result = NULL;
    if (method) {
        if (input) {
            payload = (*env)->NewByteArray(env, (jsize)length);
            if (payload && length) {
                (*env)->SetByteArrayRegion(env, payload, 0, (jsize)length, (const jbyte *)input);
            }
        }
        if (!(*env)->ExceptionCheck(env)) {
            result = (*env)->CallObjectMethod(env, activity->clazz, method, operation, payload);
        }
    }
    if (result && !(*env)->ExceptionCheck(env)) {
        jsize size = (*env)->GetArrayLength(env, result);
        if (text && size <= 64 * 1024) {
            char *buffer = malloc((size_t)size + 1);
            if (buffer) {
                if (size) (*env)->GetByteArrayRegion(env, result, 0, size, (jbyte *)buffer);
                if (!(*env)->ExceptionCheck(env) && !memchr(buffer, 0, (size_t)size)) {
                    buffer[size] = '\0';
                    *text = buffer;
                    ok = true;
                } else {
                    free(buffer);
                }
            }
        } else if (status && size == 1) {
            jbyte value;
            (*env)->GetByteArrayRegion(env, result, 0, 1, &value);
            if (!(*env)->ExceptionCheck(env)) {
                *status = value;
                ok = true;
            }
        } else {
            ok = size == 0;
        }
    }
    if ((*env)->ExceptionCheck(env)) (*env)->ExceptionClear(env);
    (*env)->DeleteLocalRef(env, result);
    (*env)->DeleteLocalRef(env, payload);
    (*env)->DeleteLocalRef(env, type);
    if (attached) (*vm)->DetachCurrentThread(vm);
    return ok;
}

int64_t mora_host_clipboard_read(void) {
    char *text = NULL;
    if (!call_service(0, NULL, &text, NULL)) return 0;
    return (int64_t)(intptr_t)text;
}

const char *mora_host_clipboard_text(int64_t handle) {
    return (const char *)(intptr_t)handle;
}

void mora_host_clipboard_release(int64_t handle) {
    free((void *)(intptr_t)handle);
}

int64_t mora_host_clipboard_write(const char *text) {
    return call_service(1, text, NULL, NULL);
}

int64_t mora_host_permission_check(const char *permission) {
    int64_t status = 0;
    call_service(2, permission, NULL, &status);
    return status;
}

int64_t mora_host_permission_request(const char *permission) {
    pthread_mutex_lock(&ime_lock);
    bool reserved = session.app && !session.permission_pending;
    if (reserved) session.permission_pending = true;
    pthread_mutex_unlock(&ime_lock);
    if (!reserved) return 0;
    if (call_service(3, permission, NULL, NULL)) return 1;
    pthread_mutex_lock(&ime_lock);
    session.permission_pending = false;
    pthread_mutex_unlock(&ime_lock);
    return 0;
}

int64_t mora_host_permission_result(void) {
    return session.permission_result;
}

bool mora_ime_request(ANativeActivity *activity, const char *text, size_t len, bool multiline) {
    JavaVM *vm = activity->vm;
    JNIEnv *env = NULL;
    jint status = (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6);
    bool attached = status == JNI_EDETACHED;
    if (attached) {
        status = (*vm)->AttachCurrentThread(vm, &env, NULL);
    }
    if (status != JNI_OK) {
        return false;
    }

    jclass type = (*env)->GetObjectClass(env, activity->clazz);
    jmethodID request = (*env)->GetMethodID(env, type, "requestMoraIme", "([BIZ)V");
    (*env)->DeleteLocalRef(env, type);
    bool ok = true;
    if (request == NULL) {
        (*env)->ExceptionClear(env);
        if (text != NULL) {
            ANativeActivity_showSoftInput(activity, ANATIVEACTIVITY_SHOW_SOFT_INPUT_IMPLICIT);
        } else {
            ANativeActivity_hideSoftInput(activity, 0);
        }
    } else {
        char latest[MORA_TEXT_CAPACITY];
        pthread_mutex_lock(&ime_lock);
        session.requests++;
        if (text != NULL && session.pending) {
            len = session.pending_len;
            memcpy(latest, session.pending_text, len);
            text = latest;
        }
        pthread_mutex_unlock(&ime_lock);
        jbyteArray seed = text == NULL ? NULL : (*env)->NewByteArray(env, (jsize)len);
        if (seed != NULL && len > 0) {
            (*env)->SetByteArrayRegion(env, seed, 0, (jsize)len, (const jbyte *)text);
        }
        if (!(*env)->ExceptionCheck(env)) {
            (*env)->CallVoidMethod(env, activity->clazz, request, seed, MORA_TEXT_CAPACITY - 1,
                                   (jboolean)multiline);
        }
        (*env)->DeleteLocalRef(env, seed);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
            __android_log_write(ANDROID_LOG_ERROR, "MoraNative", "IME request failed");
            pthread_mutex_lock(&ime_lock);
            session.requests--;
            pthread_mutex_unlock(&ime_lock);
            ok = false;
        }
    }
    if (attached) {
        (*vm)->DetachCurrentThread(vm);
    }
    return ok;
}
