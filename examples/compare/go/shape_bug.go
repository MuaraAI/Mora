//go:build ignore
// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

package main

import "fmt"

func matmul(a, b [][]float32) [][]float32 {
	if len(a) == 0 || len(b) == 0 || len(a[0]) != len(b) {
		panic(fmt.Sprintf("shape mismatch: [%d, %d] @ [%d, %d]", len(a), len(a[0]), len(b), len(b[0])))
	}
	out := make([][]float32, len(a))
	for i := range out {
		out[i] = make([]float32, len(b[0]))
		for k := range a[i] {
			for j := range out[i] {
				out[i][j] += a[i][k] * b[k][j]
			}
		}
	}
	return out
}

func makeMat(rows, cols int) [][]float32 {
	m := make([][]float32, rows)
	for i := range m {
		m[i] = make([]float32, cols)
	}
	return m
}

func main() {
	x := makeMat(4, 512)
	w := makeMat(256, 128)
	// Go compiles this cleanly; dimension mismatch explodes only at runtime.
	_ = matmul(x, w)
}
