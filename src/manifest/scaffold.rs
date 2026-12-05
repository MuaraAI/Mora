// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::{abs_norm, escape_toml_str, render_manifest, MoraManifest, NativeManifestConfig, PackageMeta};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitTemplate {
    Default,
    Agent,
    Mcp,
    Daemon,
    Tensor,
}

impl InitTemplate {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" => Ok(Self::Default),
            "agent" => Ok(Self::Agent),
            "mcp" => Ok(Self::Mcp),
            "daemon" => Ok(Self::Daemon),
            "tensor" => Ok(Self::Tensor),
            other => Err(format!(
                "template init '{}' tidak dikenal (pilih: default, agent, mcp, daemon, tensor)",
                other
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Agent => "agent",
            Self::Mcp => "mcp",
            Self::Daemon => "daemon",
            Self::Tensor => "tensor",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Agent => "Mora AI agent starter",
            Self::Mcp => "Mora MCP server starter",
            Self::Daemon => "Mora systems daemon starter",
            Self::Tensor => "Mora shape-checked tensor and native AOT starter",
        }
    }

    fn render_main(self, pkg_name: &str) -> String {
        let esc = escape_toml_str(pkg_name);
        match self {
            Self::Default => format!("fn main() {{\n    print(\"Hello from {}!\")\n}}\n", esc),
            Self::Agent => r#"schema Answer {
    summary: str
    confidence: f32
}

fn build_prompt(topic: str) -> str {
    return "Summarize clearly in one sentence: " + topic
}

fn main() {
    let prompt = build_prompt("Mora AI runtime")
    let api_key = env.get_or("OPENAI_API_KEY", "")
    if api_key == "" {
        print("Set OPENAI_API_KEY (or MORA_LLM_BASE_URL) to run llm.ask; prompt ready: " + prompt)
        return
    }
    let reply: Answer = llm.ask(prompt, Answer)
    print(reply.summary)
}

test "build_prompt includes topic" {
    let p = build_prompt("tensors")
    assert(str.contains(p, "tensors"))
}
"#
            .to_string(),
            Self::Mcp => format!(
                r#"schema SearchInput {{
    query: str
}}

schema SearchResult {{
    query: str
    matches: list[str]
}}

fn search_notes(input: SearchInput) -> SearchResult {{
    let notes = [
        "Mora checks tensor shapes at compile time",
        "MCP tools generate JSON Schema from Mora schemas",
        "Channels and select multiplex concurrent streams"
    ]
    let needle = str.lower(str.trim(input.query))
    var matches: list[str] = []
    for note in notes {{
        if needle == "" || str.contains(str.lower(note), needle) {{
            matches.push(note)
        }}
    }}
    return SearchResult {{ query: input.query, matches: matches }}
}}

fn main() {{
    mcp.tool("search_notes", "Search starter notes", search_notes)
    mcp.serve_stdio("{}", "0.1.0")
}}

test "search_notes matches case-insensitively" {{
    let res = search_notes(SearchInput {{ query: "SHAPE" }})
    assert_eq(res.matches.len(), 1)
}}
"#,
                esc
            ),
            Self::Daemon => format!(
                r#"schema DaemonConfig {{
    name: str
    workers: i64
    mode: i64
}}

fn parse_config(raw: str) -> DaemonConfig {{
    return toml.parse(raw, DaemonConfig)
}}

fn main() {{
    let cfg = parse_config("name = \"{}\"\nworkers = 2\nmode = 0o600\n")
    let ch: chan[str] = chan(4)
    ch.send("ready")
    ch.close()
    let sigs = os.signal_chan(["SIGINT", "SIGTERM"])
    var status = "idle"
    select {{
        ch.recv() => msg {{
            match msg {{
                Some(v) => {{
                    status = v
                }}
                None => {{
                    status = "closed"
                }}
            }}
        }}
        sigs.recv() => sig {{
            status = sig.unwrap_or("signal")
        }}
        timeout(50) => {{
            status = "timeout"
        }}
    }}
    print("daemon=" + cfg.name + " pid=" + str(os.pid()) + " mode=" + str(cfg.mode) + " status=" + status)
}}

test "parse_config decodes toml settings" {{
    let cfg = parse_config("name = \"worker\"\nworkers = 4\nmode = 0o640\n")
    assert_eq(cfg.name, "worker")
    assert_eq(cfg.workers, 4)
    assert_eq(cfg.mode, 416)
}}
"#,
                esc
            ),
            Self::Tensor => r#"fn linear_relu(x: f32[Batch, In], w: f32[In, Out], b: f32[Out]) -> f32[Batch, Out] {
    return relu(x @ w + b)
}

fn main() {
    let x = json.parse("[[1.0, 2.0]]", f32[1, 2])
    let w = json.parse("[[1.0, 0.5], [0.5, 1.0]]", f32[2, 2])
    let b = json.parse("[0.5, -3.0]", f32[2])
    let out = linear_relu(x, w, b)
    print("sum=" + str(sum(out)))
}

test "linear_relu computes expected output" {
    let x = json.parse("[[1.0, 2.0]]", f32[1, 2])
    let w = json.parse("[[1.0, 0.5], [0.5, 1.0]]", f32[2, 2])
    let b = json.parse("[0.5, -3.0]", f32[2])
    let out = linear_relu(x, w, b)
    assert_eq(out.shape, [1, 2])
    assert_near(sum(out), 2.5, 0.001)
}
"#
            .to_string(),
        }
    }
}

pub fn init_project(dir: &Path, pkg_name: Option<&str>) -> Result<PathBuf, String> {
    init_project_with_template(dir, pkg_name, InitTemplate::Default)
}

pub fn init_project_with_template(
    dir: &Path,
    pkg_name: Option<&str>,
    template: InitTemplate,
) -> Result<PathBuf, String> {
    let abs_dir = abs_norm(dir);
    let manifest_path = abs_dir.join("mora.toml");
    if manifest_path.exists() {
        return Err(format!(
            "file '{}' sudah ada; batalkan inisialisasi agar tidak menimpa manifest",
            manifest_path.display()
        ));
    }

    let derived_name = abs_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mora_app")
        .to_string();
    let name = pkg_name.unwrap_or(&derived_name).trim().to_string();
    if name.is_empty() {
        return Err("nama paket pada `mora init` tidak boleh kosong".to_string());
    }

    fs::create_dir_all(abs_dir.join("src")).map_err(|e| {
        format!(
            "gagal membuat direktori '{}': {}",
            abs_dir.join("src").display(),
            e
        )
    })?;

    let manifest = MoraManifest {
        package: PackageMeta {
            name: name.clone(),
            version: "0.1.0".to_string(),
            entry: "src/main.mr".to_string(),
            description: template.description().to_string(),
        },
        dependencies: BTreeMap::new(),
        native: NativeManifestConfig::default(),
    };
    fs::write(&manifest_path, render_manifest(&manifest))
        .map_err(|e| format!("gagal menulis '{}': {}", manifest_path.display(), e))?;

    let main_mr = abs_dir.join("src/main.mr");
    if !main_mr.exists() {
        let starter = template.render_main(&name);
        fs::write(&main_mr, starter)
            .map_err(|e| format!("gagal menulis '{}': {}", main_mr.display(), e))?;
    }

    Ok(manifest_path)
}

