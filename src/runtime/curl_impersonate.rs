// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

//! `http.request_ex` with `{"impersonate": "<target>"}`: the request goes through libcurl-impersonate,
//! loaded with `dlopen` (`LoadLibrary` on Windows), so the TLS and HTTP/2 fingerprint is the browser's. The library is never
//! bundled and never replaced by another client: if it is missing the call fails.

use std::collections::BTreeMap;

use crate::diagnostic::RuntimeError;
use crate::value::HttpResponse;

use super::http_wire::{fold_header_value, validate_http_header_pair, validate_http_method};
use super::redact_secrets;

/// What `impersonate: "chrome"` means. Bump with the libcurl-impersonate release that ships a newer target.
const CHROME_ALIAS: &str = "chrome152";
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

pub struct ImpersonateRequest {
    pub target: String,
    pub follow_redirects: bool,
    pub proxy: Option<String>,
    pub timeout_ms: Option<u64>,
    pub ca_bundle: Option<String>,
}

pub async fn http_request_impersonate(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    opts: ImpersonateRequest,
) -> Result<HttpResponse, RuntimeError> {
    let method = validate_http_method(method)?;
    let mut secrets = Vec::new();
    for (k, v) in headers {
        let (vk, vv) = validate_http_header_pair(k, v)?;
        if matches!(
            vk.to_ascii_lowercase().as_str(),
            "authorization" | "proxy-authorization" | "x-api-key" | "cookie"
        ) && !vv.is_empty()
        {
            secrets.push(vv);
        }
    }
    let (url, headers, body) = (url.to_string(), headers.to_vec(), body.map(str::to_string));
    tokio::task::spawn_blocking(move || imp::perform(&method, &url, &headers, body.as_deref(), &opts))
        .await
        .map_err(|e| RuntimeError::new("http", format!("impersonate: worker gagal: {}", e)))?
        .map_err(|mut e| {
            e.message = redact_secrets(&e.message, &secrets);
            e
        })
}

fn resolve_target(target: &str) -> &str {
    if target.eq_ignore_ascii_case("chrome") {
        CHROME_ALIAS
    } else {
        target
    }
}

mod imp {
    use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
    use std::sync::OnceLock;

    use super::*;

