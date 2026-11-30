// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

function matmul(a: number[][], b: number[][]): number[][] {
  if (a.length === 0 || b.length === 0 || a[0].length !== b.length) {
    throw new Error(`shape mismatch: [${a.length}, ${a[0]?.length ?? 0}] @ [${b.length}, ${b[0]?.length ?? 0}]`);
  }
  const out: number[][] = Array.from({ length: a.length }, () => new Array<number>(b[0].length).fill(0));
  for (let i = 0; i < a.length; i++) {
    for (let k = 0; k < a[i].length; k++) {
      for (let j = 0; j < out[i].length; j++) {
        out[i][j] += a[i][k] * b[k][j];
      }
    }
  }
  return out;
}

function makeMat(rows: number, cols: number): number[][] {
  return Array.from({ length: rows }, () => new Array<number>(cols).fill(0));
}

const x: number[][] = makeMat(4, 512);
const w: number[][] = makeMat(256, 128);
// Node syntax check / TypeScript passes cleanly; dimension mismatch fails at runtime.
matmul(x, w);
