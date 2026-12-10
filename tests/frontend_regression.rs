// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

mod common;
use common::*;

#[test]
fn list_and_map_named_values_support_indexing_across_backends() {
    let dir = TempDirGuard::new("frontend_index_names");
    let source = dir.file("index.mr");
    fs::write(
        &source,
        r#"
fn main() {
    var list = [10, 20]
    var map = {"a": 5}
    let i = 1
    let key = "a"
    list[i] = list[0] + map[key]
    map[key] = list[i]
    print(list[i])
    print(map[key])
}
"#,
    )
    .unwrap();

    let output = Command::new(mora_bin())
        .arg("run")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "15\n15");
    let binary = dir.file("index_native");
    let build = Command::new(mora_bin())
        .arg("build")
        .arg(&source)
        .arg("--native")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let output = Command::new(binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "15\n15");
}

#[test]
fn compound_type_arguments_remain_available_in_type_positions() {
    let dir = TempDirGuard::new("frontend_compound_type_args");
    let source = dir.file("types.mr");
    fs::write(
        &source,
        r#"
fn main() {
    let values = json.parse("[1,2]", list[i64])
    let entries = json.parse("{\"x\":3}", map[str, i64])
    print(values[1])
    print(entries["x"])
}
"#,
    )
    .unwrap();
    let output = Command::new(mora_bin())
        .arg("run")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "2\n3");
}

#[test]
fn compound_type_arguments_support_newlines_parentheses_and_trailing_commas() {
    let dir = TempDirGuard::new("frontend_compound_type_args_forms");
    let source = dir.file("forms.mr");
    fs::write(
        &source,
        r#"
fn main() {
    let values = json.parse(
        "[1,2]",
        list[i64]
    )
    let entries = json.parse("{\"x\":3}", (map[str, i64]))
    let pairs = json.parse("[[1,2]]", (list[list[i64]]))
    print(values[1])
    print(entries["x"])
    print(pairs[0][1])
}
"#,
    )
    .unwrap();
    let check = Command::new(mora_bin())
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let output = Command::new(mora_bin())
        .arg("run")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "2\n3\n2");
}

#[test]
fn value_named_list_can_be_indexed() {
    let dir = TempDirGuard::new("frontend_index_name_shape");
    let source = dir.file("index_name.mr");
    fs::write(
        &source,
        r#"
fn main() {
    let list = [7, 8]
    print(list[0])
}
"#,
    )
    .unwrap();
    let output = Command::new(mora_bin())
        .arg("run")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "7");
    let binary = dir.file("index_name_native");
    let build = Command::new(mora_bin())
        .arg("build")
        .arg(&source)
        .arg("--native")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let output = Command::new(binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "7");
}

#[test]
fn py_call_accepts_trailing_comma_after_compound_type() {
    let dir = TempDirGuard::new("frontend_py_call_type_arg");
    let source = dir.file("pycall.mr");
    fs::write(
        &source,
        r#"
fn main() {
    let values = py.call(
        "builtins",
        "list",
        list[i64],
    )
    print(str(values.len()))
}
"#,
    )
    .unwrap();
    let check = Command::new(mora_bin())
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}
