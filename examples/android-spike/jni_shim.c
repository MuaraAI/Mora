// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
// JNI boundary for the Android host spike.
// ABI rules exercised: i64 in/out, no pointers escaping, bounded calls,
// caller-owned buffers only (none here), and release by the host thread.
#include <jni.h>
#include <stdint.h>

extern int64_t mora_abi_add(int64_t a, int64_t b);
extern int64_t mora_abi_checksum_chunk(int64_t start, int64_t end);
extern int64_t mora_abi_work_slice(int64_t start, int64_t count, int64_t deadline_ms);

JNIEXPORT jlong JNICALL
Java_ai_muara_spike_MainActivity_nativeAdd(JNIEnv *env, jobject self, jlong a, jlong b) {
    (void)env;
    (void)self;
    return (jlong)mora_abi_add((int64_t)a, (int64_t)b);
}

JNIEXPORT jlong JNICALL
Java_ai_muara_spike_MainActivity_nativeChecksumChunk(JNIEnv *env, jobject self, jlong start, jlong end) {
    (void)env;
    (void)self;
    return (jlong)mora_abi_checksum_chunk((int64_t)start, (int64_t)end);
}

JNIEXPORT jlong JNICALL
Java_ai_muara_spike_MainActivity_nativeWorkSlice(JNIEnv *env, jobject self, jlong start, jlong count, jlong deadline_ms) {
    (void)env;
    (void)self;
    return (jlong)mora_abi_work_slice((int64_t)start, (int64_t)count, (int64_t)deadline_ms);
}
