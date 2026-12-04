// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use super::*;
use super::protocol::{compute_line_starts, encode_path_str_to_uri};
use super::semantic_tokens::*;
    use std::fs;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static LSP_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct LspTempDir(PathBuf);
    impl LspTempDir {
        fn new() -> Self {
            let n = LSP_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("mora_lsp_{}_{}", std::process::id(), n));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for LspTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn frame(msg: &Value) -> Vec<u8> {
        let mut out = Vec::new();
        write_lsp_message(&mut out, msg).unwrap();
        out
    }

    fn read_all_messages(raw: &[u8]) -> Vec<Value> {
        let mut cur = Cursor::new(raw);
        let mut out = Vec::new();
        while let Some(v) = read_lsp_message(&mut cur).unwrap() {
            out.push(v);
        }
        out
    }

    #[test]
    fn lsp_handles_diagnostics_hover_definition_format_symbols_and_completion() {
        let dir = LspTempDir::new();
        let helper_path = dir.0.join("helper.mr");
        let main_path = dir.0.join("main.mr");
        fs::write(
            &helper_path,
            "fn layer(x: f32[2, 4]) -> f32[2, 4] {\n    return rmsnorm(x, ones(4), 0.00001)\n}\n",
        )
        .unwrap();
        let valid_main = "import \"./helper.mr\"\nfn run_me(x: f32[2, 4]) -> f32[2, 4] {\n    let y = layer(x)\n    return y\n}\n";
        fs::write(&main_path, valid_main).unwrap();

        let main_uri = path_to_uri(&main_path);
        let helper_uri = path_to_uri(&helper_path);

        let mut reqs = Vec::new();
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": main_uri, "languageId": "mora", "version": 1, "text": valid_main } }
        })));
        // Hover over `y` on line 3 (`return y`, line0=3, char=11)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 3, "character": 11 } }
        })));
        // Definition of `layer` on line 2 (`let y = layer(x)`, line0=2, char=13)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 2, "character": 13 } }
        })));
        // Definition of `x` on line 2 (`layer(x)`, line0=2, char=18) -> param line 1
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 2, "character": 18 } }
        })));
        // Document symbols
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/documentSymbol",
            "params": { "textDocument": { "uri": main_uri } }
        })));
        // Introduce formatting + E0301 error via didChange
        let broken_main = "import \"./helper.mr\"\nfn run_me(){\nlet bad=zeros(2,3)@zeros(5,2)\nreturn\n}\n";
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": main_uri, "version": 2 },
                "contentChanges": [{ "text": broken_main }]
            }
        })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 6, "method": "textDocument/formatting",
            "params": { "textDocument": { "uri": main_uri } }
        })));
        // Completion after `gguf.`
        let comp_doc = "fn f() {\n    gguf.\n}\n";
        let comp_uri = path_to_uri(&dir.0.join("comp.mr"));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": comp_uri, "languageId": "mora", "version": 1, "text": comp_doc } }
        })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "textDocument/completion",
            "params": { "textDocument": { "uri": comp_uri }, "position": { "line": 1, "character": 9 } }
        })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "id": 8, "method": "shutdown", "params": null })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "exit", "params": null })));

        let mut resp_buf = Vec::new();
        let exit_code = serve_lsp(Cursor::new(reqs), &mut resp_buf).unwrap();
        assert_eq!(exit_code, 0);

        let msgs = read_all_messages(&resp_buf);
        let find_id = |target: i64| -> &Value {
            msgs.iter()
                .find(|m| m.get("id").and_then(|v| v.as_i64()) == Some(target))
                .expect("missing response id")
        };

        assert!(find_id(1)["result"]["capabilities"]["hoverProvider"].as_bool().unwrap());
        let hover_val = find_id(2)["result"]["contents"]["value"].as_str().unwrap();
        assert!(hover_val.contains("y: f32[2, 4]"), "got hover: {}", hover_val);

        let def_layer = &find_id(3)["result"];
        assert_eq!(def_layer["uri"].as_str().unwrap(), helper_uri);
        assert_eq!(def_layer["range"]["start"]["line"].as_u64().unwrap(), 0);

        let def_x = &find_id(4)["result"];
        assert_eq!(def_x["uri"].as_str().unwrap(), main_uri);
        assert_eq!(def_x["range"]["start"]["line"].as_u64().unwrap(), 1);

        let syms = find_id(5)["result"].as_array().unwrap();
        assert_eq!(syms[0]["name"].as_str().unwrap(), "run_me");

        // PublishDiagnostics for valid then broken
        let diags: Vec<&Value> = msgs
            .iter()
            .filter(|m| {
                m.get("method").and_then(|v| v.as_str()) == Some("textDocument/publishDiagnostics")
                    && m["params"]["uri"].as_str() == Some(main_uri.as_str())
            })
            .collect();
        assert!(diags[0]["params"]["diagnostics"].as_array().unwrap().is_empty());
        let err_codes: Vec<&str> = diags[1]["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["code"].as_str())
            .collect();
        assert!(err_codes.contains(&"E0301"), "expected E0301, got {:?}", err_codes);

        let fmt_edits = find_id(6)["result"].as_array().unwrap();
        assert_eq!(fmt_edits.len(), 1);
        assert!(fmt_edits[0]["newText"].as_str().unwrap().contains("fn run_me() {"));

        let comp_labels: Vec<&str> = find_id(7)["result"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["label"].as_str())
            .collect();
        assert!(comp_labels.contains(&"load"));
        assert!(comp_labels.contains(&"save"));
        assert!(find_id(8)["result"].is_null());
    }

    fn apply_lsp_text_edits(text: &str, edits: &[Value]) -> String {
        let starts = compute_line_starts(text);
        let pos_to_byte = |line0: usize, char_utf16: usize| -> usize {
            let line_start = starts[line0];
            let line_end = starts
                .get(line0 + 1)
                .map_or(text.len(), |&next| next.saturating_sub(1));
            let line_slice = &text[line_start..line_end];
            let mut acc_u16 = 0usize;
            for (byte_idx, ch) in line_slice.char_indices() {
                if acc_u16 >= char_utf16 {
                    return line_start + byte_idx;
                }
                acc_u16 += ch.len_utf16();
            }
            line_start + line_slice.len()
        };

        let mut byte_edits: Vec<(usize, usize, String)> = edits
            .iter()
            .map(|e| {
                let sl = e["range"]["start"]["line"].as_u64().unwrap() as usize;
                let sc = e["range"]["start"]["character"].as_u64().unwrap() as usize;
                let el = e["range"]["end"]["line"].as_u64().unwrap() as usize;
                let ec = e["range"]["end"]["character"].as_u64().unwrap() as usize;
                (
                    pos_to_byte(sl, sc),
                    pos_to_byte(el, ec),
                    e["newText"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        byte_edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let mut out = text.to_string();
        for (s, e, rep) in byte_edits {
            out.replace_range(s..e, &rep);
        }
        out
    }

    #[test]
    fn lsp_cross_file_references_rename_and_workspace_symbols() {
        let dir = LspTempDir::new();
        let pkg_dir = dir.0.join("deps/pkg_lib");
        fs::create_dir_all(&pkg_dir).unwrap();
        let pkg_lib = pkg_dir.join("lib.mr");
        fs::write(&pkg_lib, "fn pkg_fn(x: i64) -> i64 {\n    return x + 1\n}\n").unwrap();
        fs::write(
            dir.0.join("mora.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nentry = \"main.mr\"\n\n[dependencies]\npkg_lib = \"deps/pkg_lib/lib.mr\"\n",
        )
        .unwrap();

        let helper_path = dir.0.join("helper.mr");
        let helper_src = "schema Item {\n    label: str\n}\nfn helper_act(x: f32[2, 4]) -> f32[2, 4] {\n    let local_v = relu(x)\n    return rmsnorm(local_v, ones(4), 0.00001)\n}\n";
        fs::write(&helper_path, helper_src).unwrap();

        let main_path = dir.0.join("main.mr");
        let main_src = "import \"./helper.mr\"\nimport \"pkg_lib\"\nfn runner(x: f32[2, 4]) -> f32[2, 4] {\n    let local_v = 10\n    let it = Item { label: \"ok\" }\n    let _ = pkg_fn(local_v)\n    return helper_act(x)\n}\n";
        fs::write(&main_path, main_src).unwrap();

        let root_uri = path_to_uri(&dir.0);
        let main_uri = path_to_uri(&main_path);
        let helper_uri = path_to_uri(&helper_path);
        let pkg_uri = path_to_uri(&pkg_lib);

        let mut reqs = Vec::new();
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "rootUri": root_uri }
        })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} })));
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": main_uri, "languageId": "mora", "version": 1, "text": main_src } }
        })));
        // id=2: Go to definition on package import `"pkg_lib"` (line 1)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "textDocument/definition",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 1, "character": 10 } }
        })));
        // id=3: workspace/symbol query "helper"
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 3, "method": "workspace/symbol",
            "params": { "query": "helper" }
        })));
        // id=4: references for `helper_act` on line 6 (`return helper_act(x)`, char=12)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "textDocument/references",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 }, "context": { "includeDeclaration": true } }
        })));
        // id=5: prepareRename on keyword `return` (line 6, char=5) -> null
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "textDocument/prepareRename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 5 } }
        })));
        // id=6: prepareRename on `helper_act` -> placeholder
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 6, "method": "textDocument/prepareRename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 } }
        })));
        // id=7: cross-file rename `helper_act` -> `forward_act`
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 }, "newName": "forward_act" }
        })));
        // id=8: local rename `local_v` in main.mr -> must NOT touch helper.mr's `local_v`
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 8, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 3, "character": 9 }, "newName": "n_val" }
        })));
        // id=9: rename with reserved keyword `fn` -> error -32602
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 9, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 6, "character": 12 }, "newName": "fn" }
        })));
        // id=10: cross-file rename of schema `Item` -> `EntryItem` (line 4 `let it = Item { ... }`, char=14)
        reqs.extend(frame(&json!({
            "jsonrpc": "2.0", "id": 10, "method": "textDocument/rename",
            "params": { "textDocument": { "uri": main_uri }, "position": { "line": 4, "character": 14 }, "newName": "EntryItem" }
        })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "id": 11, "method": "shutdown", "params": null })));
        reqs.extend(frame(&json!({ "jsonrpc": "2.0", "method": "exit", "params": null })));

        let mut resp_buf = Vec::new();
        let exit_code = serve_lsp(Cursor::new(reqs), &mut resp_buf).unwrap();
        assert_eq!(exit_code, 0);
        let msgs = read_all_messages(&resp_buf);
        let find_id = |target: i64| -> &Value {
            msgs.iter()
                .find(|m| m.get("id").and_then(|v| v.as_i64()) == Some(target))
                .expect("missing response id")
        };

        let caps = &find_id(1)["result"]["capabilities"];
        assert!(caps["referencesProvider"].as_bool().unwrap());
        assert!(caps["workspaceSymbolProvider"].as_bool().unwrap());
        assert!(caps["renameProvider"]["prepareProvider"].as_bool().unwrap());

        assert_eq!(find_id(2)["result"]["uri"].as_str().unwrap(), pkg_uri);

        let wsyms = find_id(3)["result"].as_array().unwrap();
        assert!(wsyms.iter().any(|s| s["name"].as_str() == Some("helper_act")));

        let refs = find_id(4)["result"].as_array().unwrap();
        assert_eq!(refs.len(), 2);
        assert!(refs.iter().any(|r| r["uri"].as_str() == Some(main_uri.as_str())));
        assert!(refs.iter().any(|r| r["uri"].as_str() == Some(helper_uri.as_str())));

        assert!(find_id(5)["result"].is_null());
        assert_eq!(
            find_id(6)["result"]["placeholder"].as_str().unwrap(),
            "helper_act"
        );

        let fn_changes = find_id(7)["result"]["changes"].as_object().unwrap();
        assert_eq!(fn_changes.len(), 2);
        let patched_main = apply_lsp_text_edits(main_src, fn_changes[&main_uri].as_array().unwrap());
        let patched_helper =
            apply_lsp_text_edits(helper_src, fn_changes[&helper_uri].as_array().unwrap());
        assert!(patched_main.contains("return forward_act(x)"));
        assert!(patched_helper.contains("fn forward_act("));

        let local_changes = find_id(8)["result"]["changes"].as_object().unwrap();
        assert_eq!(local_changes.len(), 1);
        assert!(local_changes.contains_key(&main_uri));
        let local_patched =
            apply_lsp_text_edits(main_src, local_changes[&main_uri].as_array().unwrap());
        assert!(local_patched.contains("let n_val = 10"));
        assert!(local_patched.contains("pkg_fn(n_val)"));

        assert_eq!(find_id(9)["error"]["code"].as_i64(), Some(-32602));

        let schema_changes = find_id(10)["result"]["changes"].as_object().unwrap();
        assert!(schema_changes.contains_key(&main_uri));
        assert!(schema_changes.contains_key(&helper_uri));
    }

    #[test]
    fn lsp_code_actions_quick_fixes_produce_valid_mora() {
        let dir = LspTempDir::new();
        let cases: &[(&str, &str, &str)] = &[
            (
                "e0301_transpose.mr",
                "E0301",
                "fn f(a: f32[2, 3], b: f32[5, 3]) -> f32[2, 5] {\n    return a @ b\n}\n",
            ),
            (
                "e0301_dim.mr",
                "E0301",
                "fn f() -> f32[2, 2] {\n    return zeros(2, 3) @ zeros(5, 2)\n}\n",
            ),
            (
                "e0302_dim.mr",
                "E0302",
                "fn f(a: f32[2, 4]) -> f32[2, 4] {\n    return a + zeros(4, 2)\n}\n",
            ),
            (
                "e0303_sym.mr",
                "E0303",
                "fn f(a: f32[2, M], b: f32[K, 4]) -> f32[2, 4] {\n    return a @ b\n}\n",
            ),
            (
                "e0304_boundary.mr",
                "E0304",
                "fn f(n: i64) -> f32 {\n    let z = zeros(n, 4)\n    return sum(z)\n}\n",
            ),
            (
                "e0304_embed.mr",
                "E0304",
                "fn f(docs: list[str]) -> f32 {\n    let emb = llm.embed(docs)\n    return sum(emb)\n}\n",
            ),
            (
                "e0308_mut.mr",
                "E0308",
                "fn f() -> i64 {\n    let count = 1\n    count = 2\n    return count\n}\n",
            ),
        ];

        for (fname, expected_code, code) in cases {
            let file_path = dir.0.join(fname);
            fs::write(&file_path, code).unwrap();
            let uri = path_to_uri(&file_path);

            let mut server = LspServer::new();
            server.docs.insert(uri.clone(), (*code).to_string());
            let errs = server.analyze_uri(&uri).1.unwrap_err();
            let target_diag = errs
                .iter()
                .find(|d| d.code == *expected_code)
                .unwrap_or_else(|| {
                    panic!(
                        "case {} expected {}, got {:?}",
                        fname,
                        expected_code,
                        errs.iter().map(|d| &d.code).collect::<Vec<_>>()
                    )
                });

            let diag_line0 = target_diag.line.saturating_sub(1);
            let req = json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": diag_line0, "character": 0 },
                    "end": { "line": diag_line0, "character": 80 }
                },
                "context": { "diagnostics": [] }
            });
            let actions = server.handle_code_action(&req);
            let arr = actions.as_array().unwrap();
            assert!(!arr.is_empty(), "expected quick-fix actions for {}", fname);

            let edits = arr[0]["edit"]["changes"][&uri].as_array().unwrap();
            let patched = apply_lsp_text_edits(code, edits);
            let check_res = crate::check_source(fname, &patched);
            assert!(
                check_res.is_ok(),
                "quick-fix for {} produced invalid mora:\n{}\nerrs: {:?}",
                fname,
                patched,
                check_res.err()
            );
        }
    }

    #[test]
    fn lsp_semantic_tokens_aligned_with_design_roles() {
        let dir = LspTempDir::new();
        let file_path = dir.0.join("tokens.mr");
        let code = "// top comment\n/* multi\n   comment */\nschema Row {\n    score: f32\n}\nfn layer(x: f32[Batch, 4], y: f32[?N, 4]) -> f32[Batch, ?N] {\n    let w = x @ transpose(y)\n    return w\n}\n";
        fs::write(&file_path, code).unwrap();
        let uri = path_to_uri(&file_path);

        let mut server = LspServer::new();
        server.docs.insert(uri.clone(), code.to_string());
        let resp = server.handle_semantic_tokens_full(&json!({ "textDocument": { "uri": uri } }));
        let data = resp["data"].as_array().unwrap();
        assert_eq!(data.len() % 5, 0);

        let mut decoded = Vec::new();
        let mut cur_line = 0u32;
        let mut cur_col = 0u32;
        for chunk in data.as_chunks::<5>().0 {
            let dl = chunk[0].as_u64().unwrap() as u32;
            let dc = chunk[1].as_u64().unwrap() as u32;
            let len = chunk[2].as_u64().unwrap() as u32;
            let ttype = chunk[3].as_u64().unwrap() as u32;
            let mods = chunk[4].as_u64().unwrap() as u32;
            if dl == 0 {
                cur_col += dc;
            } else {
                cur_line += dl;
                cur_col = dc;
            }
            decoded.push((cur_line, cur_col, len, ttype, mods));
        }

        // Comments: line 0 `// top comment`, lines 1-2 `/* multi\n   comment */`
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 0 && t == ST_COMMENT));
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 1 && t == ST_COMMENT));
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 2 && t == ST_COMMENT));

        // Tensor dims `Batch` (`typeParameter`) & `?N` (`typeParameter` + `readonly` | `static`) on line 6
        assert!(decoded
            .iter()
            .any(|&(l, _, _, t, m)| l == 6 && t == ST_TYPE_PARAM && (m & MOD_STATIC) != 0));
        assert!(decoded.iter().any(|&(l, _, _, t, m)| l == 6
            && t == ST_TYPE_PARAM
            && (m & (MOD_READONLY | MOD_STATIC)) == (MOD_READONLY | MOD_STATIC)));

        // Matmul operator `@` on line 7 -> `operator` + `modification`
        assert!(decoded.iter().any(|&(l, _, len, t, m)| l == 7
            && len == 1
            && t == ST_OPERATOR
            && (m & MOD_MODIFICATION) != 0));
        // Schema field `score` -> `property` on line 4
        assert!(decoded.iter().any(|&(l, _, _, t, _)| l == 4 && t == ST_PROPERTY));
    }

    #[test]
    fn lsp_tahap0_1_hover_completion_and_semantic_tokens() {
        let dir = LspTempDir::new();
        let file_path = dir.0.join("tahap0_1.mr");
        let code = "fn run_tool(m: map[str, i64]) -> ProcResult {\n    let a = os.args()\n    let r = proc.run(\"echo\", a)\n    let b = str.byte_at(\"hi\", 0)\n    print(str.from_byte(b) + str(m.len()))\n    return r\n}\n";
        fs::write(&file_path, code).unwrap();
        let uri = path_to_uri(&file_path);

        let mut server = LspServer::new();
        server.docs.insert(uri.clone(), code.to_string());

        let hover_map = server.handle_hover(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 16 }
        }));
        assert!(hover_map["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("map[K, V]"));

        let hover_proc = server.handle_hover(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 2, "character": 18 }
        }));
        assert!(hover_proc["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("proc.run"));

        // Member completions after `os.`, `proc.`, `str.`
        let os_doc = dir.0.join("dot_os.mr");
        let os_uri = path_to_uri(&os_doc);
        server.docs.insert(os_uri.clone(), "fn main() { os. }".to_string());
        let os_comp = server.handle_completion(&json!({
            "textDocument": { "uri": os_uri },
            "position": { "line": 0, "character": 15 }
        }));
        let os_labels: Vec<&str> = os_comp
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(os_labels.contains(&"args") && os_labels.contains(&"exit"));

        let proc_doc = dir.0.join("dot_proc.mr");
        let proc_uri = path_to_uri(&proc_doc);
        server.docs.insert(proc_uri.clone(), "fn main() { proc. }".to_string());
        let proc_comp = server.handle_completion(&json!({
            "textDocument": { "uri": proc_uri },
            "position": { "line": 0, "character": 17 }
        }));
        assert!(proc_comp
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["label"].as_str() == Some("run")));

        let sem = server.handle_semantic_tokens_full(&json!({ "textDocument": { "uri": uri } }));
        let data = sem["data"].as_array().unwrap();
        assert_eq!(data.len() % 5, 0);
        assert!(data
            .as_chunks::<5>()
            .0
            .iter()
            .any(|c| c[3].as_u64() == Some(ST_TYPE as u64)));
        assert!(data
            .as_chunks::<5>()
            .0
            .iter()
            .any(|c| c[3].as_u64() == Some(ST_NAMESPACE as u64)));
    }

    #[test]
    fn lsp_uri_roundtrip_unix_and_windows() {
        assert_eq!(
            encode_path_str_to_uri("/tmp/a b/main.mr"),
            "file:///tmp/a%20b/main.mr"
        );
        assert_eq!(
            encode_path_str_to_uri(r"\\?\C:\Users\runneradmin\helper.mr"),
            "file:///C:/Users/runneradmin/helper.mr"
        );
        assert_eq!(
            encode_path_str_to_uri("C:/Users/runneradmin/helper.mr"),
            "file:///C:/Users/runneradmin/helper.mr"
        );
        assert_eq!(
            uri_to_path("file:///tmp/a%20b/main.mr"),
            Some(PathBuf::from("/tmp/a b/main.mr"))
        );
        assert_eq!(
            uri_to_path("file:///C:/Users/runneradmin/helper.mr"),
            Some(PathBuf::from("C:/Users/runneradmin/helper.mr"))
        );
        assert_eq!(
            uri_to_path("file:///c%3A/Users/runneradmin/helper.mr"),
            Some(PathBuf::from("c:/Users/runneradmin/helper.mr"))
        );
    }

    #[test]
    fn lsp_enum_option_result_match_support() {
        let dir = LspTempDir::new();
        let file = dir.0.join("agent.mr");
        let uri = path_to_uri(&file);
        let text = r#"enum State {
    Ready(i64)
    Done
}

