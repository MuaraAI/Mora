// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::{fs, mora_bin, Command, TempDirGuard};

#[test]
fn transformer_gradients_match_across_runtimes() {
    let dir = TempDirGuard::new("vm_transformer_grad");
    let source = dir.file("grad.mr");
    let native = dir.file(if cfg!(windows) { "grad.exe" } else { "grad" });
    fs::write(
        &source,
        r#"fn main() {
    autograd.reset()
    var table: f32[3, 2] = ones(3, 2)
    var weight: f32[2] = concat(ones(1), ones(1) * 2.0, 0)
    table = autograd.track(table)
    weight = autograd.track(weight)
    let a = reshape(embed(table, 0), 1, 2)
    let b = reshape(embed(table, 1), 1, 2)
    let seq = concat(a, b * 2.0, 0)
    let norm = rmsnorm(seq, weight, 0.00001)
    let out = causal_attention(norm, norm, norm)
    let loss = sum(out) + sum(l2_norm(out)) + math.sqrt(l2_norm(weight))
    autograd.backward(loss)
    let gt = autograd.grad(table)
    let gw = autograd.grad(weight)
    let first = concat(ones(1), zeros(1), 0)
    let second = concat(zeros(1), ones(1), 0)
    print(sum(embed(gt, 0) * first))
    print(sum(embed(gt, 0) * second))
    print(sum(embed(gt, 1) * first))
    print(sum(embed(gt, 1) * second))
    print(sum(embed(gt, 2) * first))
    print(sum(embed(gt, 2) * second))
    print(sum(gw * first))
    print(sum(gw * second))
    autograd.reset()
    var q: f32[2, 2] = concat(ones(1, 2), ones(1, 2) * 2.0, 0)
    var k: f32[2, 2] = concat(ones(1, 2), ones(1, 2) * 3.0, 0)
    var v: f32[2, 2] = concat(ones(1, 2), ones(1, 2) * 4.0, 0)
    q = autograd.track(q)
    k = autograd.track(k)
    v = autograd.track(v)
    autograd.backward(sum(causal_attention(q, k, v)))
    let gq = autograd.grad(q)
    let gk = autograd.grad(k)
    let gv = autograd.grad(v)
    print(sum(embed(gq, 0) * first))
    print(sum(embed(gq, 0) * second))
    print(sum(embed(gq, 1) * first))
    print(sum(embed(gq, 1) * second))
    print(sum(embed(gk, 0) * first))
    print(sum(embed(gk, 0) * second))
    print(sum(embed(gk, 1) * first))
    print(sum(embed(gk, 1) * second))
    print(sum(embed(gv, 0) * first))
    print(sum(embed(gv, 0) * second))
    print(sum(embed(gv, 1) * first))
    print(sum(embed(gv, 1) * second))
}
"#,
    )
    .unwrap();
    let mut reference: Option<Vec<f32>> = None;
    for args in [&["run"][..], &["run", "--vm"][..]] {
        let out = Command::new(mora_bin())
            .args(args)
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let values = parse_gradients(&out.stdout);
        assert_expected_gradients(&values);
        if let Some(expected) = &reference {
            assert_gradients_close(expected, &values);
        } else {
            reference = Some(values);
        }
    }
    let build = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&source)
        .arg("-o")
        .arg(&native)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "native build: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let out = Command::new(&native).output().unwrap();
    assert!(
        out.status.success(),
        "native run: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let values = parse_gradients(&out.stdout);
    assert_expected_gradients(&values);
    assert_gradients_close(reference.as_ref().unwrap(), &values);
}

fn parse_gradients(stdout: &[u8]) -> Vec<f32> {
    let text = std::str::from_utf8(stdout).unwrap();
    let values: Vec<f32> = text.lines().map(|line| line.parse().unwrap()).collect();
    assert_eq!(values.len(), 20, "unexpected output: {text}");
    assert!(values.iter().all(|value| value.is_finite()), "{values:?}");
    values
}

fn assert_expected_gradients(values: &[f32]) {
    // The final embedding row was never selected.
    assert_gradients_close(&[0.0, 0.0], &values[4..6]);

    // The second attention row has scores [2*sqrt(2), 6*sqrt(2)].
    let p = 1.0 / (1.0 + (-4.0_f32 * 2.0_f32.sqrt()).exp());
    let d = 12.0 / 2.0_f32.sqrt() * p * (1.0 - p);
    assert_gradients_close(&[0.0, 0.0, d, d], &values[8..12]);
    assert_gradients_close(&[-d, -d, d, d], &values[12..16]);
    assert_gradients_close(&[2.0 - p, 2.0 - p, p, p], &values[16..20]);
}

fn assert_gradients_close(expected: &[f32], actual: &[f32]) {
    assert_eq!(
        expected.len(),
        actual.len(),
        "gradient component count differs"
    );
    for (index, (expected, actual)) in expected.iter().zip(actual).enumerate() {
        assert!(
            (expected - actual).abs() < 1e-4,
            "gradient component {index}: expected {expected}, got {actual}"
        );
    }
}
