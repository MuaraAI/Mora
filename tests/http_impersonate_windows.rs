// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! `http.request_ex` with `{"impersonate": ...}` on Windows, where the library is loaded with `LoadLibrary`.
//! `GetProcAddress` does not follow DLL dependencies, so the stand-in is a complete fake of the nine libcurl
//! functions the loader needs (no network). It checks loading, the calling convention, callbacks and errors.
#![cfg(windows)]

mod common;
use common::*;

const FAKE_CURL_C: &str = r#"
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT
#endif
typedef size_t (*cb_fn)(char *, size_t, size_t, void *);
typedef struct { cb_fn wcb; void *wd; cb_fn hcb; void *hd; const char *url; } Easy;

EXPORT int curl_global_init(long flags) { (void)flags; return 0; }
EXPORT void *curl_easy_init(void) { return calloc(1, sizeof(Easy)); }
EXPORT void curl_easy_cleanup(void *h) { free(h); }
EXPORT void *curl_slist_append(void *list, const char *s) { (void)s; return list ? list : (void *)1; }
EXPORT void curl_slist_free_all(void *list) { (void)list; }
EXPORT int curl_easy_impersonate(void *h, const char *target, int default_headers) {
    (void)h;
    const char *log = getenv("SHIM_LOG");
    if (log) {
        FILE *f = fopen(log, "a");
        if (f) { fprintf(f, "%s %d\n", target, default_headers); fclose(f); }
    }
    return strcmp(target, "nope") == 0 ? 1 : 0;
}
EXPORT int curl_easy_setopt(void *h, int opt, ...) {
    Easy *e = (Easy *)h;
    va_list ap;
    va_start(ap, opt);
    switch (opt) {
        case 20011: e->wcb = va_arg(ap, cb_fn); break;
        case 10001: e->wd = va_arg(ap, void *); break;
        case 20079: e->hcb = va_arg(ap, cb_fn); break;
        case 10029: e->hd = va_arg(ap, void *); break;
        case 10002: e->url = va_arg(ap, const char *); break;
        default: break;
    }
    va_end(ap);
    return 0;
}
static void head(Easy *e, const char *line) { e->hcb((char *)line, 1, strlen(line), e->hd); }
EXPORT int curl_easy_perform(void *h) {
    Easy *e = (Easy *)h;
    head(e, "HTTP/1.1 200 OK\r\n");
    head(e, "Content-Type: text/plain\r\n");
    head(e, "X-Dup: x\r\n");
    head(e, "X-Dup: y\r\n");
    char body[512];
    snprintf(body, sizeof(body), "got:%s", e->url);
    e->wcb(body, 1, strlen(body), e->wd);
    return 0;
}
EXPORT int curl_easy_getinfo(void *h, int info, ...) {
    (void)h;
    va_list ap;
    va_start(ap, info);
    long *out = va_arg(ap, long *);
    va_end(ap);
    *out = 200;
    return 0;
}
"#;

fn build_fake(dir: &TempDirGuard) -> std::path::PathBuf {
    let c = dir.file("fake_curl.c");
    let dll = dir.file("fake_curl.dll");
    fs::write(&c, FAKE_CURL_C).unwrap();
    let out = Command::new("cl")
        .current_dir(dir.file(""))
        .args(["/nologo", "/LD", "fake_curl.c", "/Fe:fake_curl.dll"])
        .output()
        .expect("cl is needed to build the stand-in DLL");
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    dll
}

fn run(dir: &TempDirGuard, src: &str, lib: &std::path::Path, log: &std::path::Path, native: bool) -> std::process::Output {
    let file = dir.file("p.mr");
    fs::write(&file, src).unwrap();
    let mut cmd = if native {
        let exe = dir.file(&format!("p_bin{}", std::env::consts::EXE_SUFFIX));
        let build = Command::new(mora_bin()).args(["build", "--native"]).arg(&file).arg("-o").arg(&exe).output().unwrap();
        assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
        Command::new(exe)
    } else {
        let mut c = Command::new(mora_bin());
        c.arg("run").arg(&file);
        c
    };
    cmd.env("MORA_CURL_IMPERSONATE_LIB", lib).env("SHIM_LOG", log).output().unwrap()
}

#[test]
fn impersonate_loads_a_dll_and_round_trips_a_request_in_both_backends() {
    let dir = TempDirGuard::new("http_imp_win");
    let dll = build_fake(&dir);
    let src = r#"fn main() {
    let r = http.request_ex("POST", "http://fake.invalid/x", {"X-Test": "v1"}, "payload", {"impersonate": "chrome"})
    print(str(r.status) + "|" + r.body + "|" + r.header("content-type") + "|" + r.header("x-dup"))
}
"#;
    for native in [false, true] {
        let label = if native { "native" } else { "interpreter" };
        let log = dir.file(&format!("shim_{label}.log"));
        let out = run(&dir, src, &dll, &log, native);
        assert!(out.status.success(), "{label}: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "200|got:http://fake.invalid/x|text/plain|x, y", "{label}");
        let log = fs::read_to_string(&log).unwrap();
        assert!(log.lines().any(|l| l == "chrome152 1"), "{label}: {log}");
    }
}

#[test]
fn impersonate_failures_are_errors_on_windows_in_both_backends() {
    let dir = TempDirGuard::new("http_imp_win_err");
    let dll = build_fake(&dir);
    let log = dir.file("shim.log");
    let missing = dir.file("no-such-lib.dll");
    let program = |target: &str| {
        format!(
            "fn main() {{\n    let r = http.request_ex(\"GET\", \"http://fake.invalid/x\", {{}}, \"\", {{\"impersonate\": \"{target}\"}})\n    print(str(r.status))\n}}\n"
        )
    };
    for native in [false, true] {
        let label = if native { "native" } else { "interpreter" };

        let out = run(&dir, &program("nope"), &dll, &log, native);
        assert!(!out.status.success(), "{label}: unknown target");
        assert!(String::from_utf8_lossy(&out.stderr).contains("nope"), "{label}: {}", String::from_utf8_lossy(&out.stderr));

        let out = run(&dir, &program("chrome"), &missing, &log, native);
        assert!(!out.status.success(), "{label}: missing library");
        assert!(String::from_utf8_lossy(&out.stderr).contains("MORA_CURL_IMPERSONATE_LIB"), "{label}");
    }
}
