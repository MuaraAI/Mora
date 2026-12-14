// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
#[allow(unused_imports)]
use common::*;

#[test]
fn p5_mora_lsp_stdio_diagnostics_hover_definition_and_format() {
    use mora::lsp::{path_to_uri, read_lsp_message, write_lsp_message};

    let dir = TempDirGuard::new("p5_lsp_e2e");
    let helper_path = dir.file("helper.mr");
    let app_path = dir.file("app.mr");
    fs::write(
        &helper_path,
        "fn normalize_vec(x: f32[2, 4]) -> f32[2, 4] {\n    return rmsnorm(x, ones(4), 0.00001)\n}\n",
    )
    .unwrap();
    let valid_app = "import \"./helper.mr\"\n\nfn run_step(x: f32[2, 4]) -> f32[2, 4] {\n    let y = normalize_vec(x)\n    return y\n}\n";
    fs::write(&app_path, valid_app).unwrap();

    let helper_uri = path_to_uri(&helper_path);
    let app_uri = path_to_uri(&app_path);

    let mut child = Command::new(mora_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let read_response = |id: i64, rdr: &mut BufReader<std::process::ChildStdout>, diags_out: &mut Vec<Value>| -> Value {
        loop {
            let msg = read_lsp_message(rdr)
                .expect("read lsp frame")
                .expect("unexpected EOF from mora lsp");
            if msg.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return msg;
            }
            if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics") {
                diags_out.push(msg);
            }
        }
    };
    let read_next_diags = |rdr: &mut BufReader<std::process::ChildStdout>, target_uri: &str| -> Vec<Value> {
        loop {
            let msg = read_lsp_message(rdr)
                .expect("read diag frame")
                .expect("unexpected EOF waiting for publishDiagnostics");
            if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics")
                && msg["params"]["uri"].as_str() == Some(target_uri)
            {
                return msg["params"]["diagnostics"].as_array().cloned().unwrap_or_default();
            }
        }
    };

    let mut diags_log = Vec::new();

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
    )
    .unwrap();
    let init_resp = read_response(1, &mut reader, &mut diags_log);
    assert!(init_resp["result"]["capabilities"]["hoverProvider"].as_bool().unwrap());
    assert!(init_resp["result"]["capabilities"]["definitionProvider"].as_bool().unwrap());

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    )
    .unwrap();

    // didOpen valid file -> empty diagnostics
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": app_uri,
                    "languageId": "mora",
                    "version": 1,
                    "text": valid_app
                }
            }
        }),
    )
    .unwrap();
    let open_diags = read_next_diags(&mut reader, &app_uri);
    assert!(open_diags.is_empty(), "expected clean diagnostics, got {:?}", open_diags);

    // hover on `y` in `return y` (line 4, char 11)
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": app_uri },
                "position": { "line": 4, "character": 11 }
            }
        }),
    )
    .unwrap();
    let hover_resp = read_response(2, &mut reader, &mut diags_log);
    let hover_text = hover_resp["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover_text.contains("y: f32[2, 4]"), "got hover: {}", hover_text);

    // go-to-definition on `normalize_vec` (line 3, char 15) -> helper.mr
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/definition",
            "params": {
                "textDocument": { "uri": app_uri },
                "position": { "line": 3, "character": 15 }
            }
        }),
    )
    .unwrap();
    let def_resp = read_response(3, &mut reader, &mut diags_log);
    assert_eq!(def_resp["result"]["uri"].as_str().unwrap(), helper_uri);
    assert_eq!(def_resp["result"]["range"]["start"]["line"].as_u64().unwrap(), 0);

    // documentSymbol on app.mr
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": app_uri } }
        }),
    )
    .unwrap();
    let sym_resp = read_response(4, &mut reader, &mut diags_log);
    assert_eq!(sym_resp["result"][0]["name"].as_str().unwrap(), "run_step");

    // didChange introducing messy formatting + E0301 matmul error
    let messy_broken = "import \"./helper.mr\"\nfn run_step(){\nlet bad=zeros(2,3)@zeros(5,2)\nreturn\n}\n";
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": app_uri, "version": 2 },
                "contentChanges": [{ "text": messy_broken }]
            }
        }),
    )
    .unwrap();
    let err_diags = read_next_diags(&mut reader, &app_uri);
    assert!(
        err_diags.iter().any(|d| d["code"].as_str() == Some("E0301")),
        "expected E0301 diagnostic, got {:?}",
        err_diags
    );

    // formatting messy document
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/formatting",
            "params": { "textDocument": { "uri": app_uri } }
        }),
    )
    .unwrap();
    let fmt_resp = read_response(5, &mut reader, &mut diags_log);
    let edits = fmt_resp["result"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    assert!(edits[0]["newText"].as_str().unwrap().contains("fn run_step() {"));

    // completion
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": app_uri },
                "position": { "line": 0, "character": 0 }
            }
        }),
    )
    .unwrap();
    let comp_resp = read_response(6, &mut reader, &mut diags_log);
    assert!(!comp_resp["result"].as_array().unwrap().is_empty());

    // shutdown + exit cleanly
    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null }),
    )
    .unwrap();
    let shut_resp = read_response(7, &mut reader, &mut diags_log);
    assert!(shut_resp["result"].is_null());

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    drop(stdin);

    let status = child.wait().expect("wait mora lsp");
    assert!(status.success(), "mora lsp exited with {:?}", status.code());
}

