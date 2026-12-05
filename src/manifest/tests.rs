// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::registry::{compute_bundle_sha256, unpack_package_bundle, PACKAGE_BUNDLE_FORMAT};
use super::*;


    static SEQ: AtomicUsize = AtomicUsize::new(0);

    struct PkgTmpDir(PathBuf);
    impl PkgTmpDir {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("mora_pkg_{}_{}_{}", tag, std::process::id(), n));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for PkgTmpDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn path_to_file_url(dir: &Path) -> String {
        let s = dir.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') {
            format!("file://{}", s)
        } else {
            format!("file:///{}", s)
        }
    }

    fn git_in(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=MoraTest", "-c", "user.email=test@mora.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn manifest_parse_render_and_sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let raw = r#"
# Project manifest
[package]
name = "agent_app"
version = "0.2.0"
entry = "src/app.mr"

[dependencies]
utils = { path = "./libs/utils", entry = "lib.mr" }
prompts = "./libs/prompts"
net = { git = "https://github.com/MuaraAI/net.git", tag = "v0.1.0", subdir = "pkg" }
"#;
        let parsed = parse_manifest(raw).unwrap();
        assert_eq!(parsed.package.name, "agent_app");
        assert_eq!(parsed.package.version, "0.2.0");
        assert_eq!(parsed.package.entry, "src/app.mr");
        assert_eq!(parsed.dependencies["utils"].entry.as_deref(), Some("lib.mr"));
        assert_eq!(
            parsed.dependencies["prompts"].path_str(),
            Some("./libs/prompts")
        );
        assert_eq!(
            parsed.dependencies["net"].source,
            DependencySource::Git {
                url: "https://github.com/MuaraAI/net.git".to_string(),
                rev: None,
                branch: None,
                tag: Some("v0.1.0".to_string()),
                subdir: Some("pkg".to_string()),
            }
        );

        let rendered = render_manifest(&parsed);
        let reparsed = parse_manifest(&rendered).unwrap();
        assert_eq!(parsed, reparsed);

        // Validation errors on invalid dependency combinations
        let invalid_cases = [
            "[package]\nname = \"a\"\n[dependencies]\nbad = { entry = \"lib.mr\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { path = \"./x\", git = \"https://example.com/a.git\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { path = \"./x\", tag = \"v1\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"https://example.com/a.git\", tag = \"v1\", branch = \"main\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"--upload-pack=evil\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"https://example.com/a.git\", tag = \"-evil\" }\n",
            "[package]\nname = \"a\"\n[dependencies]\nbad = { git = \"https://example.com/a.git\", subdir = \"../escape\" }\n",
        ];
        for bad in invalid_cases {
            assert!(parse_manifest(bad).is_err(), "expected error for:\n{}", bad);
        }
    }

    #[test]
    fn manifest_init_add_resolve_and_lock_roundtrip() {
        let tmp = PkgTmpDir::new("roundtrip");
        let app_dir = tmp.0.join("app");
        let manifest_path = init_project(&app_dir, Some("my_app")).unwrap();
        assert!(app_dir.join("src/main.mr").is_file());

        let lib_dir = app_dir.join("deps/vec_math");
        fs::create_dir_all(lib_dir.join("src")).unwrap();
        fs::write(
            lib_dir.join("mora.toml"),
            "[package]\nname = \"vec_math\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
        )
        .unwrap();
        fs::write(
            lib_dir.join("src/lib.mr"),
            "fn double(x: i64) -> i64 {\n    return x * 2\n}\n",
        )
        .unwrap();
        fs::write(
            lib_dir.join("src/extra.mr"),
            "fn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
        )
        .unwrap();

        add_dependency(&manifest_path, "vec_math", "./deps/vec_math", None).unwrap();

        let src_dir = app_dir.join("src");
        let resolved_main = resolve_package_import(&src_dir, "vec_math")
            .unwrap()
            .unwrap();
        assert_eq!(resolved_main, normalize_path(&lib_dir.join("src/lib.mr")));

        let resolved_sub = resolve_package_import(&src_dir, "vec_math/extra")
            .unwrap()
            .unwrap();
        assert_eq!(resolved_sub, normalize_path(&lib_dir.join("src/extra.mr")));

        assert!(resolve_package_import(&src_dir, "./local.mr")
            .unwrap()
            .is_none());
        assert!(resolve_package_import(&src_dir, "missing_pkg").is_err());

        let (lock_path, deps) = write_lockfile(&manifest_path).unwrap();
        assert!(lock_path.is_file());
        assert_eq!(deps.len(), 1);
        assert_eq!(deps[0].sha256.len(), 64);
        assert_eq!(deps[0].source_kind, "path");
    }

    #[test]
    fn manifest_git_dependency_parse_resolve_lock_and_pinning() {
        let tmp = PkgTmpDir::new("git_deps");
        let cache_dir = tmp.0.join("git_cache");
        let upstream = tmp.0.join("upstream_repo");
        fs::create_dir_all(upstream.join("src")).unwrap();
        fs::create_dir_all(upstream.join("subpkg/src")).unwrap();

        git_in(&upstream, &["init", "-b", "main"]);
        fs::write(
            upstream.join("mora.toml"),
            "[package]\nname = \"gmath\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
        )
        .unwrap();
        fs::write(
            upstream.join("src/lib.mr"),
            "fn pkg_ver() -> i64 {\n    return 1\n}\n",
        )
        .unwrap();
        fs::write(
            upstream.join("subpkg/mora.toml"),
            "[package]\nname = \"subpkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
        )
        .unwrap();
        fs::write(
            upstream.join("subpkg/src/lib.mr"),
            "fn sub_val() -> i64 {\n    return 100\n}\n",
        )
        .unwrap();
        git_in(&upstream, &["add", "."]);
        git_in(&upstream, &["commit", "-m", "v1"]);
        git_in(&upstream, &["tag", "v0.1.0"]);
        let sha1 = git_in(&upstream, &["rev-parse", "HEAD"]);

        fs::write(
            upstream.join("src/lib.mr"),
            "fn pkg_ver() -> i64 {\n    return 2\n}\n",
        )
        .unwrap();
        git_in(&upstream, &["add", "src/lib.mr"]);
        git_in(&upstream, &["commit", "-m", "v2"]);
        let sha2 = git_in(&upstream, &["rev-parse", "HEAD"]);
        assert_ne!(sha1, sha2);

        let url = path_to_file_url(&upstream);
        let app_dir = tmp.0.join("app");
        let manifest_path = init_project(&app_dir, Some("git_consumer")).unwrap();
        let src_dir = app_dir.join("src");

        // 1. Tag resolution -> sha1
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gmath_tag".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: None,
                    branch: None,
                    tag: Some("v0.1.0".to_string()),
                    subdir: None,
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        let p_tag = resolve_package_import_with_cache(&src_dir, "gmath_tag", Some(&cache_dir))
            .unwrap()
            .unwrap();
        assert!(fs::read_to_string(&p_tag).unwrap().contains("return 1"));

        // 2. Explicit rev -> sha1
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gmath_rev".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: Some(sha1.clone()),
                    branch: None,
                    tag: None,
                    subdir: None,
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        let p_rev = resolve_package_import_with_cache(&src_dir, "gmath_rev", Some(&cache_dir))
            .unwrap()
            .unwrap();
        assert!(fs::read_to_string(&p_rev).unwrap().contains("return 1"));

        // 3. Branch + subdir -> sha2
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gmath_branch".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: None,
                    branch: Some("main".to_string()),
                    tag: None,
                    subdir: None,
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        add_dependency_spec_with_cache(
            &manifest_path,
            DependencySpec {
                name: "gsub".to_string(),
                source: DependencySource::Git {
                    url: url.clone(),
                    rev: None,
                    branch: Some("main".to_string()),
                    tag: None,
                    subdir: Some("subpkg".to_string()),
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();
        let p_sub = resolve_package_import_with_cache(&src_dir, "gsub", Some(&cache_dir))
            .unwrap()
            .unwrap();
        assert!(fs::read_to_string(&p_sub).unwrap().contains("return 100"));

        // 4. Write lockfile & verify sha256 + exact rev pinning without machine cache path leaks
        let (lock_path, locked_deps) =
            write_lockfile_with_cache(&manifest_path, Some(&cache_dir)).unwrap();
        assert_eq!(locked_deps.len(), 4);
        let lock_txt = fs::read_to_string(&lock_path).unwrap();
        assert!(
            !lock_txt.contains(cache_dir.to_string_lossy().as_ref()),
            "mora.lock must not leak local cache path: {}",
            lock_txt
        );
        let reparsed_lock = parse_lockfile(&lock_txt).unwrap();
        assert_eq!(reparsed_lock["gmath_branch"].rev.as_deref(), Some(sha2.as_str()));
        assert_eq!(reparsed_lock["gmath_branch"].entry_rel, "src/lib.mr");

        // 5. Upstream pushes commit 3 on main -> resolve still uses pinned sha2 until lock refresh
        fs::write(
            upstream.join("src/lib.mr"),
            "fn pkg_ver() -> i64 {\n    return 3\n}\n",
        )
        .unwrap();
        git_in(&upstream, &["add", "src/lib.mr"]);
        git_in(&upstream, &["commit", "-m", "v3"]);
        let sha3 = git_in(&upstream, &["rev-parse", "HEAD"]);

        let pinned_path =
            resolve_package_import_with_cache(&src_dir, "gmath_branch", Some(&cache_dir))
                .unwrap()
                .unwrap();
        assert!(fs::read_to_string(&pinned_path).unwrap().contains("return 2"));

        let (_, refreshed_deps) =
            write_lockfile_with_cache(&manifest_path, Some(&cache_dir)).unwrap();
        let b_dep = refreshed_deps
            .iter()
            .find(|d| d.name == "gmath_branch")
            .unwrap();
        assert_eq!(b_dep.rev.as_deref(), Some(sha3.as_str()));
        let updated_path =
            resolve_package_import_with_cache(&src_dir, "gmath_branch", Some(&cache_dir))
                .unwrap()
                .unwrap();
        assert!(fs::read_to_string(&updated_path).unwrap().contains("return 3"));
    }

    #[test]
    fn toml_parse_to_json_covers_tables_arrays_inline_escapes_and_errors() {
        let doc = r#"
# Top-level scalars and quoted/dotted keys
title = "Mora \"Agent\" \u0041"
raw_path = 'C:\Users\mora\bin'
enabled = true
retries = 1_000
hex_mode = 0x1a
oct_mode = 0o7_55
bin_mask = 0b1010_0101
lr = 1e-4
banner = """
line1 \
  joined
line2 ""quoted"""""
lit_multi = '''
raw\nkept
tail'''
meta.env = "prod"
meta.retries = 2

[server]
host = "127.0.0.1"
port = 8080
tags = [
    "api", # inline comment
    "v1",
]
limits = { max_conn = 32, tls.enabled = false }

[[workers]]
name = "alpha"
threads = 4

[workers.env]
ROLE = "primary"

[[workers]]
name = "beta"
threads = 8
"#;
        let v = parse_toml_to_json(doc).expect("valid toml parses cleanly");
        assert_eq!(v["title"], "Mora \"Agent\" A");
        assert_eq!(v["raw_path"], "C:\\Users\\mora\\bin");
        assert_eq!(v["enabled"], true);
        assert_eq!(v["retries"], 1000);
        assert_eq!(v["hex_mode"], 0x1a);
        assert_eq!(v["oct_mode"], 0o755);
        assert_eq!(v["bin_mask"], 0b1010_0101);
        assert!((v["lr"].as_f64().unwrap() - 1e-4).abs() < 1e-12);
        assert_eq!(v["banner"], "line1 joined\nline2 \"\"quoted\"\"");
        assert_eq!(v["lit_multi"], "raw\\nkept\ntail");
        assert_eq!(v["meta"]["env"], "prod");
        assert_eq!(v["meta"]["retries"], 2);
        assert_eq!(v["server"]["host"], "127.0.0.1");
        assert_eq!(v["server"]["port"], 8080);
        assert_eq!(v["server"]["tags"], serde_json::json!(["api", "v1"]));
        assert_eq!(v["server"]["limits"]["max_conn"], 32);
        assert_eq!(v["server"]["limits"]["tls"]["enabled"], false);
        assert_eq!(v["workers"].as_array().unwrap().len(), 2);
        assert_eq!(v["workers"][0]["name"], "alpha");
        assert_eq!(v["workers"][0]["env"]["ROLE"], "primary");
        assert_eq!(v["workers"][1]["name"], "beta");
        assert_eq!(v["workers"][1]["threads"], 8);

        // Error cases
        assert!(parse_toml_to_json("a = 1\na = 2").is_err());
        assert!(parse_toml_to_json("[a]\nx = 1\n[a]\ny = 2").is_err());
        assert!(parse_toml_to_json("a = { b = 1 }\n[a]\nc = 2").is_err());
        assert!(parse_toml_to_json("s = \"unclosed").is_err());
        assert!(parse_toml_to_json("n = 01").is_err());
    }

    #[test]
    fn manifest_registry_pack_publish_install_lock_and_tamper_detection() {
        use std::collections::HashMap;
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock registry");
        let addr = listener.local_addr().unwrap();
        let reg_url = format!("http://{}", addr);

        let store: Arc<Mutex<HashMap<(String, String), String>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let store_srv = Arc::clone(&store);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);

        listener.set_nonblocking(true).unwrap();
        let srv = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Relaxed) {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                };
                let _ = s.set_nonblocking(false);
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                let mut cl = 0usize;
                let mut auth = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.trim().split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            cl = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            auth = v.trim().to_string();
                        }
                    }
                }
                let mut body = vec![0u8; cl];
                if cl > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
                if segs.len() == 4 && segs[0] == "v1" && segs[1] == "packages" {
                    let pkg = segs[2].to_string();
                    let ver = segs[3].to_string();
                    if method == "PUT" {
                        if auth != "Bearer reg-secret" {
                            let _ = s.write_all(
                                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nunauthorized",
                            );
                        } else {
                            let body_str = String::from_utf8_lossy(&body).into_owned();
                            store_srv.lock().unwrap().insert((pkg, ver), body_str);
                            let _ = s.write_all(
                                b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}",
                            );
                        }
                    } else if method == "GET" {
                        if let Some(payload) = store_srv.lock().unwrap().get(&(pkg, ver)).cloned() {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                payload.len()
                            );
                            let _ = s.write_all(hdr.as_bytes());
                            let _ = s.write_all(payload.as_bytes());
                        } else {
                            let _ = s.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                            );
                        }
                    }
                }
                let _ = s.flush();
            }
        });

        let tmp = PkgTmpDir::new("reg_unit");
        let pub_dir = tmp.0.join("pub_pkg");
        fs::create_dir_all(pub_dir.join("src")).unwrap();
        fs::write(
            pub_dir.join("mora.toml"),
            "[package]\nname = \"numutil\"\nversion = \"0.2.1\"\nentry = \"src/lib.mr\"\ndescription = \"Math helpers\"\n\n[dependencies]\n",
        )
        .unwrap();
        fs::write(
            pub_dir.join("src/lib.mr"),
            "fn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
        )
        .unwrap();
        let pub_manifest = pub_dir.join("mora.toml");

        let dry = publish_package(&pub_manifest, Some(&reg_url), None, true).unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.name, "numutil");
        assert_eq!(dry.version, "0.2.1");
        assert_eq!(dry.files, 2);

        // Unauthorized publish rejected cleanly without leaking token
        let unauth = publish_package(&pub_manifest, Some(&reg_url), Some("bad-tok"), false);
        assert!(unauth.is_err());

        let ok_pub = publish_package(&pub_manifest, Some(&reg_url), Some("reg-secret"), false).unwrap();
        assert!(!ok_pub.dry_run);
        assert_eq!(ok_pub.sha256, dry.sha256);

        // Consumer app adds registry dependency, locks, resolves from cache offline, and detects tampering
        let app_dir = tmp.0.join("consumer");
        let app_src = app_dir.join("src");
        let cache_dir = tmp.0.join("cache");
        fs::create_dir_all(&app_src).unwrap();
        let app_manifest = app_dir.join("mora.toml");
        fs::write(
            &app_manifest,
            "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\n",
        )
        .unwrap();
        fs::write(app_src.join("main.mr"), "fn main() {}\n").unwrap();

        add_dependency_spec_with_cache(
            &app_manifest,
            DependencySpec {
                name: "numutil".to_string(),
                source: DependencySource::Registry {
                    version: "0.2.1".to_string(),
                    registry: Some(reg_url.clone()),
                },
                entry: None,
            },
            Some(&cache_dir),
        )
        .unwrap();

        let (lock_path, locked) = write_lockfile_with_cache(&app_manifest, Some(&cache_dir)).unwrap();
        assert_eq!(locked.len(), 1);
        assert_eq!(locked[0].source_kind, "registry");
        assert_eq!(locked[0].version.as_deref(), Some("0.2.1"));
        assert_eq!(locked[0].sha256, ok_pub.sha256);

        // Rejects path traversal in unpack_package_bundle
        let bad_bundle = MoraPackageBundle {
            format: PACKAGE_BUNDLE_FORMAT.to_string(),
            name: "numutil".to_string(),
            version: "0.2.1".to_string(),
            description: String::new(),
            entry: "src/lib.mr".to_string(),
            sha256: compute_bundle_sha256(&[MoraPackageFile {
                path: "../evil.mr".to_string(),
                content: "fn x() {}".to_string(),
            }]),
            files: vec![MoraPackageFile {
                path: "../evil.mr".to_string(),
                content: "fn x() {}".to_string(),
            }],
        };
        assert!(
            unpack_package_bundle(&bad_bundle, &tmp.0.join("bad_out"), "numutil", "0.2.1", None)
                .is_err()
        );

        // Tamper payload in server + clear cache -> lockfile pin rejects mismatch!
        {
            let mut guard = store.lock().unwrap();
            let tampered = MoraPackageBundle {
                format: PACKAGE_BUNDLE_FORMAT.to_string(),
                name: "numutil".to_string(),
                version: "0.2.1".to_string(),
                description: String::new(),
                entry: "src/lib.mr".to_string(),
                sha256: compute_bundle_sha256(&[MoraPackageFile {
                    path: "src/lib.mr".to_string(),
                    content: "fn triple(x: i64) -> i64 { return x * 99 }\n".to_string(),
                }]),
                files: vec![MoraPackageFile {
                    path: "src/lib.mr".to_string(),
                    content: "fn triple(x: i64) -> i64 { return x * 99 }\n".to_string(),
                }],
            };
            guard.insert(
                ("numutil".to_string(), "0.2.1".to_string()),
                serde_json::to_string(&tampered).unwrap(),
            );
        }
        // Offline cache hit still returns the verified original bundle!
        let cached_entry =
            resolve_package_import_with_cache(&app_src, "numutil", Some(&cache_dir))
                .unwrap()
                .unwrap();
        assert!(fs::read_to_string(cached_entry).unwrap().contains("x * 3"));

        // With empty cache, tampered server payload fails against pinned sha256 in mora.lock
        let empty_cache = tmp.0.join("cache2");
        assert!(fs::read_to_string(&lock_path).unwrap().contains(&ok_pub.sha256));
        let tamper_err = resolve_package_import_with_cache(&app_src, "numutil", Some(&empty_cache));
        assert!(tamper_err.is_err(), "expected checksum mismatch against mora.lock");

        stop.store(true, Ordering::Relaxed);
        srv.join().unwrap();
    }

    #[test]
    fn init_template_parse_and_scaffold_all_variants() {
        assert_eq!(InitTemplate::parse("DEFAULT").unwrap(), InitTemplate::Default);
        assert_eq!(InitTemplate::parse("agent").unwrap(), InitTemplate::Agent);
        assert_eq!(InitTemplate::parse("mcp").unwrap(), InitTemplate::Mcp);
        assert_eq!(InitTemplate::parse("daemon").unwrap(), InitTemplate::Daemon);
        assert_eq!(InitTemplate::parse("tensor").unwrap(), InitTemplate::Tensor);
        assert!(InitTemplate::parse("unknown").is_err());

        let tmp = PkgTmpDir::new("init_templates");
        for tpl in [
            InitTemplate::Default,
            InitTemplate::Agent,
            InitTemplate::Mcp,
            InitTemplate::Daemon,
            InitTemplate::Tensor,
        ] {
            let sub = tmp.0.join(tpl.as_str());
            let mpath =
                init_project_with_template(&sub, Some(&format!("app_{}", tpl.as_str())), tpl)
                    .unwrap();
            let loaded = load_manifest(&mpath).unwrap();
            assert_eq!(loaded.package.entry, "src/main.mr");
            let main_src = fs::read_to_string(sub.join("src/main.mr")).unwrap();
            let formatted = crate::fmt::format_source("src/main.mr", &main_src).unwrap();
            assert_eq!(
                main_src, formatted,
                "template '{}' must already be canonically formatted",
                tpl.as_str()
            );
        }
    }

    #[test]
    fn manifest_native_section_parse_render_and_target_flags() {
        let raw = r#"
[package]
name = "ffi_app"
version = "0.2.0"
entry = "src/main.mr"

[dependencies]

[native]
sources = ["csrc/bridge.c"]
include_dirs = ["csrc/include"]
lib_dirs = ["csrc/lib"]
libs = ["m", "mywidget"]
cflags = ["-DENABLE_WIDGET=1"]

[native.linux]
libs = ["dl"]

[native.macos]
cflags = ["-framework", "Foundation"]

[native.windows]
libs = ["user32"]
"#;
        let parsed = parse_manifest(raw).unwrap();
        assert_eq!(parsed.native.common.sources, vec!["csrc/bridge.c"]);
        assert_eq!(parsed.native.common.include_dirs, vec!["csrc/include"]);
        assert_eq!(parsed.native.linux.libs, vec!["dl"]);
        assert_eq!(parsed.native.macos.cflags, vec!["-framework", "Foundation"]);
        assert_eq!(parsed.native.windows.libs, vec!["user32"]);

        let rendered = render_manifest(&parsed);
        let reparsed = parse_manifest(&rendered).unwrap();
        assert_eq!(reparsed.native, parsed.native);

        let root = Path::new("/proj/app");
        let linux_flags = parsed.native.resolved_flags_for_target(root, "linux");
        assert!(linux_flags.iter().any(|f| f.ends_with("csrc/bridge.c") || f.ends_with("csrc\\bridge.c")));
        assert!(linux_flags.iter().any(|f| f.starts_with("-I") && f.contains("include")));
        assert!(linux_flags.iter().any(|f| f.starts_with("-L") && f.contains("lib")));
        assert!(linux_flags.contains(&"-DENABLE_WIDGET=1".to_string()));
        assert!(linux_flags.contains(&"-lmywidget".to_string()));
        assert!(linux_flags.contains(&"-ldl".to_string()));

        let mac_flags = parsed.native.resolved_flags_for_target(root, "macos");
        assert!(mac_flags.contains(&"-framework".to_string()));
        assert!(mac_flags.contains(&"Foundation".to_string()));

        let win_flags = parsed.native.resolved_flags_for_target(root, "windows");
        assert!(win_flags.contains(&"-luser32".to_string()));
    }
