// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
#include "ime.h"
#include <android/log.h>
#include <pthread.h>
#include <string.h>

static pthread_mutex_t ime_lock = PTHREAD_MUTEX_INITIALIZER;
typedef struct ImeSession {
    struct ImeSession *next;
    struct android_app *app;
    bool editing;
    unsigned requests;
    bool pending;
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

bool mora_ime_request(ANativeActivity *activity, const char *text, size_t len) {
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
    jmethodID request = (*env)->GetMethodID(env, type, "requestMoraIme", "([BI)V");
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
            (*env)->CallVoidMethod(env, activity->clazz, request, seed, MORA_TEXT_CAPACITY - 1);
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