#[test]
fn p9_package_manifest_mora_toml_init_pkg_and_imports() {
    let dir = TempDirGuard::new("p9_pkg");
    let app_dir = dir.file("demo_pkg_app");

    // 1. Scaffold new project with `mora init`
    let init_out = Command::new(mora_bin())
        .arg("init")
        .arg(&app_dir)
        .arg("--name")
        .arg("demo_pkg_app")
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "mora init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(app_dir.join("mora.toml").is_file());
    assert!(app_dir.join("src/main.mr").is_file());

    // 2. Create a local library package with its own mora.toml + submodules
    let lib_dir = app_dir.join("libs/math_pkg");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    fs::write(
        lib_dir.join("mora.toml"),
        "[package]\nname = \"math_pkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "fn scale_sum(x: f32[N], s: f32) -> f32 {\n    return sum(x * s)\n}\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/extra.mr"),
        "fn bonus_bias(v: f32) -> f32 {\n    return v + 10.0\n}\n",
    )
    .unwrap();

    // 3. Register dependency via `mora pkg add`
    let add_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "add", "math_pkg", "--path", "./libs/math_pkg"])
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "mora pkg add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    // 4. Write src/helper.mr and src/main.mr mixing package + relative imports
    fs::write(
        app_dir.join("src/helper.mr"),
        "fn half_val(v: f32) -> f32 {\n    return v * 0.5\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.mr"),
        r#"
import "math_pkg"
import "math_pkg/extra"
import "./helper.mr"

fn main() {
    let v = ones(4)
    let a = scale_sum(v, 3.0)
    let b = bonus_bias(a)
    print("result=" + str(half_val(b)))
}
"#,
    )
    .unwrap();

    // 5. Inspect, verify, and lock dependencies
    let list_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "list", "--json"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["name"], "demo_pkg_app");
    assert_eq!(list_json["dependencies"][0]["name"], "math_pkg");

    let chk_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "check"])
        .output()
        .unwrap();
    assert!(
        chk_out.status.success(),
        "mora pkg check failed: {}",
        String::from_utf8_lossy(&chk_out.stderr)
    );

    let lock_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "lock", "--json"])
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "mora pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_json: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_json["packages"][0]["sha256"].as_str().unwrap().len(), 64);
    assert!(app_dir.join("mora.lock").is_file());

    // 6. Run & compile native without explicit file argument (uses mora.toml entry)
    let run_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .arg("run")
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "mora run (manifest entry) failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "result=11");

    let native_out_path = dir.file("pkg_native_bin");
    let build_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .arg("build")
        .arg("-o")
        .arg(&native_out_path)
        .arg("--native")
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build -o <out> --native failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_native = Command::new(&native_out_path).output().unwrap();
    assert!(exec_native.status.success());
    assert_eq!(String::from_utf8_lossy(&exec_native.stdout).trim(), "result=11");

    // 7. Unknown package import reports E0204 cleanly
    let bad_mr = app_dir.join("src/bad_imp.mr");
    fs::write(&bad_mr, "import \"unknown_pkg\"\nfn main() {}\n").unwrap();
    let bad_chk = Command::new(mora_bin())
        .current_dir(&app_dir)
        .arg("check")
        .arg(&bad_mr)
        .output()
        .unwrap();
    assert!(!bad_chk.status.success());
    assert!(String::from_utf8_lossy(&bad_chk.stderr).contains("E0204"));
}

