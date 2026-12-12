// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! Tier A morac parity probe suite (docs/morac-parity-plan.md).
//!
//! Builds Stage 1 `morac` once via the Stage 0 Rust binary, then compiles
//! and runs one tiny program per surface item. `Pass` probes lock parity
//! that exists today; `Unsupported` probes assert the exact explicit
//! errors measured on 2026-12-11 so that porting a surface fails here
//! until the probe is deliberately flipped to `Pass`.

mod common;
#[allow(unused_imports)]
use common::*;

fn exe_file(dir: &TempDirGuard, name: &str) -> PathBuf {
    dir.file(&format!("{}{}", name, std::env::consts::EXE_SUFFIX))
}

#[derive(Clone, Copy)]
enum Expect {
    /// morac build must succeed, the binary must run, stdout must contain the marker.
    Pass(&'static str),
    /// morac build must fail with stderr/stdout containing the needle.
    Unsupported(&'static str),
    /// morac build must succeed; the binary must fail at runtime with the needle in stderr.
    RunError(&'static str),
}

struct Probe {
    name: &'static str,
    source: &'static str,
    expect: Expect,
}

const PROBES: &[Probe] = &[
    // ---- must-pass today -------------------------------------------------
    Probe {
        name: "assert_fixed_bytes",
        source: r#"fn main() {
    let data = bytes.from_list([1, 0, 2, 0, 3, 0, 0, 0])
    assert(bytes.read_u16_le(data, 0) == 1, "little-endian u16")
    assert(bytes.read_u16_be(data, 0) == 256, "big-endian u16")
    assert(bytes.read_u32_le(data, 4) == 3, "little-endian u32")
    let encoded = bytes.write_u16_le(513)
    assert(bytes.read_u16_le(encoded, 0) == 513, "write/read u16")
    assert_eq(bytes.read_u8(data, 2), 2)
    assert_near(1.0001, 1.0, 0.001)
    print("native_path_ok")
}
"#,
        expect: Expect::Pass("native_path_ok"),
    },
    Probe {
        name: "tensor_assert_eq",
        source: r#"fn main() {
    assert_eq(ones(2, 2), ones(2, 2))
    assert_eq(zeros(3), zeros(3))
    print("tensor_ok")
}
"#,
        expect: Expect::Pass("tensor_ok"),
    },
    Probe {
        name: "tensor_concat_builtin",
        source: r#"fn main() {
    assert_eq(concat(ones(1, 2), ones(1, 2), 0), ones(2, 2))
    assert_eq(concat(zeros(2, 1), zeros(2, 1), 1), zeros(2, 2))
    let c = concat(ones(2, 3), zeros(2, 3), 1)
    assert_eq(c.shape, [2, 6])
    print("concat_ok")
}
"#,
        expect: Expect::Pass("concat_ok"),
    },
    Probe {
        name: "collections",
        source: r#"fn main() {
    assert(str.contains("hello mora world", "mora"))
    print(str.split("hello mora world", " ").len())
    var xs = [1, 2, 3]
    xs.push(4)
    assert_eq(xs.len(), 4)
    assert_eq(xs[3], 4)
    var m = {"a": 1}
    m["b"] = 2
    assert_eq(m["a"], 1)
    print("collections_ok")
}
"#,
        expect: Expect::Pass("collections_ok"),
    },
    Probe {
        name: "fs_write_read_rename",
        source: r#"fn main() {
    fs.write("probe_data.txt", "hello mora")
    assert_eq(fs.read("probe_data.txt"), "hello mora")
    fs.rename("probe_data.txt", "probe_data2.txt")
    assert_eq(fs.read("probe_data2.txt"), "hello mora")
    print("fs_ok")
}
"#,
        expect: Expect::Pass("fs_ok"),
    },
    Probe {
        name: "crypto_sha256_bytes",
        // Bytes and str now share the hex contract; str alignment landed with
        // Tier A item 6.
        source: r#"fn main() {
    print(crypto.sha256(bytes.from_str("abc")))
}
"#,
        expect: Expect::Pass("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
    },
    Probe {
        name: "crypto_sha256_str",
        source: r#"fn main() {
    assert_eq(crypto.sha256("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    print("sha256_str_ok")
}
"#,
        expect: Expect::Pass("sha256_str_ok"),
    },
    Probe {
        name: "crypto_keccak256",
        source: r#"fn main() {
    assert_eq(crypto.keccak256(bytes.from_str("")), "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470")
    print(crypto.keccak256(bytes.from_str("abc")))
}
"#,
        expect: Expect::Pass("4e03657aea45a94fc7d47ba826c8d667c0d1e6e33a64a036ec44f58fa12d6c45"),
    },
    Probe {
        name: "bytes_concat_method",
        source: r#"fn main() {
    let c = bytes.from_str("a").concat(bytes.from_str("b"))
    assert_eq(c.len(), 2)
    assert_eq(c.to_str(), "ab")
    print("bytes_concat_ok")
}
"#,
        expect: Expect::Pass("bytes_concat_ok"),
    },
    Probe {
        name: "bytes_base64_methods",
        source: r#"fn main() {
    let b = bytes.from_str("hi")
    assert_eq(b.to_base64(), "aGk=")
    assert_eq(b.to_base64url(), "aGk")
    print("bytes_b64_ok")
}
"#,
        expect: Expect::Pass("bytes_b64_ok"),
    },
    Probe {
        name: "bytes_varint_roundtrip",
        source: r#"fn main() {
    let b = bytes.write_varint(-12345)
    assert_eq(bytes.read_varint(b, 0), -12345)
    let l = bytes.write_varlong(1234567890123)
    assert_eq(bytes.read_varlong(l, 0), 1234567890123)
    print("bytes_var_ok")
}
"#,
        expect: Expect::Pass("bytes_var_ok"),
    },
    Probe {
        name: "bytes_from_base64",
        source: r#"fn main() {
    assert_eq(bytes.from_base64("aGk=").to_str(), "hi")
    assert_eq(bytes.from_base64url("SGVsbG8").to_str(), "Hello")
    print("bytes_from_b64_ok")
}
"#,
        expect: Expect::Pass("bytes_from_b64_ok"),
    },
    Probe {
        name: "bytes_to_list",
        source: r#"fn main() {
    let xs = bytes.from_str("AB").to_list()
    assert_eq(xs.len(), 2)
    assert_eq(xs[0], 65)
    assert_eq(xs[1], 66)
    print("bytes_to_list_ok")
}
"#,
        expect: Expect::Pass("bytes_to_list_ok"),
    },
    Probe {
        name: "time_now_ms",
        source: r#"fn main() {
    let t0 = time.now_ms()
    assert(t0 > 0)
    let t1 = time.now_ms()
    assert(t1 >= t0)
    print("time_ok")
}
"#,
        expect: Expect::Pass("time_ok"),
    },
    Probe {
        name: "f64_conversion",
        source: r#"fn main() {
    let a: f64 = f64(2.5)
    let b: f64 = f64(7) / f64(2)
    let c: f64 = f64("3.25")
    assert(a == 2.5)
    assert(b == 3.5)
    assert(c == 3.25)
    assert(a * 2.0 == 5.0)
    assert(int(b) == 3)
    assert_eq(str(a), "2.5")
    print("f64_ok")
}
"#,
        expect: Expect::Pass("f64_ok"),
    },
    Probe {
        name: "http_get_build",
        source: r#"fn main() {
    print(http.get("http://127.0.0.1:9/"))
}
"#,
        expect: Expect::RunError("gagal terhubung ke 127.0.0.1:9"),
    },
    Probe {
        name: "http_post_build",
        source: r#"fn main() {
    print(http.post("http://127.0.0.1:9/", "{\"a\":1}"))
}
"#,
        expect: Expect::RunError("gagal terhubung ke 127.0.0.1:9"),
    },
    Probe {
        name: "json_parse_tensor_literal",
        source: r#"fn main() {
    let t = json.parse("[[1.0, 2.0], [3.0, 4.0]]", f32[2, 2])
    print("json_tensor_ok")
}
"#,
        expect: Expect::Pass("json_tensor_ok"),
    },
    Probe {
        name: "math_subset",
        source: r#"fn main() {
    assert_eq(math.sqrt(16.0), 4.0)
    assert_eq(math.abs(-2.5), 2.5)
    assert_eq(math.pow(2.0, 3.0), 8.0)
    assert_eq(math.clamp(5.0, 0.0, 3.0), 3.0)
    print("math_ok")
}
"#,
        expect: Expect::Pass("math_ok"),
    },
    Probe {
        name: "fs_mmap",
        source: r#"fn main() {
    fs.write("probe_data.txt", "hello mora")
    assert_eq(fs.mmap("probe_data.txt").len(), 10)
    print("fs_mmap_ok")
}
"#,
        expect: Expect::Pass("fs_mmap_ok"),
    },
    Probe {
        name: "fs_file_size",
        source: r#"fn main() {
    fs.write("probe_data.txt", "hello mora")
    assert_eq(fs.file_size("probe_data.txt"), 10)
    print("fs_file_size_ok")
}
"#,
        expect: Expect::Pass("fs_file_size_ok"),
    },
    Probe {
        name: "json_parse_scalars",
        source: r#"fn main() {
    let raw = "3" + "7"
    assert_eq(json.parse(raw, i64), 37)
    assert_eq(json.parse("2.5", f32), 2.5)
    assert_eq(json.parse("true", bool), true)
    assert_eq(json.parse("\"hi\"", str), "hi")
    print("json_scalars_ok")
}
"#,
        expect: Expect::Pass("json_scalars_ok"),
    },
    Probe {
        name: "json_parse_tensor_dynamic",
        source: r#"fn main() {
    let raw = "[[1.0, 2.0]]" + ""
    let t = json.parse(raw, f32[1, 2])
    assert_eq(t, json.parse("[[1.0, 2.0]]", f32[1, 2]))
    assert_eq(t.shape, [1, 2])
    print("json_tensor_ok")
}
"#,
        expect: Expect::Pass("json_tensor_ok"),
    },
    Probe {
        name: "json_stringify",
        source: r#"fn main() {
    assert_eq(json.stringify(42), "42")
    assert_eq(json.stringify(true), "true")
    assert_eq(json.stringify("a\"b"), "\"a\\\"b\"")
    let t = json.parse("[[1.0, 2.0]]", f32[1, 2])
    assert_eq(json.stringify(t), "[[1,2]]")
    print("json_stringify_ok")
}
"#,
        expect: Expect::Pass("json_stringify_ok"),
    },
    Probe {
        name: "gguf_save_roundtrip",
        source: r#"fn main() {
    let t = json.parse("[[1.0, 2.0], [3.0, 4.0]]", f32[2, 2])
    gguf.save("probe.gguf", "w", t, "f32")
    let tl: f32[2, 2] = gguf.load("probe.gguf", "w")
    assert_eq(tl, t)
    assert_eq(gguf.tensors("probe.gguf").len(), 1)
    print("gguf_save_ok")
}
"#,
        expect: Expect::Pass("gguf_save_ok"),
    },
    Probe {
        name: "gguf_set_meta",
        source: r#"fn main() {
    gguf.save("probe.gguf", "w", ones(2, 2), "f32")
    gguf.set_meta("probe.gguf", "general.architecture", "mora-probe")
    assert_eq(gguf.meta("probe.gguf", "general.architecture"), "mora-probe")
    print("gguf_meta_ok")
}
"#,
        expect: Expect::Pass("gguf_meta_ok"),
    },
    Probe {
        name: "gguf_quant_roundtrip",
        source: r#"fn main() {
    let t = json.parse("[0.5, 1.0, -1.5, 2.0]", f32[4])
    gguf.save("probe_q.gguf", "half", t, "f16")
    let h: f32[4] = gguf.load("probe_q.gguf", "half")
    assert_eq(h, t)
    let q = zeros(2, 16) + 0.25
    gguf.save("probe_q.gguf", "q8", q, "q8_0")
    let ql: f32[2, 16] = gguf.load("probe_q.gguf", "q8")
    let s = sum(ql)
    assert(s > 7.9 && s < 8.1)
    print("gguf_quant_ok")
}
"#,
        expect: Expect::Pass("gguf_quant_ok"),
    },
    // ---- Tier A baseline-unsupported (flip one by one as ports land) -----
    // ---- Tier C baseline-unsupported (post-0.6.4) ------------------------
    Probe {
        name: "spawn_statement",
        source: r#"fn worker(ch: chan[i64]) {
    ch.send(42)
}
fn main() {
    let ch: chan[i64] = chan.new(i64, 1)
    let w = spawn worker(ch)
    print("spawn_ok")
}
"#,
        expect: Expect::Unsupported("expected newline"),
    },
];