fn step(r: Result[Option[State], str]) -> i64 {
    return match r {
        Ok(o) => match o {
            Some(st) => match st {
                State::Ready(n) => n
                State::Done => 0
            }
            None => -1
        }
        Err(_) => -2
    }
}
"#;
        std::fs::write(&file, text).unwrap();
        let mut server = LspServer::new();
        server.docs.insert(uri.to_string(), text.to_string());

        let syms = server.handle_document_symbol(&json!({ "textDocument": { "uri": uri } }));
        let arr = syms.as_array().unwrap();
        let enum_sym = arr
            .iter()
            .find(|s| s["name"].as_str() == Some("State"))
            .unwrap();
        assert_eq!(enum_sym["kind"].as_u64(), Some(10));
        assert_eq!(enum_sym["children"].as_array().unwrap().len(), 2);

        let hover = server.handle_hover(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 7 }
        }));
        assert!(hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("enum State"));

        let comp = server.handle_completion(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 6, "character": 0 }
        }));
        let labels: Vec<&str> = comp
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(
            labels.contains(&"Option") && labels.contains(&"Result") && labels.contains(&"State")
        );
    }

    #[test]
    fn lsp_impl_methods_symbols_hover_and_completions() {
        let mut server = LspServer::new();
        let uri = "file:///tmp/impl_lsp_test.mr";
        let text = concat!(
            "schema Counter {\n",
            "    n: i64\n",
            "}\n",
            "impl Counter {\n",
            "    fn new(v: i64) -> Self {\n",
            "        return Self { n: v }\n",
            "    }\n",
            "    fn get(self) -> i64 {\n",
            "        return self.n\n",
            "    }\n",
            "}\n",
            "fn main() {\n",
            "    let c = Counter::new(1)\n",
            "    let x = c.get()\n",
            "}\n",
        );
        server.docs.insert(uri.to_string(), text.to_string());

        let syms = server.handle_document_symbol(&json!({
            "textDocument": { "uri": uri }
        }));
        let arr = syms.as_array().unwrap();
        let impl_sym = arr
            .iter()
            .find(|s| s["name"].as_str() == Some("impl Counter"))
            .unwrap();
        assert_eq!(impl_sym["children"].as_array().unwrap().len(), 2);

        let assoc_comp = server.handle_completion(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 12, "character": 21 }
        }));
        let assoc_labels: Vec<&str> = assoc_comp
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(
            assoc_labels.contains(&"new") && assoc_labels.contains(&"get"),
            "expected Counter:: completions, got {:?}",
            assoc_labels
        );

        let dot_comp = server.handle_completion(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 13, "character": 14 }
        }));
        let dot_labels: Vec<&str> = dot_comp
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["label"].as_str())
            .collect();
        assert!(
            dot_labels.contains(&"n") && dot_labels.contains(&"get"),
            "expected c. completions, got {:?}",
            dot_labels
        );

        let hover = server.handle_hover(&json!({
            "textDocument": { "uri": uri },
            "position": { "line": 3, "character": 1 }
        }));
        assert!(hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("impl Target"));
    }
