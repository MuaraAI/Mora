#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI

import torch
import torch.nn.functional as F


def mlp_step(
    x: torch.Tensor,
    w1: torch.Tensor,
    b1: torch.Tensor,
    w2: torch.Tensor,
    b2: torch.Tensor,
) -> torch.Tensor:
    h = F.silu(x @ w1 + b1)
    return torch.relu(h @ w2 + b2)


def main() -> None:
    with torch.no_grad():
        x = torch.full((64, 512), 0.01, dtype=torch.float32)
        w1 = torch.full((512, 512), 0.015, dtype=torch.float32)
        b1 = torch.full((512,), 0.01, dtype=torch.float32)
        w2 = torch.full((512, 256), 0.012, dtype=torch.float32)
        b2 = torch.full((256,), 0.005, dtype=torch.float32)

        acc = 0.0
        steps = 80
        for _ in range(steps):
            out = mlp_step(x, w1, b1, w2, b2)
            acc += float(out.mean().item())
    print(f"steps={steps}")
    print(f"checksum={acc:.6f}")


if __name__ == "__main__":
    main()