#[test]
fn morac_probe_suite_matches_baseline() {
    let dir = TempDirGuard::new("morac_parity");
    let morac = exe_file(&dir, "morac_s1");
    let build = Command::new(mora_bin())
        .arg("build")
        .arg("--native")
        .arg(repo_path("compiler/src/main.mr"))
        .args(["-o"])
        .arg(&morac)
        .env("MORA_OPT", "-O0")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "stage1 morac build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let work = dir.file("work");
    fs::create_dir_all(&work).unwrap();

    let run_probe = |name: &str, src: &Path, expect: Expect| {
        let bin = exe_file(&dir, &format!("probe_{}", name));
        let out = Command::new(&morac)
            .arg("build")
            .arg(src)
            .args(["-o"])
            .arg(&bin)
            .output()
            .unwrap();
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        match expect {
            Expect::Pass(marker) => {
                assert!(
                    out.status.success(),
                    "probe {} must build under morac: {}",
                    name,
                    combined
                );
                let run = Command::new(&bin).current_dir(&work).output().unwrap();
                assert!(
                    run.status.success(),
                    "probe {} must run under morac: {}",
                    name,
                    String::from_utf8_lossy(&run.stderr)
                );
                let stdout = String::from_utf8_lossy(&run.stdout);
                assert!(
                    stdout.contains(marker),
                    "probe {} stdout {:?} missing {:?}",
                    name,
                    stdout,
                    marker
                );
            }
            Expect::Unsupported(needle) => {
                assert!(
                    !out.status.success(),
                    "probe {} unexpectedly builds under morac; flip it to must-pass: {}",
                    name,
                    combined
                );
                assert!(
                    combined.contains(needle),
                    "probe {} expected error containing {:?}, got: {}",
                    name,
                    needle,
                    combined
                );
            }
            Expect::RunError(needle) => {
                assert!(
                    out.status.success(),
                    "probe {} must build under morac: {}",
                    name,
                    combined
                );
                let run = Command::new(&bin).current_dir(&work).output().unwrap();
                assert!(
                    !run.status.success(),
                    "probe {} must fail at runtime",
                    name
                );
                let stderr = String::from_utf8_lossy(&run.stderr);
                assert!(
                    stderr.contains(needle),
                    "probe {} stderr {:?} missing {:?}",
                    name,
                    stderr,
                    needle
                );
            }
        }
    };

    for probe in PROBES {
        let src = dir.file(&format!("{}.mr", probe.name));
        fs::write(&src, probe.source).unwrap();
        run_probe(probe.name, &src, probe.expect);
    }

    // Repository examples that must keep building and running under morac.
    for (name, rel, marker) in [
        ("impl_methods", "examples/impl_methods.mr", "eval step=1 sum=24"),
        ("linear_relu", "examples/linear_relu.mr", "[4, 256]"),
    ] {
        run_probe(name, &repo_path(rel), Expect::Pass(marker));
    }
}

