#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI

import numpy as np


def mlp_step(
    x: np.ndarray,
    w1: np.ndarray,
    b1: np.ndarray,
    w2: np.ndarray,
    b2: np.ndarray,
) -> np.ndarray:
    z = x @ w1 + b1
    h = z / (np.float32(1.0) + np.exp(-z))
    return np.maximum(np.float32(0.0), h @ w2 + b2)


def main() -> None:
    x = np.full((64, 512), 0.01, dtype=np.float32)
    w1 = np.full((512, 512), 0.015, dtype=np.float32)
    b1 = np.full((512,), 0.01, dtype=np.float32)
    w2 = np.full((512, 256), 0.012, dtype=np.float32)
    b2 = np.full((256,), 0.005, dtype=np.float32)

    acc = 0.0
    steps = 80
    for _ in range(steps):
        out = mlp_step(x, w1, b1, w2, b2)
        acc += float(out.mean())
    print(f"steps={steps}")
    print(f"checksum={acc:.6f}")


if __name__ == "__main__":
    main()