#[test]
fn p10_lsp_phase3_rename_code_actions_and_semantic_tokens() {
    use mora::lsp::{path_to_uri, read_lsp_message, write_lsp_message};

    let dir = TempDirGuard::new("p10_lsp_phase3");
    let pkg_dir = dir.path.join("pkgs/mathpkg");
    fs::create_dir_all(&pkg_dir).unwrap();
    let pkg_lib = pkg_dir.join("lib.mr");
    fs::write(&pkg_lib, "fn pkg_double(v: i64) -> i64 {\n    return v * 2\n}\n").unwrap();
    fs::write(
        dir.file("mora.toml"),
        "[package]\nname = \"ws\"\nversion = \"0.1.0\"\nentry = \"main.mr\"\n\n[dependencies]\nmathpkg = \"pkgs/mathpkg/lib.mr\"\n",
    )
    .unwrap();

    let helper_path = dir.file("helper.mr");
    fs::write(
        &helper_path,
        "fn proj(x: f32[2, 3]) -> f32[2, 3] {\n    return relu(x)\n}\n",
    )
    .unwrap();
    let main_path = dir.file("main.mr");
    let main_src = "import \"./helper.mr\"\nimport \"mathpkg\"\nfn run(a: f32[2, 3], w: f32[5, 3]) -> f32[2, 5] {\n    let n = pkg_double(2)\n    let p = proj(a)\n    return p @ w\n}\n";
    fs::write(&main_path, main_src).unwrap();

    let root_uri = path_to_uri(&dir.path);
    let helper_uri = path_to_uri(&helper_path);
    let main_uri = path_to_uri(&main_path);
    let pkg_uri = path_to_uri(&pkg_lib);

    let mut child = Command::new(mora_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    let read_response = |id: i64, rdr: &mut BufReader<std::process::ChildStdout>| -> Value {
        loop {
            let msg = read_lsp_message(rdr)
                .expect("read lsp frame")
                .expect("unexpected EOF from mora lsp");
            if msg.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return msg;
            }
        }
    };

    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": root_uri }
        }),
    )
    .unwrap();
    let init = read_response(1, &mut reader);
    let caps = &init["result"]["capabilities"];
    assert!(caps["referencesProvider"].as_bool().unwrap());
    assert!(caps["workspaceSymbolProvider"].as_bool().unwrap());
    assert!(caps["codeActionProvider"].is_object());
    assert!(caps["semanticTokensProvider"]["full"].as_bool().unwrap());

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    )
    .unwrap();
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": main_uri,
                    "languageId": "mora",
                    "version": 1,
                    "text": main_src
                }
            }
        }),
    )
    .unwrap();

    // Go to definition into package import `"mathpkg"`
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 1, "character": 10 } }
        }),
    )
    .unwrap();
    assert_eq!(read_response(2, &mut reader)["result"]["uri"].as_str(), Some(pkg_uri.as_str()));

    // Cross-file rename `proj` -> `project_layer`
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/rename",
            "params": {
                "textDocument": { "uri": main_uri },
                "position": { "line": 4, "character": 14 },
                "newName": "project_layer"
            }
        }),
    )
    .unwrap();
    let rename_resp = read_response(3, &mut reader);
    let changes = rename_resp["result"]["changes"].as_object().unwrap();
    assert!(changes.contains_key(&main_uri));
    assert!(changes.contains_key(&helper_uri));

    // CodeAction quick-fix for `p @ w` (`E0301`) on line 5
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": main_uri },
                "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 20 } },
                "context": { "diagnostics": [] }
            }
        }),
    )
    .unwrap();
    let actions = read_response(4, &mut reader)["result"].as_array().unwrap().clone();
    assert!(!actions.is_empty());
    assert!(actions[0]["title"].as_str().unwrap().contains("transpose"));

    // Semantic tokens
    write_lsp_message(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/semanticTokens/full",
            "params": { "textDocument": { "uri": main_uri } }
        }),
    )
    .unwrap();
    let st_data = read_response(5, &mut reader)["result"]["data"]
        .as_array()
        .unwrap()
        .clone();
    assert!(!st_data.is_empty());
    assert_eq!(st_data.len() % 5, 0);

    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null }),
    )
    .unwrap();
    let _ = read_response(6, &mut reader);
    write_lsp_message(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    )
    .unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn p16_git_dependency_pkg_add_lock_check_run_and_bundle() {
    let dir = TempDirGuard::new("p16_git_dep");
    let cache_dir = dir.file("pkg_cache");
    let repo_dir = dir.file("mathgit_upstream");
    let app_dir = dir.file("consumer_app");
    let bundle_bin = dir.file("consumer_bundle");
    let native_bin = dir.file("consumer_native");

    let run_git_repo = |args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(&repo_dir)
            .args([
                "-c",
                "user.name=MoraTest",
                "-c",
                "user.email=test@mora.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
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
    };

    fs::create_dir_all(repo_dir.join("src")).unwrap();
    let init_git = Command::new("git")
        .current_dir(&repo_dir)
        .args(["-c", "init.defaultBranch=main", "init"])
        .output()
        .unwrap();
    assert!(
        init_git.status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&init_git.stderr)
    );
    fs::write(
        repo_dir.join("mora.toml"),
        "[package]\nname = \"mathgit\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/lib.mr"),
        "fn pkg_scale(x: f32[N]) -> f32 {\n    return sum(x * 2.0)\n}\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/extra.mr"),
        "fn pkg_tag() -> i64 {\n    return 101\n}\n",
    )
    .unwrap();
    run_git_repo(&["add", "."]);
    run_git_repo(&["commit", "-m", "release v0.1.0"]);
    run_git_repo(&["tag", "v0.1.0"]);
    let sha1 = run_git_repo(&["rev-parse", "HEAD"]);

    fs::write(
        repo_dir.join("src/lib.mr"),
        "fn pkg_scale(x: f32[N]) -> f32 {\n    return sum(x * 3.0)\n}\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/extra.mr"),
        "fn pkg_tag() -> i64 {\n    return 202\n}\n",
    )
    .unwrap();
    run_git_repo(&["add", "src/lib.mr", "src/extra.mr"]);
    run_git_repo(&["commit", "-m", "main v0.2.0"]);
    let sha2 = run_git_repo(&["rev-parse", "HEAD"]);
    assert_ne!(sha1, sha2);

    let repo_url = {
        let s = repo_dir.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') {
            format!("file://{}", s)
        } else {
            format!("file:///{}", s)
        }
    };

    let init_app = Command::new(mora_bin())
        .arg("init")
        .arg(&app_dir)
        .arg("--name")
        .arg("consumer_app")
        .output()
        .unwrap();
    assert!(
        init_app.status.success(),
        "mora init failed: {}",
        String::from_utf8_lossy(&init_app.stderr)
    );

    let add_tag = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args([
            "pkg", "add", "mathgit", "--git", &repo_url, "--tag", "v0.1.0", "--json",
        ])
        .output()
        .unwrap();
    assert!(
        add_tag.status.success(),
        "mora pkg add --git failed: {}",
        String::from_utf8_lossy(&add_tag.stderr)
    );
    let add_json: Value = serde_json::from_slice(&add_tag.stdout).unwrap();
    assert_eq!(add_json["source"], "git");
    assert_eq!(add_json["tag"], "v0.1.0");

    let list_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .args(["pkg", "list", "--json"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["dependencies"][0]["source"], "git");
    assert_eq!(list_json["dependencies"][0]["tag"], "v0.1.0");

    let lock_out = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "lock", "--json"])
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "mora pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_json: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_json["packages"][0]["source"], "git");
    assert_eq!(lock_json["packages"][0]["rev"], sha1);
    assert_eq!(
        lock_json["packages"][0]["sha256"].as_str().unwrap().len(),
        64
    );
    let lock_text = fs::read_to_string(app_dir.join("mora.lock")).unwrap();
    assert!(
        lock_text.contains("source = \"git\"") && !lock_text.contains(cache_dir.to_string_lossy().as_ref()),
        "unexpected mora.lock contents: {}",
        lock_text
    );

    fs::write(
        app_dir.join("src/main.mr"),
        r#"
import "mathgit"
import "mathgit/extra"

fn main() {
    let x = ones(4)
    print(pkg_scale(x))
    print(pkg_tag())
}
"#,
    )
    .unwrap();

    let pkg_chk = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "check"])
        .output()
        .unwrap();
    assert!(
        pkg_chk.status.success(),
        "mora pkg check failed: {}",
        String::from_utf8_lossy(&pkg_chk.stderr)
    );

    let run_v1 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .arg("run")
        .output()
        .unwrap();
    assert!(
        run_v1.status.success(),
        "mora run v1 failed: {}",
        String::from_utf8_lossy(&run_v1.stderr)
    );
    let out_v1 = String::from_utf8_lossy(&run_v1.stdout).replace("\r\n", "\n");
    assert_eq!(out_v1.trim(), "8\n101");

    let bld_bundle = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .output()
        .unwrap();
    assert!(
        bld_bundle.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&bld_bundle.stderr)
    );
    let bbytes = fs::read(&bundle_bin).unwrap();
    assert!(bbytes.ends_with(b"MORA_BUNDLE_V02!"));

    // Bundled executable runs cleanly even without any git cache directory
    let run_bundle = Command::new(&bundle_bin)
        .env("MORA_PKG_CACHE", dir.file("nonexistent_cache"))
        .output()
        .unwrap();
    assert!(run_bundle.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_bundle.stdout).replace("\r\n", "\n"),
        out_v1
    );

    let bld_native = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["build", "--native", "-o"])
        .arg(&native_bin)
        .output()
        .unwrap();
    assert!(
        bld_native.status.success(),
        "mora build --native failed: {}",
        String::from_utf8_lossy(&bld_native.stderr)
    );
    let run_native = Command::new(&native_bin).output().unwrap();
    assert!(run_native.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_native.stdout).replace("\r\n", "\n"),
        out_v1
    );

    // Switch dependency to `--branch main` and re-lock -> resolves commit 2
    let add_branch = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "add", "mathgit", "--git", &repo_url, "--branch", "main"])
        .output()
        .unwrap();
    assert!(
        add_branch.status.success(),
        "mora pkg add --branch failed: {}",
        String::from_utf8_lossy(&add_branch.stderr)
    );
    let lock_v2 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "lock", "--json"])
        .output()
        .unwrap();
    assert!(lock_v2.status.success());
    let lock_v2_json: Value = serde_json::from_slice(&lock_v2.stdout).unwrap();
    assert_eq!(lock_v2_json["packages"][0]["rev"], sha2);

    let run_v2 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .arg("run")
        .output()
        .unwrap();
    assert!(run_v2.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run_v2.stdout)
            .replace("\r\n", "\n")
            .trim(),
        "12\n202"
    );
}