#[test]
fn rust_reference_rejects_morac_only_assert_ne() {
    // P0 ownership check: assert_ne exists only in compiler/src (morac).
    // The Rust reference must fail closed instead of silently compiling it.
    let dir = TempDirGuard::new("morac_only_assert_ne");
    let src = dir.file("assert_ne.mr");
    fs::write(&src, "fn main() {\n    assert_ne(1, 2)\n}\n").unwrap();
    let out = Command::new(mora_bin())
        .arg("check")
        .arg(&src)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "Rust reference unexpectedly accepted the morac-only assert_ne builtin"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("assert_ne"),
        "rejection should name assert_ne, got: {stderr}"
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn morac_shared_build_exports_c_abi() {
    let dir = TempDirGuard::new("morac_shared_abi");
    let morac = exe_file(&dir, "morac_s1");
    let build = Command::new(mora_bin())
        .args(["build", "--native", "-o"])
        .arg(&morac)
        .arg(repo_path("compiler/src/main.mr"))
        .env("MORA_OPT", "-O0")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "stage1 morac build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let src = dir.file("lib.mr");
    fs::write(
        &src,
        r#"fn add(a: i64, b: i64) -> i64 {
    return a + b
}

fn greeting() -> str {
    return "halo-morac"
}

fn tracked_scale(x: f32[3]) -> f32[3] {
    return autograd.track(x) * 2.0
}

fn make_vec() -> f32[3] {
    return ones(3)
}

fn work_slice(start: i64, count: i64, deadline_ms: i64) -> i64 {
    if count < 0 {
        return -3
    }
    var sum = 0
    var i = 0
    while i < count {
        if i % 4096 == 0 {
            if time.now_ms() > deadline_ms {
                return -2
            }
        }
        let value = start + i
        sum = sum + (value * 31 + 7) % 1009
        i = i + 1
    }
    return sum
}

fn make_list() -> list[i64] {
    return [1, 2, 3]
}
"#,
    )
    .unwrap();
    let lib = dir.file("libmora_shared.so");
    let header = dir.file("libmora_shared.h");
    let out = Command::new(&morac)
        .arg("build")
        .arg("--shared")
        .arg(&src)
        .args(["-o"])
        .arg(&lib)
        .args(["--emit-header"])
        .arg(&header)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "morac shared build failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let header_text = fs::read_to_string(&header).unwrap();
    assert!(
        header_text.contains("int64_t mora_add(int64_t p_0, int64_t p_1);"),
        "header must declare the scalar export: {header_text}"
    );
    assert!(
        header_text.contains("char * mora_greeting(void);"),
        "header must declare the string export: {header_text}"
    );
    assert!(
        header_text.contains("MoraTensor mora_tracked_scale(MoraTensor p_0);"),
        "header must declare the autograd tensor export: {header_text}"
    );
    assert!(
        header_text.contains("int64_t mora_work_slice(int64_t p_0, int64_t p_1, int64_t p_2);"),
        "header must declare the deadline export: {header_text}"
    );
    assert!(
        !header_text.contains("mora_make_list"),
        "list returns are not C ABI and must be skipped: {header_text}"
    );

    let har = dir.file("harness.c");
    fs::write(
        &har,
        r#"#include <stdio.h>
#include <string.h>
#include "libmora_shared.h"

int main(void) {
    char *s = mora_greeting();
    MoraTensor v = mora_make_vec();
    MoraTensor y = mora_tracked_scale(v);
    int ok = mora_add(19, 23) == 42
        && strcmp(s, "halo-morac") == 0
        && y.rank == 1 && y.len == 3
        && y.data[0] == 2.0f && y.data[1] == 2.0f && y.data[2] == 2.0f;
    int deadline_ok = mora_work_slice(0, 1000000, -1) == -2
        && mora_work_slice(0, -1, 9223372036854775807LL) == -3
        && mora_work_slice(0, 1000000, 9223372036854775807LL) == 503995607;
    ok = ok && deadline_ok;
    double scaled = (double)y.data[0];
    mora_free_str(s);
    mora_free_tensor(v);
    mora_free_tensor(y);
    for (int i = 0; i < 1000; i++) {
        MoraTensor vv = mora_make_vec();
        MoraTensor yy = mora_tracked_scale(vv);
        if (!(yy.rank == 1 && yy.len == 3 && yy.data[0] == 2.0f)) ok = 0;
        mora_free_tensor(vv);
        mora_free_tensor(yy);
    }
    printf("add=%lld greeting=%s scaled=%.1f\n", (long long)mora_add(19, 23),
           ok ? "halo-morac" : "bad", scaled);
    return ok ? 0 : 1;
}
"#,
    )
    .unwrap();
    let har_bin = dir.file("harness");
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let link = Command::new(cc)
        .arg("-O2")
        .arg("-I")
        .arg(&dir.path)
        .arg(&har)
        .arg(&lib)
        .arg("-Wl,-rpath")
        .arg(&dir.path)
        .args(["-lm", "-o"])
        .arg(&har_bin)
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "C harness link failed: {}",
        String::from_utf8_lossy(&link.stderr)
    );
    let run = Command::new(&har_bin).output().unwrap();
    assert!(
        run.status.success(),
        "C harness failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "add=42 greeting=halo-morac scaled=2.0"
    );

    let consumer = Command::new(repo_path("examples/abi-consumer/run.sh"))
        .env("MORA_BIN", &morac)
        .output()
        .unwrap();
    assert!(
        consumer.status.success(),
        "second consumer failed: {}{}",
        String::from_utf8_lossy(&consumer.stdout),
        String::from_utf8_lossy(&consumer.stderr)
    );
    assert!(
        String::from_utf8_lossy(&consumer.stdout)
            .contains("consumer_ok add=42 sum=503995607 timeout=-2"),
        "second consumer output: {}",
        String::from_utf8_lossy(&consumer.stdout)
    );
}
