// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum {
    BATCH = 64,
    IN_DIM = 512,
    HID_DIM = 512,
    OUT_DIM = 256,
    STEPS = 80
};

static void matmul_bias_silu(
    const float * restrict x,
    const float * restrict w,
    const float * restrict b,
    float * restrict out
) {
    for (int i = 0; i < BATCH; i++) {
        float *row_out = &out[i * HID_DIM];
        memcpy(row_out, b, (size_t)HID_DIM * sizeof(float));
        const float *row_x = &x[i * IN_DIM];
        for (int k = 0; k < IN_DIM; k++) {
            float xv = row_x[k];
            const float *row_w = &w[k * HID_DIM];
            for (int j = 0; j < HID_DIM; j++) {
                row_out[j] += xv * row_w[j];
            }
        }
        for (int j = 0; j < HID_DIM; j++) {
            float z = row_out[j];
            row_out[j] = z / (1.0f + expf(-z));
        }
    }
}

static void matmul_bias_relu(
    const float * restrict x,
    const float * restrict w,
    const float * restrict b,
    float * restrict out
) {
    for (int i = 0; i < BATCH; i++) {
        float *row_out = &out[i * OUT_DIM];
        memcpy(row_out, b, (size_t)OUT_DIM * sizeof(float));
        const float *row_x = &x[i * HID_DIM];
        for (int k = 0; k < HID_DIM; k++) {
            float xv = row_x[k];
            const float *row_w = &w[k * OUT_DIM];
            for (int j = 0; j < OUT_DIM; j++) {
                row_out[j] += xv * row_w[j];
            }
        }
        for (int j = 0; j < OUT_DIM; j++) {
            if (row_out[j] < 0.0f) {
                row_out[j] = 0.0f;
            }
        }
    }
}

static double mean_tensor(const float *arr, size_t n) {
    double sum = 0.0;
    for (size_t i = 0; i < n; i++) {
        sum += (double)arr[i];
    }
    return sum / (double)n;
}

int main(void) {
    float *x = (float *)malloc((size_t)BATCH * IN_DIM * sizeof(float));
    float *w1 = (float *)malloc((size_t)IN_DIM * HID_DIM * sizeof(float));
    float *b1 = (float *)malloc((size_t)HID_DIM * sizeof(float));
    float *w2 = (float *)malloc((size_t)HID_DIM * OUT_DIM * sizeof(float));
    float *b2 = (float *)malloc((size_t)OUT_DIM * sizeof(float));
    float *h = (float *)malloc((size_t)BATCH * HID_DIM * sizeof(float));
    float *out = (float *)malloc((size_t)BATCH * OUT_DIM * sizeof(float));

    if (!x || !w1 || !b1 || !w2 || !b2 || !h || !out) {
        fprintf(stderr, "allocation failed\n");
        return 1;
    }

    for (size_t i = 0; i < (size_t)BATCH * IN_DIM; i++) x[i] = 0.01f;
    for (size_t i = 0; i < (size_t)IN_DIM * HID_DIM; i++) w1[i] = 0.015f;
    for (size_t i = 0; i < (size_t)HID_DIM; i++) b1[i] = 0.01f;
    for (size_t i = 0; i < (size_t)HID_DIM * OUT_DIM; i++) w2[i] = 0.012f;
    for (size_t i = 0; i < (size_t)OUT_DIM; i++) b2[i] = 0.005f;

    double acc = 0.0;
    for (int step = 0; step < STEPS; step++) {
        matmul_bias_silu(x, w1, b1, h);
        matmul_bias_relu(h, w2, b2, out);
        acc += mean_tensor(out, (size_t)BATCH * OUT_DIM);
    }

    printf("steps=%d\n", STEPS);
    printf("checksum=%.6f\n", acc);

    free(x);
    free(w1);
    free(b1);
    free(w2);
    free(b2);
    free(h);
    free(out);
    return 0;
}