    #[cfg(unix)]
    extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    #[cfg(unix)]
    const RTLD_LAZY: c_int = 1;
    #[cfg(unix)]
    unsafe fn dl_open(name: *const c_char) -> *mut c_void {
        dlopen(name, RTLD_LAZY)
    }
    #[cfg(unix)]
    unsafe fn dl_sym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
        dlsym(handle, name)
    }

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    #[cfg(windows)]
    unsafe fn dl_open(name: *const c_char) -> *mut c_void {
        LoadLibraryA(name)
    }
    #[cfg(windows)]
    unsafe fn dl_sym(handle: *mut c_void, name: *const c_char) -> *mut c_void {
        GetProcAddress(handle, name)
    }

    const LIB_ENV: &str = "MORA_CURL_IMPERSONATE_LIB";
    const LIB_NAMES: &[&str] = &[
        "libcurl-impersonate.so",
        "libcurl-impersonate.so.4",
        "libcurl-impersonate-chrome.so",
        "libcurl-impersonate.dylib",
        "libcurl-impersonate.4.dylib",
        "libcurl-impersonate.dll",
    ];

    const CURL_GLOBAL_DEFAULT: c_long = 3;
    const CURLOPT_WRITEDATA: c_int = 10001;
    const CURLOPT_URL: c_int = 10002;
    const CURLOPT_PROXY: c_int = 10004;
    const CURLOPT_ERRORBUFFER: c_int = 10010;
    const CURLOPT_POSTFIELDS_COPY: c_int = 10165;
    const CURLOPT_POSTFIELDSIZE: c_int = 60;
    const CURLOPT_HTTPHEADER: c_int = 10023;
    const CURLOPT_CUSTOMREQUEST: c_int = 10036;
    const CURLOPT_NOBODY: c_int = 44;
    const CURLOPT_FOLLOWLOCATION: c_int = 52;
    const CURLOPT_MAXREDIRS: c_int = 68;
    const CURLOPT_CAINFO: c_int = 10065;
    const CURLOPT_NOSIGNAL: c_int = 99;
    const CURLOPT_TIMEOUT_MS: c_int = 155;
    const CURLOPT_WRITEFUNCTION: c_int = 20011;
    const CURLOPT_HEADERDATA: c_int = 10029;
    const CURLOPT_HEADERFUNCTION: c_int = 20079;
    const CURLINFO_RESPONSE_CODE: c_int = 0x20_0002;

    type Init = unsafe extern "C" fn() -> *mut c_void;
    type GlobalInit = unsafe extern "C" fn(c_long) -> c_int;
    type SetOpt = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;
    type Perform = unsafe extern "C" fn(*mut c_void) -> c_int;
    type Cleanup = unsafe extern "C" fn(*mut c_void);
    type GetInfo = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;
    type Impersonate = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int;
    type SlistAppend = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
    type SlistFree = unsafe extern "C" fn(*mut c_void);

    struct Lib {
        init: Init,
        setopt: SetOpt,
        perform: Perform,
        cleanup: Cleanup,
        getinfo: GetInfo,
        impersonate: Impersonate,
        slist_append: SlistAppend,
        slist_free: SlistFree,
    }

    // The function pointers are plain code addresses of a library that is never unloaded.
    unsafe impl Send for Lib {}
    unsafe impl Sync for Lib {}

    unsafe fn sym<T: Copy>(handle: *mut c_void, name: &str) -> Result<T, String> {
        let c = CString::new(name).unwrap();
        let p = dl_sym(handle, c.as_ptr());
        if p.is_null() {
            return Err(format!(
                "library tidak punya simbol '{}' (bukan libcurl-impersonate?)",
                name
            ));
        }
        Ok(std::mem::transmute_copy::<*mut c_void, T>(&p))
    }

    fn open_library() -> Result<*mut c_void, String> {
        let open = |name: &str| {
            let c = CString::new(name).ok()?;
            let h = unsafe { dl_open(c.as_ptr()) };
            (!h.is_null()).then_some(h)
        };
        if let Some(path) = std::env::var(LIB_ENV).ok().filter(|p| !p.is_empty()) {
            return open(&path).ok_or_else(|| format!("{}='{}' tidak bisa dimuat", LIB_ENV, path));
        }
        LIB_NAMES.iter().find_map(|n| open(n)).ok_or_else(|| {
            format!(
                "libcurl-impersonate tidak ditemukan (dicoba: {}). Pasang library-nya atau set {}=/path/ke/libcurl-impersonate.so (.dll di Windows)",
                LIB_NAMES.join(", "),
                LIB_ENV
            )
        })
    }

    fn load() -> Result<Lib, String> {
        let h = open_library()?;
        unsafe {
            let global_init: GlobalInit = sym(h, "curl_global_init")?;
            let lib = Lib {
                init: sym(h, "curl_easy_init")?,
                setopt: sym(h, "curl_easy_setopt")?,
                perform: sym(h, "curl_easy_perform")?,
                cleanup: sym(h, "curl_easy_cleanup")?,
                getinfo: sym(h, "curl_easy_getinfo")?,
                impersonate: sym(h, "curl_easy_impersonate")?,
                slist_append: sym(h, "curl_slist_append")?,
                slist_free: sym(h, "curl_slist_free_all")?,
            };
            if global_init(CURL_GLOBAL_DEFAULT) != 0 {
                return Err("curl_global_init gagal".to_string());
            }
            Ok(lib)
        }
    }

    fn lib() -> Result<&'static Lib, RuntimeError> {
        static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();
        LIB.get_or_init(load)
            .as_ref()
            .map_err(|e| RuntimeError::new("http", format!("impersonate: {}", e)))
    }

    #[derive(Default)]
    struct Sink {
        body: Vec<u8>,
        too_big: bool,
        headers: BTreeMap<String, String>,
    }

    extern "C" fn write_cb(ptr: *const u8, size: usize, nmemb: usize, user: *mut c_void) -> usize {
        let n = size.saturating_mul(nmemb);
        let sink = unsafe { &mut *(user as *mut Sink) };
        if sink.body.len().saturating_add(n) > MAX_BODY_BYTES {
            sink.too_big = true;
            return 0;
        }
        sink.body.extend_from_slice(unsafe { std::slice::from_raw_parts(ptr, n) });
        n
    }

    extern "C" fn header_cb(ptr: *const u8, size: usize, nmemb: usize, user: *mut c_void) -> usize {
        let n = size.saturating_mul(nmemb);
        let sink = unsafe { &mut *(user as *mut Sink) };
        let line = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(ptr, n) });
        let line = line.trim_end_matches(['\r', '\n']);
        if line.starts_with("HTTP/") {
            // A redirect sends several heads; only the last response counts.
            sink.headers.clear();
        } else if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            sink.headers
                .entry(name.clone())
                .and_modify(|existing| fold_header_value(&name, existing, value))
                .or_insert_with(|| value.to_string());
        }
        n
    }

    struct Handle<'a> {
        lib: &'a Lib,
        easy: *mut c_void,
        slist: *mut c_void,
    }

    impl Drop for Handle<'_> {
        fn drop(&mut self) {
            unsafe {
                (self.lib.cleanup)(self.easy);
                if !self.slist.is_null() {
                    (self.lib.slist_free)(self.slist);
                }
            }
        }
    }

    fn cstr(s: &str, what: &str) -> Result<CString, RuntimeError> {
        CString::new(s).map_err(|_| RuntimeError::new("http", format!("impersonate: {} mengandung NUL", what)))
    }

    pub fn perform(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&str>,
        opts: &ImpersonateRequest,
    ) -> Result<HttpResponse, RuntimeError> {
        let lib = lib()?;
        let easy = unsafe { (lib.init)() };
        if easy.is_null() {
            return Err(RuntimeError::new("http", "impersonate: curl_easy_init gagal"));
        }
        let mut h = Handle { lib, easy, slist: std::ptr::null_mut() };

        let target = cstr(resolve_target(&opts.target), "target")?;
        let rc = unsafe { (lib.impersonate)(easy, target.as_ptr(), 1) };
        if rc != 0 {
            return Err(RuntimeError::new(
                "http",
                format!("impersonate: target '{}' tidak dikenal oleh library (kode {})", opts.target, rc),
            ));
        }

        // Keep every CString alive until perform() returns; libcurl may not copy them.
        let c_url = cstr(url, "url")?;
        let c_method = cstr(method, "method")?;
        let c_proxy = opts.proxy.as_deref().map(|p| cstr(p, "proxy")).transpose()?;
        let c_ca = opts.ca_bundle.as_deref().map(|p| cstr(p, "ca_bundle")).transpose()?;
        let mut errbuf = [0 as c_char; 256];
        let mut sink = Sink::default();

        for (k, v) in headers {
            let line = if v.is_empty() { format!("{};", k) } else { format!("{}: {}", k, v) };
            let c_line = cstr(&line, "header")?;
            let next = unsafe { (lib.slist_append)(h.slist, c_line.as_ptr()) };
            if next.is_null() {
                return Err(RuntimeError::new("http", "impersonate: curl_slist_append gagal"));
            }
            h.slist = next;
        }

        unsafe {
            let set = lib.setopt;
            set(easy, CURLOPT_NOSIGNAL, 1 as c_long);
            set(easy, CURLOPT_ERRORBUFFER, errbuf.as_mut_ptr());
            set(easy, CURLOPT_URL, c_url.as_ptr());
            set(easy, CURLOPT_CUSTOMREQUEST, c_method.as_ptr());
            if method == "HEAD" {
                set(easy, CURLOPT_NOBODY, 1 as c_long);
            }
            if !h.slist.is_null() {
                set(easy, CURLOPT_HTTPHEADER, h.slist);
            }
            if let Some(b) = body.filter(|b| !b.is_empty()) {
                set(easy, CURLOPT_POSTFIELDSIZE, b.len() as c_long);
                set(easy, CURLOPT_POSTFIELDS_COPY, b.as_ptr());
            }
            set(easy, CURLOPT_FOLLOWLOCATION, opts.follow_redirects as c_long);
            set(easy, CURLOPT_MAXREDIRS, 10 as c_long);
            let ms = opts.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS).min(c_long::MAX as u64);
            set(easy, CURLOPT_TIMEOUT_MS, ms as c_long);
            if let Some(p) = &c_proxy {
                set(easy, CURLOPT_PROXY, p.as_ptr());
            }
            if let Some(c) = &c_ca {
                set(easy, CURLOPT_CAINFO, c.as_ptr());
            }
            set(easy, CURLOPT_WRITEFUNCTION, write_cb as extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize);
            set(easy, CURLOPT_WRITEDATA, &mut sink as *mut Sink);
            set(easy, CURLOPT_HEADERFUNCTION, header_cb as extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize);
            set(easy, CURLOPT_HEADERDATA, &mut sink as *mut Sink);
        }

        let rc = unsafe { (lib.perform)(easy) };
        if rc != 0 {
            let detail = unsafe { CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy().into_owned();
            let msg = if sink.too_big {
                "ukuran body response HTTP melebihi batas 64 MiB".to_string()
            } else if detail.is_empty() {
                format!("curl error {}", rc)
            } else {
                detail
            };
            return Err(RuntimeError::new("http", format!("{} {} gagal: {}", method, url, msg)));
        }

        let mut status: c_long = 0;
        unsafe { (lib.getinfo)(easy, CURLINFO_RESPONSE_CODE, &mut status as *mut c_long) };
        let content_type = sink.headers.get("content-type").cloned().unwrap_or_default();
        let text = String::from_utf8(std::mem::take(&mut sink.body))
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok(HttpResponse { status: status as i64, content_type, body: text, headers: std::mem::take(&mut sink.headers) })
    }
}