#[test]
fn p28_phase4_pkg_registry_publish_and_install() {
    use std::collections::HashMap;
    use std::sync::Mutex;

    let dir = TempDirGuard::new("p28_pkg_registry");
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock pkg registry");
    let reg_addr = std_listener.local_addr().unwrap();
    let reg_url = format!("http://{}", reg_addr);
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);
    let store: Arc<Mutex<HashMap<(String, String), String>>> = Arc::new(Mutex::new(HashMap::new()));
    let store_srv = Arc::clone(&store);

    let srv_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");
        rt.block_on(async move {
            std_listener.set_nonblocking(true).unwrap();
            let listener = TcpListener::from_std(std_listener).unwrap();
            while !stop_srv.load(Ordering::Relaxed) {
                let accepted = tokio::select! {
                    res = listener.accept() => res,
                    _ = tokio::time::sleep(Duration::from_millis(15)) => continue,
                };
                let Ok((mut s, _)) = accepted else {
                    break;
                };
                let store_conn = Arc::clone(&store_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos;
                        }
                    };
                    let head_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let mut lines = head_str.split("\r\n");
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let mut cl = 0usize;
                    let mut auth = String::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                cl = v.trim().parse().unwrap_or(0);
                            } else if k.trim().eq_ignore_ascii_case("authorization") {
                                auth = v.trim().to_string();
                            }
                        }
                    }
                    let body_start = header_end + 4;
                    while buf.len() < body_start + cl {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body_str =
                        String::from_utf8_lossy(&buf[body_start..body_start + cl]).into_owned();

                    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
                    if segs.len() == 4 && segs[0] == "v1" && segs[1] == "packages" {
                        let key = (segs[2].to_string(), segs[3].to_string());
                        if method == "PUT" {
                            if auth != "Bearer tok-pub-1" {
                                let _ = s
                                    .write_all(
                                        b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nunauthorized",
                                    )
                                    .await;
                            } else {
                                store_conn.lock().unwrap().insert(key, body_str);
                                let _ = s
                                    .write_all(
                                        b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}",
                                    )
                                    .await;
                            }
                        } else if method == "GET" {
                            let found = store_conn.lock().unwrap().get(&key).cloned();
                            if let Some(payload) = found {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = s.write_all(hdr.as_bytes()).await;
                                let _ = s.write_all(payload.as_bytes()).await;
                            } else {
                                let _ = s
                                    .write_all(
                                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                                    )
                                    .await;
                            }
                        }
                    }
                    let _ = s.flush().await;
                });
            }
        });
    });

    // 1. Create publishable library package `vecmath`
    let lib_dir = dir.file("vecmath");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    fs::write(
        lib_dir.join("mora.toml"),
        "[package]\nname = \"vecmath\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\ndescription = \"Vector math\"\n\n[dependencies]\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "fn dot2(a: i64, b: i64, c: i64, d: i64) -> i64 {\n    return a * c + b * d\n}\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/extra.mr"),
        "fn sq(x: i64) -> i64 {\n    return x * x\n}\n",
    )
    .unwrap();

    let lib_manifest = lib_dir.join("mora.toml");
    let dry_out = Command::new(mora_bin())
        .args(["publish", "--dry-run", "--json", "--manifest"])
        .arg(&lib_manifest)
        .output()
        .unwrap();
    assert!(
        dry_out.status.success(),
        "dry-run publish failed: {}",
        String::from_utf8_lossy(&dry_out.stderr)
    );
    let dry_json: Value = serde_json::from_slice(&dry_out.stdout).unwrap();
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["name"], "vecmath");
    assert_eq!(dry_json["version"], "0.1.0");
    assert_eq!(dry_json["files"], 3);
    let expected_sha = dry_json["sha256"].as_str().unwrap().to_string();

    let pub_out = Command::new(mora_bin())
        .args(["pkg", "publish", "--json", "--registry"])
        .arg(&reg_url)
        .args(["--token", "tok-pub-1", "--manifest"])
        .arg(&lib_manifest)
        .output()
        .unwrap();
    assert!(
        pub_out.status.success(),
        "publish failed: {}",
        String::from_utf8_lossy(&pub_out.stderr)
    );
    let pub_json: Value = serde_json::from_slice(&pub_out.stdout).unwrap();
    assert_eq!(pub_json["dry_run"], false);
    assert_eq!(pub_json["sha256"], expected_sha);

    // 2. Consumer project adds registry dep, locks, checks, runs, bundles, and compiles native C99
    let app_dir = dir.file("consumer");
    let cache_dir = dir.file("pkg_cache");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let app_manifest = app_dir.join("mora.toml");
    fs::write(
        &app_manifest,
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\n",
    )
    .unwrap();
    let app_main = app_dir.join("src/main.mr");
    fs::write(
        &app_main,
        r#"
import "vecmath"
import "vecmath/extra"

fn main() {
    let d = dot2(3, 4, 5, 6)
    let s = sq(7)
    if d != 39 || s != 49 {
        print("BAD")
    } else {
        print("REG_PKG_OK:" + str(d + s))
    }
}
"#,
    )
    .unwrap();

    let add_out = Command::new(mora_bin())
        .args(["pkg", "add", "vecmath", "--version", "0.1.0", "--registry"])
        .arg(&reg_url)
        .args(["--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "pkg add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    let lock_out = Command::new(mora_bin())
        .args(["pkg", "lock", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_json: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_json["packages"][0]["source"], "registry");
    assert_eq!(lock_json["packages"][0]["version"], "0.1.0");
    assert_eq!(lock_json["packages"][0]["sha256"], expected_sha);

    let list_out = Command::new(mora_bin())
        .args(["pkg", "list", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_json: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_json["dependencies"][0]["source"], "registry");

    let chk_out = Command::new(mora_bin())
        .args(["pkg", "check", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        chk_out.status.success(),
        "pkg check failed: {}",
        String::from_utf8_lossy(&chk_out.stderr)
    );

    // Stop mock registry server to prove offline cache execution works cleanly across run, build, and --native
    stop_flag.store(true, Ordering::Relaxed);
    srv_thread.join().unwrap();

    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "offline mora run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "REG_PKG_OK:88");

    let bundle_bin = dir.file("p28_bundle_bin");
    let build_out = Command::new(mora_bin())
        .args(["build"])
        .arg(&app_main)
        .arg("-o")
        .arg(&bundle_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_bundle = Command::new(&bundle_bin).output().unwrap();
    assert!(exec_bundle.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_bundle.stdout).trim(),
        "REG_PKG_OK:88"
    );

    let nat_bin = dir.file("p28_native_bin");
    let nat_out = Command::new(mora_bin())
        .args(["build", "--native"])
        .arg(&app_main)
        .arg("-o")
        .arg(&nat_bin)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        nat_out.status.success(),
        "mora build --native failed: {}",
        String::from_utf8_lossy(&nat_out.stderr)
    );
    let exec_nat = Command::new(&nat_bin).output().unwrap();
    assert!(exec_nat.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_nat.stdout).trim(),
        "REG_PKG_OK:88"
    );
}

#[test]
fn p29_mora_registry_server_e2e() {
    struct ChildGuard(Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn http_get_sync_with_accept(addr: &str, path: &str, accept: &str) -> Result<(u16, String), String> {
        let mut stream = std::net::TcpStream::connect(addr).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nAccept: {}\r\nConnection: close\r\n\r\n",
            path, addr, accept
        );
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut raw = String::new();
        stream.read_to_string(&mut raw).map_err(|e| e.to_string())?;
        let Some((head, body)) = raw.split_once("\r\n\r\n") else {
            return Err(format!("malformed HTTP response: {}", raw));
        };
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| format!("missing HTTP status line: {}", head))?;
        Ok((status, body.to_string()))
    }

    fn http_get_sync(addr: &str, path: &str) -> Result<(u16, String), String> {
        http_get_sync_with_accept(addr, path, "application/json")
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let reg_entry = root.join("registry/src/main.mr");
    let reg_test = root.join("registry/tests/registry_test.mr");

    // 1. Check & run registry's own Mora unit test suite
    let chk_reg = Command::new(mora_bin())
        .args(["check"])
        .arg(&reg_entry)
        .output()
        .unwrap();
    assert!(
        chk_reg.status.success(),
        "mora check registry/src/main.mr failed: {}",
        String::from_utf8_lossy(&chk_reg.stderr)
    );

    let test_reg = Command::new(mora_bin())
        .args(["test"])
        .arg(&reg_test)
        .output()
        .unwrap();
    assert!(
        test_reg.status.success(),
        "mora test registry/tests/registry_test.mr failed: {}",
        String::from_utf8_lossy(&test_reg.stderr)
    );

    // 2. Bundle registry server into standalone binary & launch on ephemeral loopback port
    let dir = TempDirGuard::new("p29_mora_registry_e2e");
    let reg_bin = dir.file("mora-registry");
    let build_reg = Command::new(mora_bin())
        .args(["build"])
        .arg(&reg_entry)
        .arg("-o")
        .arg(&reg_bin)
        .output()
        .unwrap();
    assert!(
        build_reg.status.success(),
        "mora build registry/src/main.mr failed: {}",
        String::from_utf8_lossy(&build_reg.stderr)
    );

    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let bind_addr = probe.local_addr().unwrap().to_string();
    drop(probe);

    let db_path = dir.file("registry.db");
    let token = "e2e-reg-secret";
    let child = Command::new(&reg_bin)
        .env("MORA_REGISTRY_ADDR", &bind_addr)
        .env("MORA_REGISTRY_DB", &db_path)
        .env("MORA_REGISTRY_TOKEN", token)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mora-registry");
    let _srv = ChildGuard(child);

    let mut healthy = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok((200, body)) = http_get_sync(&bind_addr, "/health") {
            let v: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["ok"], true);
            assert_eq!(v["service"], "mora-registry");
            assert_eq!(v["protocol"], "mora-pkg-v1");
            healthy = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(healthy, "mora-registry failed to pass /health within timeout");

    let reg_url = format!("http://{}", bind_addr);

    // 3. Create sample library package containing multi-byte UTF-8 comment to prove SHA-256 parity
    let lib_dir = dir.file("reg_math");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    let lib_manifest = lib_dir.join("mora.toml");
    fs::write(
        &lib_manifest,
        "[package]\nname = \"reg_math\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\ndescription = \"Registry E2E math helper\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.mr"),
        "// Halo dunia: μ = 3.14\nfn triple(x: i64) -> i64 {\n    return x * 3\n}\n",
    )
    .unwrap();

    // 4. Unauthorized publish must fail (401)
    let bad_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&lib_manifest)
        .args(["--registry", &reg_url, "--token", "wrong-token"])
        .output()
        .unwrap();
    assert!(!bad_pub.status.success(), "wrong token should be rejected");
    let bad_err = String::from_utf8_lossy(&bad_pub.stderr);
    assert!(bad_err.contains("401"), "expected HTTP 401, got: {}", bad_err);

    // 5. Authorized publish succeeds (201) and re-publish returns 409 Conflict
    let ok_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&lib_manifest)
        .args(["--registry", &reg_url, "--token", token, "--json"])
        .output()
        .unwrap();
    assert!(
        ok_pub.status.success(),
        "publish failed: stderr={} stdout={}",
        String::from_utf8_lossy(&ok_pub.stderr),
        String::from_utf8_lossy(&ok_pub.stdout)
    );
    let pub_json: Value = serde_json::from_slice(&ok_pub.stdout).unwrap();
    let expected_sha = pub_json["sha256"].as_str().unwrap().to_string();

    let dup_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&lib_manifest)
        .args(["--registry", &reg_url, "--token", token])
        .output()
        .unwrap();
    assert!(!dup_pub.status.success(), "duplicate publish should fail");
    let dup_err = String::from_utf8_lossy(&dup_pub.stderr);
    assert!(dup_err.contains("409"), "expected HTTP 409, got: {}", dup_err);

    // 6. Query GET /v1/packages and GET /v1/packages/reg_math
    let (list_st, list_body) = http_get_sync(&bind_addr, "/v1/packages").unwrap();
    assert_eq!(list_st, 200);
    let list_val: Value = serde_json::from_str(&list_body).unwrap();
    assert_eq!(list_val["count"], 1);
    assert_eq!(list_val["packages"][0]["name"], "reg_math");
    assert_eq!(list_val["packages"][0]["latest_version"], "0.1.0");

    let (det_st, det_body) = http_get_sync(&bind_addr, "/v1/packages/reg_math").unwrap();
    assert_eq!(det_st, 200);
    let det_val: Value = serde_json::from_str(&det_body).unwrap();
    assert_eq!(det_val["name"], "reg_math");
    assert_eq!(det_val["versions"][0]["sha256"], expected_sha);

    // 6b. Web/JSON index at GET /
    let (idx_html_st, idx_html) = http_get_sync_with_accept(&bind_addr, "/", "text/html").unwrap();
    assert_eq!(idx_html_st, 200);
    assert!(idx_html.contains("<!doctype html>"));
    assert!(idx_html.contains("mora-registry"));
    assert!(idx_html.contains("reg_math"));

    let (idx_json_st, idx_json_body) =
        http_get_sync_with_accept(&bind_addr, "/", "application/json").unwrap();
    assert_eq!(idx_json_st, 200);
    let idx_val: Value = serde_json::from_str(&idx_json_body).unwrap();
    assert_eq!(idx_val["service"], "mora-registry");
    assert_eq!(idx_val["packages"], 1);

    // 6c. Guarded server validates max_body_bytes (413) and rolling publish rate limit (429)
    let probe2 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let guard_addr = probe2.local_addr().unwrap().to_string();
    drop(probe2);
    let guard_db = dir.file("registry_guard.db");
    let guard_child = Command::new(&reg_bin)
        .env("MORA_REGISTRY_ADDR", &guard_addr)
        .env("MORA_REGISTRY_DB", &guard_db)
        .env("MORA_REGISTRY_TOKEN", token)
        .env("MORA_REGISTRY_MAX_BODY_BYTES", "1024")
        .env("MORA_REGISTRY_PUBLISH_RATE_LIMIT", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn guarded mora-registry");
    let _guard_srv = ChildGuard(guard_child);

    let mut guard_healthy = false;
    let g_deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < g_deadline {
        if let Ok((200, _)) = http_get_sync(&guard_addr, "/health") {
            guard_healthy = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(guard_healthy, "guarded mora-registry failed to pass /health");
    let guard_url = format!("http://{}", guard_addr);

    let big_dir = dir.file("big_pkg");
    fs::create_dir_all(big_dir.join("src")).unwrap();
    let big_manifest = big_dir.join("mora.toml");
    fs::write(
        &big_manifest,
        "[package]\nname = \"big_pkg\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(
        big_dir.join("src/lib.mr"),
        format!("// {}\nfn big() -> i64 {{\n    return 1\n}}\n", "x".repeat(1200)),
    )
    .unwrap();
    let big_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&big_manifest)
        .args(["--registry", &guard_url, "--token", token])
        .output()
        .unwrap();
    assert!(!big_pub.status.success(), "oversized publish should fail with 413");
    assert!(
        String::from_utf8_lossy(&big_pub.stderr).contains("413"),
        "expected HTTP 413, got: {}",
        String::from_utf8_lossy(&big_pub.stderr)
    );

    let small1_dir = dir.file("sm1");
    fs::create_dir_all(small1_dir.join("src")).unwrap();
    let small1_manifest = small1_dir.join("mora.toml");
    fs::write(
        &small1_manifest,
        "[package]\nname = \"sm1\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(small1_dir.join("src/lib.mr"), "fn a() -> i64 {\n    return 1\n}\n").unwrap();
    let sm1_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&small1_manifest)
        .args(["--registry", &guard_url, "--token", token])
        .output()
        .unwrap();
    assert!(
        sm1_pub.status.success(),
        "first small publish failed: {}",
        String::from_utf8_lossy(&sm1_pub.stderr)
    );

    let small2_dir = dir.file("sm2");
    fs::create_dir_all(small2_dir.join("src")).unwrap();
    let small2_manifest = small2_dir.join("mora.toml");
    fs::write(
        &small2_manifest,
        "[package]\nname = \"sm2\"\nversion = \"0.1.0\"\nentry = \"src/lib.mr\"\n",
    )
    .unwrap();
    fs::write(small2_dir.join("src/lib.mr"), "fn b() -> i64 {\n    return 2\n}\n").unwrap();
    let sm2_pub = Command::new(mora_bin())
        .args(["publish", "--manifest"])
        .arg(&small2_manifest)
        .args(["--registry", &guard_url, "--token", token])
        .output()
        .unwrap();
    assert!(!sm2_pub.status.success(), "second rapid publish should fail with 429");
    assert!(
        String::from_utf8_lossy(&sm2_pub.stderr).contains("429"),
        "expected HTTP 429, got: {}",
        String::from_utf8_lossy(&sm2_pub.stderr)
    );

    // 7. Consumer project installs, locks, checks, and executes from mora-registry
    let app_dir = dir.file("consumer");
    let cache_dir = dir.file("pkg_cache");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let app_manifest = app_dir.join("mora.toml");
    fs::write(
        &app_manifest,
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n\n[dependencies]\n",
    )
    .unwrap();
    let app_main = app_dir.join("src/main.mr");
    fs::write(
        &app_main,
        "import \"reg_math\"\n\nfn main() {\n    print(\"SELF_HOST_REG:\" + str(triple(14)))\n}\n",
    )
    .unwrap();

    let add_out = Command::new(mora_bin())
        .args(["pkg", "add", "reg_math", "--version", "0.1.0", "--registry", &reg_url, "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "pkg add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    let lock_out = Command::new(mora_bin())
        .args(["pkg", "lock", "--manifest"])
        .arg(&app_manifest)
        .arg("--json")
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        lock_out.status.success(),
        "pkg lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );
    let lock_val: Value = serde_json::from_slice(&lock_out.stdout).unwrap();
    assert_eq!(lock_val["packages"][0]["sha256"], expected_sha);

    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&app_main)
        .env("MORA_PKG_CACHE", &cache_dir)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "consumer run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "SELF_HOST_REG:42");
}

#[test]
fn p62_test_fast_parallel_and_docker_generator() {
    let fast_out = Command::new(mora_bin())
        .args([
            "test",
            "--fast",
            "packages/ai/ai-router/tests/ai_router_test.mr",
            "packages/ai/optim/tests/optim_test.mr",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        fast_out.status.success(),
        "mora test --fast failed: {}",
        String::from_utf8_lossy(&fast_out.stderr)
    );
    let fast_val: Value = serde_json::from_slice(&fast_out.stdout).unwrap();
    assert_eq!(fast_val["ok"], true);
    assert!(fast_val["passed"].as_u64().unwrap_or(0) >= 8);
    assert_eq!(fast_val["failed"], 0);

    let dir = std::env::temp_dir().join("mora_p62_docker_gen");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("mora.toml"),
        "[package]\nname = \"svc\"\nversion = \"0.1.0\"\nentry = \"src/server.mr\"\n",
    )
    .unwrap();
    fs::write(dir.join("src/server.mr"), "fn main() { print(\"ok\") }\n").unwrap();

    let docker_out = Command::new(mora_bin())
        .args(["docker"])
        .arg(&dir)
        .args(["--port", "9000", "--json"])
        .output()
        .unwrap();
    assert!(
        docker_out.status.success(),
        "mora docker failed: {}",
        String::from_utf8_lossy(&docker_out.stderr)
    );
    let docker_val: Value = serde_json::from_slice(&docker_out.stdout).unwrap();
    assert_eq!(docker_val["ok"], true);
    assert_eq!(docker_val["entry"], "src/server.mr");
    assert_eq!(docker_val["mode"], "native");
    assert_eq!(docker_val["port"], 9000);

    let df = fs::read_to_string(dir.join("Dockerfile")).unwrap();
    assert!(df.contains("FROM debian:bookworm-slim AS builder"));
    assert!(df.contains("mora build src/server.mr -o /out/app --native --portable"));
    assert!(df.contains("EXPOSE 9000"));
    assert!(df.contains("USER mora"));
}

#[test]
fn wasm_build_rejects_non_wasm_output_from_custom_cc() {
    let dir = std::env::temp_dir().join(format!("mora_wasm_magic_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("app.mr");
    let out_wasm = dir.join("app.wasm");
    fs::write(&mr, "fn main() { print(\"hi\") }\n").unwrap();

    // A host cc exits 0 but writes a native binary, not a Wasm module.
    let out = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr)
        .arg("-o")
        .arg(&out_wasm)
        .arg("--wasm")
        .env("MORA_WASM_CC", "cc")
        .output()
        .unwrap();
    assert!(!out.status.success(), "build must fail for non-wasm output");
    assert!(String::from_utf8_lossy(&out.stderr).contains("bukan modul Wasm"));
    assert!(!out_wasm.exists(), "bogus .wasm must be removed");
}

#[test]
fn p63_wasm_emit_c_and_packages_media_webview() {
    let dir = std::env::temp_dir().join("mora_p63_wasm_emit_c");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("app.mr");
    let out_c = dir.join("app_wasm.c");
    fs::write(&mr, "fn main() { print(\"wasm-ready\") }\n").unwrap();

    let out = Command::new(mora_bin())
        .args(["build"])
        .arg(&mr)
        .arg("-o")
        .arg(&out_c)
        .args(["--wasm", "--emit-c"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "mora build --wasm --emit-c failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let c_src = fs::read_to_string(&out_c).unwrap();
    assert!(c_src.contains("mora_fn_main"));

    let test_out = Command::new(mora_bin())
        .args([
            "test",
            "packages/ui/webview/tests/webview_test.mr",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        test_out.status.success(),
        "webview test failed: {}",
        String::from_utf8_lossy(&test_out.stderr)
    );
    let val: Value = serde_json::from_slice(&test_out.stdout).unwrap();
    assert_eq!(val["ok"], true);
    assert_eq!(val["failed"], 0);
}

#[test]
fn p65_bytes_endian_path_and_media_package() {
    let media_out = Command::new(mora_bin())
        .args(["test", "packages/media/tests/media_test.mr", "--json"])
        .output()
        .unwrap();
    assert!(
        media_out.status.success(),
        "packages/media test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&media_out.stdout),
        String::from_utf8_lossy(&media_out.stderr)
    );
    let val: Value = serde_json::from_slice(&media_out.stdout).unwrap();
    assert_eq!(val["ok"], true);
    assert_eq!(val["passed"], 4);
    assert_eq!(val["failed"], 0);

    let dir = std::env::temp_dir().join("mora_p65_path_bytes");
    let _ = fs::create_dir_all(&dir);
    let mr = dir.join("check_path_bytes.mr");
    fs::write(
        &mr,
        r#"
fn main() {
    let p = path.normalize(path.join("/usr/local", "./bin/../lib/mora.mr"))
    let b = bytes.write_u16_be(0x1234) + bytes.write_u32_be(0xdeadbeef)
    print(p + "|" + path.basename(p) + "|" + path.extension(p) + "|" + str(path.is_abs(p)) + "|" + str(bytes.read_u16_be(b, 0)) + "|" + str(bytes.read_u32_be(b, 2)))
}
"#,
    )
    .unwrap();
    let run_out = Command::new(mora_bin())
        .args(["run"])
        .arg(&mr)
        .output()
        .unwrap();
    assert!(
        run_out.status.success(),
        "path/bytes run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_out.stdout).trim(),
        "/usr/local/lib/mora.mr|mora.mr|mr|true|4660|3735928559"
    );
}

#[test]
fn p66_lto_native_and_mora_bench() {
    let dir = std::env::temp_dir().join("mora_p66_lto_bench");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // 1. Verify `mora build --native --lto` produces a working native executable
    let lto_mr = dir.join("lto_hello.mr");
    let lto_bin = dir.join(if cfg!(windows) { "lto_hello.exe" } else { "lto_hello" });
    fs::write(
        &lto_mr,
        r#"
fn add(a: i64, b: i64) -> i64 {
    return a + b
}

fn main() {
    print("lto:" + str(add(19, 23)))
}
"#,
    )
    .unwrap();

    let build_out = Command::new(mora_bin())
        .args(["build", "--native", "--lto", "--no-cache", "-o"])
        .arg(&lto_bin)
        .arg(&lto_mr)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "mora build --native --lto failed: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let exec_out = Command::new(&lto_bin).output().unwrap();
    assert!(
        exec_out.status.success(),
        "lto binary execution failed: {}",
        String::from_utf8_lossy(&exec_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&exec_out.stdout).trim(), "lto:42");

    // 2. Verify `mora bench` runs `fn bench_*` and emits structured JSON
    let bench_mr = dir.join("micro.mr");
    fs::write(
        &bench_mr,
        r#"
fn bench_sum() {
    var acc = 0
    var i = 0
    while i < 200 {
        acc = acc + i
        i = i + 1
    }
}

fn helper_ignored() {
    let x = 1 + 1
}
"#,
    )
    .unwrap();

    let bench_out = Command::new(mora_bin())
        .args(["bench"])
        .arg(&bench_mr)
        .args(["--iters", "10", "--warmup", "2", "--json"])
        .output()
        .unwrap();
    assert!(
        bench_out.status.success(),
        "mora bench failed: {}",
        String::from_utf8_lossy(&bench_out.stderr)
    );
    let val: Value = serde_json::from_slice(&bench_out.stdout).unwrap();
    assert_eq!(val["total"], 1);
    let benches = val["benchmarks"].as_array().unwrap();
    assert_eq!(benches.len(), 1);
    assert_eq!(benches[0]["name"], "bench_sum");
    assert_eq!(benches[0]["iters"], 10);
    assert!(benches[0]["avg_ns"].as_f64().unwrap() > 0.0);
    assert!(benches[0]["ops_per_sec"].as_f64().unwrap() > 0.0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p71_pkg_add_github_shorthand() {
    let dir = std::env::temp_dir().join("mora_p71_pkg_shorthand");
    let _ = fs::remove_dir_all(&dir);
    let repo_dir = dir.join("mediora");
    let app_dir = dir.join("app");
    let cache_dir = dir.join("cache");
    fs::create_dir_all(repo_dir.join("src")).unwrap();
    fs::create_dir_all(&app_dir).unwrap();
    fs::create_dir_all(&cache_dir).unwrap();

    fs::write(
        repo_dir.join("mora.toml"),
        "[package]\nname = \"mediora\"\nversion = \"0.1.0\"\nentry = \"src/mediora.mr\"\n",
    )
    .unwrap();
    fs::write(repo_dir.join("src").join("mediora.mr"), "fn hello() -> str { return \"ok\" }\n").unwrap();

    for args in [
        vec!["init"],
        vec!["config", "user.email", "ci@mora.local"],
        vec!["config", "user.name", "Mora CI"],
        vec!["add", "."],
        vec!["commit", "-m", "init"],
        vec!["tag", "v0.1.0"],
    ] {
        let st = Command::new("git").current_dir(&repo_dir).args(&args).status().unwrap();
        assert!(st.success(), "git {:?} failed", args);
    }

    let manifest_path = app_dir.join("mora.toml");
    fs::write(
        &manifest_path,
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nentry = \"src/main.mr\"\n",
    )
    .unwrap();

    let repo_url = format!("file://{}@v0.1.0", repo_dir.to_string_lossy().replace('\\', "/"));
    let out1 = Command::new(mora_bin())
        .current_dir(&app_dir)
        .env("MORA_PKG_CACHE", &cache_dir)
        .args(["pkg", "add", &repo_url, "--manifest"])
        .arg(&manifest_path)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out1.status.success(),
        "pkg add shorthand failed: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let v1: Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_eq!(v1["added"], "mediora");
    assert_eq!(v1["source"], "git");
    assert_eq!(v1["tag"], "v0.1.0");

    let toml_text = fs::read_to_string(&manifest_path).unwrap();
    assert!(toml_text.contains("mediora"));
    assert!(toml_text.contains("v0.1.0"));

    let _ = fs::remove_dir_all(&dir);
}
