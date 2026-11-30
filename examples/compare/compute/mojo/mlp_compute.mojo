# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI

from std.math import exp
from std.sys.info import simd_width_of

comptime BATCH: Int = 64
comptime IN_DIM: Int = 512
comptime HID_DIM: Int = 512
comptime OUT_DIM: Int = 256
comptime STEPS: Int = 80
comptime W: Int = simd_width_of[DType.float32]()


def matmul_bias_silu(
    x: List[Float32],
    w: List[Float32],
    b: List[Float32],
    mut out: List[Float32],
):
    var xp = x.unsafe_ptr()
    var wp = w.unsafe_ptr()
    var bp = b.unsafe_ptr()
    var op = out.unsafe_ptr()

    for i in range(BATCH):
        var out_base = i * HID_DIM
        var j = 0
        while j + W <= HID_DIM:
            op.unsafe_store(out_base + j, bp.unsafe_load[width=W](j))
            j += W

        var x_base = i * IN_DIM
        for k in range(IN_DIM):
            var xv = SIMD[DType.float32, W](xp.unsafe_load(x_base + k))
            var w_base = k * HID_DIM
            j = 0
            while j + W <= HID_DIM:
                var cur = op.unsafe_load[width=W](out_base + j)
                var wv = wp.unsafe_load[width=W](w_base + j)
                op.unsafe_store(out_base + j, cur + xv * wv)
                j += W

        j = 0
        while j + W <= HID_DIM:
            var z = op.unsafe_load[width=W](out_base + j)
            op.unsafe_store(out_base + j, z / (SIMD[DType.float32, W](1.0) + exp(-z)))
            j += W


def matmul_bias_relu(
    x: List[Float32],
    w: List[Float32],
    b: List[Float32],
    mut out: List[Float32],
):
    var xp = x.unsafe_ptr()
    var wp = w.unsafe_ptr()
    var bp = b.unsafe_ptr()
    var op = out.unsafe_ptr()
    var zero = SIMD[DType.float32, W](0.0)

    for i in range(BATCH):
        var out_base = i * OUT_DIM
        var j = 0
        while j + W <= OUT_DIM:
            op.unsafe_store(out_base + j, bp.unsafe_load[width=W](j))
            j += W

        var x_base = i * HID_DIM
        for k in range(HID_DIM):
            var xv = SIMD[DType.float32, W](xp.unsafe_load(x_base + k))
            var w_base = k * OUT_DIM
            j = 0
            while j + W <= OUT_DIM:
                var cur = op.unsafe_load[width=W](out_base + j)
                var wv = wp.unsafe_load[width=W](w_base + j)
                op.unsafe_store(out_base + j, cur + xv * wv)
                j += W

        j = 0
        while j + W <= OUT_DIM:
            var z = op.unsafe_load[width=W](out_base + j)
            op.unsafe_store(out_base + j, z.lt(zero).select(zero, z))
            j += W


def mean_tensor(arr: List[Float32]) -> Float64:
    var p = arr.unsafe_ptr()
    var n = len(arr)
    var vsum = SIMD[DType.float32, W](0.0)
    var i = 0
    while i + W <= n:
        vsum += p.unsafe_load[width=W](i)
        i += W
    var total = Float64(vsum.reduce_add())
    while i < n:
        total += Float64(p.unsafe_load(i))
        i += 1
    return total / Float64(n)


def main():
    var x = List[Float32](length=BATCH * IN_DIM, fill=Float32(0.01))
    var w1 = List[Float32](length=IN_DIM * HID_DIM, fill=Float32(0.015))
    var b1 = List[Float32](length=HID_DIM, fill=Float32(0.01))
    var w2 = List[Float32](length=HID_DIM * OUT_DIM, fill=Float32(0.012))
    var b2 = List[Float32](length=OUT_DIM, fill=Float32(0.005))
    var h = List[Float32](length=BATCH * HID_DIM, fill=Float32(0.0))
    var out = List[Float32](length=BATCH * OUT_DIM, fill=Float32(0.0))

    var acc: Float64 = 0.0
    for _ in range(STEPS):
        matmul_bias_silu(x, w1, b1, h)
        matmul_bias_relu(h, w2, b2, out)
        acc += mean_tensor(out)

    print("steps=" + String(STEPS))
    print("checksum=" + String(acc))
