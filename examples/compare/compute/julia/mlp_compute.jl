# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI

using Printf

function mlp_step(
    x::Matrix{Float32},
    w1::Matrix{Float32},
    b1::Matrix{Float32},
    w2::Matrix{Float32},
    b2::Matrix{Float32},
)
    z1 = x * w1 .+ b1
    h = z1 ./ (1.0f0 .+ exp.(-z1))
    return max.(0.0f0, h * w2 .+ b2)
end

function run_bench()::Float64
    x = fill(0.01f0, 64, 512)
    w1 = fill(0.015f0, 512, 512)
    b1 = fill(0.01f0, 1, 512)
    w2 = fill(0.012f0, 512, 256)
    b2 = fill(0.005f0, 1, 256)

    acc = 0.0
    for _ in 1:80
        out = mlp_step(x, w1, b1, w2, b2)
        acc += Float64(sum(out)) / length(out)
    end
    return acc
end

function main()
    acc = run_bench()
    println("steps=80")
    @printf("checksum=%.6f\n", acc)
end

main()
