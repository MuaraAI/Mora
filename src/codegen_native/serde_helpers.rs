// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::ir::{IrEnum, IrInstr, IrProgram, IrSchema, IrType};

use super::sys_types::{
    c_type, c_type_mode, collect_ir_type_rec, collect_program_root_types, ir_type_mangle,
    type_contains_cow,
};

pub(super) fn emit_sys_type_helpers(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    uses_autograd: bool,
) {
    let mut seen = HashSet::new();
    let mut visiting = HashSet::new();
    let mut order = Vec::new();

    for ty in collect_program_root_types(program) {
        collect_ir_type_rec(&ty, schema_map, enum_map, &mut seen, &mut visiting, &mut order);
    }

    // Forward declarations for mark_shared, eq, fmt
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map, enum_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v);", m, ct);
            let _ = writeln!(out, "static void mora_mark_raw_{}(void *p);", m);
        }
        let _ = writeln!(out, "static bool mora_eq_{}({} a, {} b);", m, ct, ct);
        let _ = writeln!(
            out,
            "static void mora_fmt_{}(MoraStrBuf *sb, {} v, bool quote_str);",
            m, ct
        );
    }
    out.push('\n');

    // Definitions in post-order
    for ty in &order {
        let m = ir_type_mangle(ty);
        let ct = c_type_mode(ty, uses_autograd);
        if type_contains_cow(ty, schema_map, enum_map) {
            let _ = writeln!(out, "static void mora_mark_shared_{}({} *v) {{", m, ct);
            match ty {
                IrType::List(_) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Map(_, _) => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Bytes => {
                    let _ = writeln!(out, "    if (v && v->buf) v->buf->shared = true;");
                }
                IrType::Request | IrType::Response => {
                    let _ = writeln!(
                        out,
                        "    if (v && v->f_headers.buf) v->f_headers.buf->shared = true;"
                    );
                }
                IrType::Option(inner) => {
                    if type_contains_cow(inner, schema_map, enum_map) {
                        let im = ir_type_mangle(inner);
                        let _ = writeln!(
                            out,
                            "    if (v && v->tag == 1u) mora_mark_shared_{}(&v->val);",
                            im
                        );
                    }
                }
                IrType::Result(ok, err) => {
                    if type_contains_cow(ok, schema_map, enum_map) {
                        let okm = ir_type_mangle(ok);
                        let _ = writeln!(
                            out,
                            "    if (v && v->tag == 0u) mora_mark_shared_{}(&v->u.ok);",
                            okm
                        );
                    }
                    if type_contains_cow(err, schema_map, enum_map) {
                        let errm = ir_type_mangle(err);
                        let _ = writeln!(
                            out,
                            "    if (v && v->tag == 1u) mora_mark_shared_{}(&v->u.err);",
                            errm
                        );
                    }
                }
                IrType::Schema(sname) => {
                    if let Some(s) = schema_map.get(sname) {
                        for (fname, ft) in &s.fields {
                            if type_contains_cow(ft, schema_map, enum_map) {
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "    mora_mark_shared_{}(&v->f_{});",
                                    fm, fname
                                );
                            }
                        }
                    }
                }
                IrType::Enum(ename) => {
                    if let Some(e) = enum_map.get(ename) {
                        let _ = writeln!(out, "    if (!v) return;");
                        let _ = writeln!(out, "    switch (v->tag) {{");
                        for (v_idx, (_, fts)) in e.variants.iter().enumerate() {
                            if fts
                                .iter()
                                .any(|ft| type_contains_cow(ft, schema_map, enum_map))
                            {
                                let _ = writeln!(out, "        case {}LL:", v_idx);
                                for (f_idx, ft) in fts.iter().enumerate() {
                                    if type_contains_cow(ft, schema_map, enum_map) {
                                        let fm = ir_type_mangle(ft);
                                        let _ = writeln!(
                                            out,
                                            "            mora_mark_shared_{}(&v->u.v{}.f{});",
                                            fm, v_idx, f_idx
                                        );
                                    }
                                }
                                let _ = writeln!(out, "            break;");
                            }
                        }
                        let _ = writeln!(out, "        default: break;");
                        let _ = writeln!(out, "    }}");
                    }
                }
                _ => {}
            }
            let _ = writeln!(out, "}}");
            let _ = writeln!(
                out,
                "static void mora_mark_raw_{}(void *p) {{ mora_mark_shared_{}(({} *)p); }}\n",
                m, m, ct
            );
        }

        // Equality helper
        let _ = writeln!(out, "static bool mora_eq_{}({} a, {} b) {{", m, ct, ct);
        match ty {
            IrType::I64 | IrType::Bool => {
                let _ = writeln!(out, "    return a == b;");
            }
            IrType::F32 => {
                if uses_autograd {
                    let _ = writeln!(out, "    return a.val == b.val;");
                } else {
                    let _ = writeln!(out, "    return a == b;");
                }
            }
            IrType::F64 => {
                let _ = writeln!(out, "    return a == b;");
            }
            IrType::Str => {
                let _ = writeln!(
                    out,
                    "    return strcmp(a ? a : \"\", b ? b : \"\") == 0;"
                );
            }
            IrType::Ptr
            | IrType::Task(_)
            | IrType::Chan(_)
            | IrType::Mutex(_)
            | IrType::RwLock(_)
            | IrType::AtomicI64
            | IrType::AtomicBool
            | IrType::AtomicF64
            | IrType::UnixListener
            | IrType::UnixStream
            | IrType::TcpListener
            | IrType::TcpStream
            | IrType::UdpSocket
            | IrType::WsListener
            | IrType::WsConn
            | IrType::ChildProc => {
                let _ = writeln!(out, "    return a == b;");
            }
            IrType::ShapeList => {
                let _ = writeln!(
                    out,
                    "    if (a.len != b.len) return false;\n    for (size_t i = 0; i < a.len; i++) if (a.dims[i] != b.dims[i]) return false;\n    return true;"
                );
            }
            IrType::Tensor { .. } => {
                let ta = if uses_autograd { "a.t" } else { "a" };
                let tb = if uses_autograd { "b.t" } else { "b" };
                let _ = writeln!(
                    out,
                    "    MoraTensor ta = {}, tb = {};\n    if (ta.rank != tb.rank) return false;\n    for (size_t i = 0; i < ta.rank; i++) if (ta.dims[i] != tb.dims[i]) return false;\n    for (size_t i = 0; i < ta.len; i++) if (ta.data[i] != tb.data[i]) return false;\n    return true;",
                    ta, tb
                );
            }
            IrType::List(inner) => {
                let im = ir_type_mangle(inner);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(
                    out,
                    "    size_t la = a.buf ? a.buf->len : 0;\n    size_t lb = b.buf ? b.buf->len : 0;\n    if (la != lb) return false;\n    const {} *pa = a.buf ? (const {} *)a.buf->data : NULL;\n    const {} *pb = b.buf ? (const {} *)b.buf->data : NULL;\n    for (size_t i = 0; i < la; i++) if (!mora_eq_{}(pa[i], pb[i])) return false;\n    return true;",
                    ci, ci, ci, ci, im
                );
            }
            IrType::Map(k, v) => {
                let km = ir_type_mangle(k);
                let vm = ir_type_mangle(v);
                let ck = c_type_mode(k, uses_autograd);
                let cv = c_type_mode(v, uses_autograd);
                let _ = writeln!(
                    out,
                    "    size_t la = a.buf ? a.buf->len : 0;\n    size_t lb = b.buf ? b.buf->len : 0;\n    if (la != lb) return false;\n    const {} *ka = a.buf ? (const {} *)a.buf->keys : NULL;\n    const {} *kb = b.buf ? (const {} *)b.buf->keys : NULL;\n    const {} *va = a.buf ? (const {} *)a.buf->vals : NULL;\n    const {} *vb = b.buf ? (const {} *)b.buf->vals : NULL;\n    for (size_t i = 0; i < la; i++) {{\n        if (!mora_eq_{}(ka[i], kb[i])) return false;\n        if (!mora_eq_{}(va[i], vb[i])) return false;\n    }}\n    return true;",
                    ck, ck, ck, ck, cv, cv, cv, cv, km, vm
                );
            }
            IrType::ProcResult => {
                let _ = writeln!(
                    out,
                    "    return a.status == b.status && strcmp(a.f_stdout ? a.f_stdout : \"\", b.f_stdout ? b.f_stdout : \"\") == 0 && strcmp(a.f_stderr ? a.f_stderr : \"\", b.f_stderr ? b.f_stderr : \"\") == 0;"
                );
            }
            IrType::Request => {
                let hdr_m = ir_type_mangle(&IrType::Map(
                    Box::new(IrType::Str),
                    Box::new(IrType::Str),
                ));
                let _ = writeln!(
                    out,
                    "    return strcmp(a.f_method ? a.f_method : \"\", b.f_method ? b.f_method : \"\") == 0 && strcmp(a.f_path ? a.f_path : \"\", b.f_path ? b.f_path : \"\") == 0 && strcmp(a.f_query ? a.f_query : \"\", b.f_query ? b.f_query : \"\") == 0 && strcmp(a.f_body ? a.f_body : \"\", b.f_body ? b.f_body : \"\") == 0 && mora_eq_{}(a.f_headers, b.f_headers);",
                    hdr_m
                );
            }
            IrType::Response => {
                let hdr_m = ir_type_mangle(&IrType::Map(
                    Box::new(IrType::Str),
                    Box::new(IrType::Str),
                ));
                let _ = writeln!(
                    out,
                    "    return a.f_status == b.f_status && strcmp(a.f_content_type ? a.f_content_type : \"\", b.f_content_type ? b.f_content_type : \"\") == 0 && strcmp(a.f_body ? a.f_body : \"\", b.f_body ? b.f_body : \"\") == 0 && mora_eq_{}(a.f_headers, b.f_headers);",
                    hdr_m
                );
            }
            IrType::Option(inner) => {
                let im = ir_type_mangle(inner);
                let _ = writeln!(
                    out,
                    "    if (a.tag != b.tag) return false;\n    if (a.tag == 0u) return true;\n    return mora_eq_{}(a.val, b.val);",
                    im
                );
            }
            IrType::Result(ok, err) => {
                let okm = ir_type_mangle(ok);
                let errm = ir_type_mangle(err);
                let _ = writeln!(
                    out,
                    "    if (a.tag != b.tag) return false;\n    if (a.tag == 0u) return mora_eq_{}(a.u.ok, b.u.ok);\n    return mora_eq_{}(a.u.err, b.u.err);",
                    okm, errm
                );
            }
            IrType::Schema(sname) => {
                if let Some(s) = schema_map.get(sname) {
                    for (fname, ft) in &s.fields {
                        let fm = ir_type_mangle(ft);
                        let _ = writeln!(
                            out,
                            "    if (!mora_eq_{}(a.f_{}, b.f_{})) return false;",
                            fm, fname, fname
                        );
                    }
                }
                let _ = writeln!(out, "    return true;");
            }
            IrType::Enum(ename) => {
                let _ = writeln!(out, "    if (a.tag != b.tag) return false;");
                if let Some(e) = enum_map.get(ename) {
                    let _ = writeln!(out, "    switch (a.tag) {{");
                    for (v_idx, (_, fts)) in e.variants.iter().enumerate() {
                        if !fts.is_empty() {
                            let _ = writeln!(out, "        case {}LL:", v_idx);
                            for (f_idx, ft) in fts.iter().enumerate() {
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "            if (!mora_eq_{}(a.u.v{}.f{}, b.u.v{}.f{})) return false;",
                                    fm, v_idx, f_idx, v_idx, f_idx
                                );
                            }
                            let _ = writeln!(out, "            return true;");
                        }
                    }
                    let _ = writeln!(out, "        default: return true;");
                    let _ = writeln!(out, "    }}");
                } else {
                    let _ = writeln!(out, "    return true;");
                }
            }
            IrType::Void => {
                let _ = writeln!(out, "    (void)a; (void)b; return true;");
            }
            IrType::Bytes => {
                let _ = writeln!(out, "    return mora_bytes_eq(a, b);");
            }
            IrType::Fn(_, _) => {
                let _ = writeln!(out, "    return a.fn == b.fn && a.env == b.env;");
            }
        }
        let _ = writeln!(out, "}}\n");

        // Display formatter helper
        let _ = writeln!(
            out,
            "static void mora_fmt_{}(MoraStrBuf *sb, {} v, bool quote_str) {{",
            m, ct
        );
        let _ = writeln!(out, "    (void)quote_str;");
        match ty {
            IrType::I64 => {
                let _ = writeln!(
                    out,
                    "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::F32 => {
                let fv = if uses_autograd { "v.val" } else { "v" };
                let _ = writeln!(
                    out,
                    "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%.7g\", (double)({})); mora_sb_push_str(sb, tmp);",
                    fv
                );
            }
            IrType::F64 => {
                let _ = writeln!(
                    out,
                    "    char tmp[48]; snprintf(tmp, sizeof(tmp), \"%.16g\", v); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::Bool => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, v ? \"true\" : \"false\");"
                );
            }
            IrType::Str => {
                let _ = writeln!(
                    out,
                    "    if (quote_str) mora_sb_push_quoted_str(sb, v); else mora_sb_push_str(sb, v);"
                );
            }
            IrType::Ptr => {
                let _ = writeln!(
                    out,
                    "    if (!v) mora_sb_push_str(sb, \"null\"); else {{ char tmp[32]; snprintf(tmp, sizeof(tmp), \"0x%llx\", (unsigned long long)(uintptr_t)v); mora_sb_push_str(sb, tmp); }}"
                );
            }
            IrType::Task(_) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<Task>\");");
            }
            IrType::Chan(_) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<Chan>\");");
            }
            IrType::Mutex(_) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<Mutex>\");");
            }
            IrType::RwLock(_) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<RwLock>\");");
            }
            IrType::AtomicI64 => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<AtomicI64>\");");
            }
            IrType::AtomicBool => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<AtomicBool>\");");
            }
            IrType::AtomicF64 => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"<AtomicF64>\");");
            }
            IrType::UnixListener => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"UnixListener(\"); mora_sb_push_str(sb, (v && v->path) ? v->path : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::UnixStream => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"UnixStream(\"); mora_sb_push_str(sb, (v && v->path) ? v->path : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::TcpListener => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"TcpListener(\"); mora_sb_push_str(sb, (v && v->local_addr) ? v->local_addr : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::TcpStream => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"TcpStream(\"); mora_sb_push_str(sb, (v && v->peer_addr) ? v->peer_addr : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::UdpSocket => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"UdpSocket(\"); mora_sb_push_str(sb, (v && v->local_addr) ? v->local_addr : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::WsListener => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"WsListener(\"); mora_sb_push_str(sb, (v && v->local_addr) ? v->local_addr : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::WsConn => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"WsConn(\"); mora_sb_push_str(sb, (v && v->peer_addr) ? v->peer_addr : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::ChildProc => {
                let _ = writeln!(
                    out,
                    "    char buf[48]; snprintf(buf, sizeof(buf), \"ChildProc(%lld)\", (long long)(v ? v->pid : -1)); mora_sb_push_str(sb, buf);"
                );
            }
            IrType::ShapeList => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"[\", 1);\n    for (size_t i = 0; i < v.len; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);"
                );
            }
            IrType::Tensor { .. } => {
                let tv = if uses_autograd { "v.t" } else { "v" };
                let _ = writeln!(
                    out,
                    "    MoraTensor tv = {};\n    mora_sb_push_str(sb, \"f32[\");\n    for (size_t i = 0; i < tv.rank; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)tv.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_str(sb, \"]([\");\n    size_t prev = tv.len < 6 ? tv.len : 6;\n    for (size_t i = 0; i < prev; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%.4f\", (double)tv.data[i]); mora_sb_push_str(sb, tmp);\n    }}\n    if (tv.len > prev) mora_sb_push_str(sb, \", ...\");\n    mora_sb_push_str(sb, \"])\");",
                    tv
                );
            }
            IrType::List(inner) => {
                let im = ir_type_mangle(inner);
                let ci = c_type_mode(inner, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"[\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *p = v.buf ? (const {} *)v.buf->data : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        mora_fmt_{}(sb, p[i], true);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);",
                    ci, ci, im
                );
            }
            IrType::Map(k, v) => {
                let km = ir_type_mangle(k);
                let vm = ir_type_mangle(v);
                let ck = c_type_mode(k, uses_autograd);
                let cv = c_type_mode(v, uses_autograd);
                let _ = writeln!(
                    out,
                    "    mora_sb_push_bytes(sb, \"{{\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *pk = v.buf ? (const {} *)v.buf->keys : NULL;\n    const {} *pv = v.buf ? (const {} *)v.buf->vals : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \", \", 2);\n        mora_fmt_{}(sb, pk[i], true);\n        mora_sb_push_bytes(sb, \": \", 2);\n        mora_fmt_{}(sb, pv[i], true);\n    }}\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                    ck, ck, cv, cv, km, vm
                );
            }
            IrType::ProcResult => {
                let _ = writeln!(
                    out,
                    "    char tmp[64]; snprintf(tmp, sizeof(tmp), \"ProcResult(status=%lld)\", (long long)v.status); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::Request => {
                let _ = writeln!(
                    out,
                    "    mora_sb_push_str(sb, \"Request(\"); mora_sb_push_str(sb, v.f_method ? v.f_method : \"\"); mora_sb_push_bytes(sb, \" \", 1); mora_sb_push_str(sb, v.f_path ? v.f_path : \"\"); mora_sb_push_bytes(sb, \")\", 1);"
                );
            }
            IrType::Response => {
                let _ = writeln!(
                    out,
                    "    char tmp[64]; snprintf(tmp, sizeof(tmp), \"Response(status=%lld)\", (long long)v.f_status); mora_sb_push_str(sb, tmp);"
                );
            }
            IrType::Option(inner) => {
                let im = ir_type_mangle(inner);
                let _ = writeln!(
                    out,
                    "    if (v.tag == 0u) {{\n        mora_sb_push_str(sb, \"None\");\n    }} else {{\n        mora_sb_push_str(sb, \"Some(\");\n        mora_fmt_{}(sb, v.val, true);\n        mora_sb_push_bytes(sb, \")\", 1);\n    }}",
                    im
                );
            }
            IrType::Result(ok, err) => {
                let okm = ir_type_mangle(ok);
                let errm = ir_type_mangle(err);
                let _ = writeln!(
                    out,
                    "    if (v.tag == 0u) {{\n        mora_sb_push_str(sb, \"Ok(\");\n        mora_fmt_{}(sb, v.u.ok, true);\n        mora_sb_push_bytes(sb, \")\", 1);\n    }} else {{\n        mora_sb_push_str(sb, \"Err(\");\n        mora_fmt_{}(sb, v.u.err, true);\n        mora_sb_push_bytes(sb, \")\", 1);\n    }}",
                    okm, errm
                );
            }
            IrType::Schema(sname) => {
                let _ = writeln!(out, "    mora_sb_push_str(sb, \"{} {{ \");", sname);
                if let Some(s) = schema_map.get(sname) {
                    let mut sorted = s.fields.clone();
                    sorted.sort_by(|a, b| a.0.cmp(&b.0));
                    for (idx, (fname, ft)) in sorted.iter().enumerate() {
                        if idx > 0 {
                            let _ = writeln!(out, "    mora_sb_push_bytes(sb, \", \", 2);");
                        }
                        let _ = writeln!(out, "    mora_sb_push_str(sb, \"{}: \");", fname);
                        let fm = ir_type_mangle(ft);
                        let _ = writeln!(out, "    mora_fmt_{}(sb, v.f_{}, true);", fm, fname);
                    }
                }
                let _ = writeln!(out, "    mora_sb_push_str(sb, \" }}\");");
            }
            IrType::Enum(ename) => {
                if let Some(e) = enum_map.get(ename) {
                    let _ = writeln!(out, "    switch (v.tag) {{");
                    for (v_idx, (vname, fts)) in e.variants.iter().enumerate() {
                        let _ = writeln!(out, "        case {}LL:", v_idx);
                        if fts.is_empty() {
                            let _ = writeln!(
                                out,
                                "            mora_sb_push_str(sb, \"{}::{}\");",
                                ename, vname
                            );
                        } else {
                            let _ = writeln!(
                                out,
                                "            mora_sb_push_str(sb, \"{}::{}(\");",
                                ename, vname
                            );
                            for (f_idx, ft) in fts.iter().enumerate() {
                                if f_idx > 0 {
                                    let _ = writeln!(
                                        out,
                                        "            mora_sb_push_bytes(sb, \", \", 2);"
                                    );
                                }
                                let fm = ir_type_mangle(ft);
                                let _ = writeln!(
                                    out,
                                    "            mora_fmt_{}(sb, v.u.v{}.f{}, true);",
                                    fm, v_idx, f_idx
                                );
                            }
                            let _ = writeln!(out, "            mora_sb_push_bytes(sb, \")\", 1);");
                        }
                        let _ = writeln!(out, "            break;");
                    }
                    let _ = writeln!(out, "        default: break;");
                    let _ = writeln!(out, "    }}");
                }
            }
            IrType::Void => {}
            IrType::Fn(_, _) => {
                let _ = writeln!(out, "    (void)v; mora_sb_push_str(sb, \"<fn>\");");
            }
            IrType::Bytes => {
                let _ = writeln!(
                    out,
                    "    char tmp[48]; snprintf(tmp, sizeof(tmp), \"Bytes(%zu)\", v.len); mora_sb_push_str(sb, tmp);"
                );
            }
        }
        let _ = writeln!(out, "}}\n");
    }

    emit_json_and_db_helpers(out, program, schema_map, enum_map, uses_autograd);
}

fn emit_json_and_db_helpers(
    out: &mut String,
    program: &IrProgram,
    schema_map: &BTreeMap<String, &IrSchema>,
    enum_map: &BTreeMap<String, &IrEnum>,
    uses_autograd: bool,
) {
    let mut write_roots = Vec::new();
    let mut read_roots = Vec::new();
    let mut db_schemas: BTreeMap<String, ()> = BTreeMap::new();
    for func in &program.functions {
        for instr in &func.instrs {
            match instr {
                IrInstr::JsonStringify { src_ty, .. } => {
                    write_roots.push(src_ty.clone());
                }
                IrInstr::HttpMakeResponse {
                    body_json_ty: Some(bt),
                    ..
                } => {
                    write_roots.push(bt.clone());
                }
                IrInstr::JsonParse { target_ty, .. } => {
                    if !matches!(target_ty, IrType::Tensor { rank } if *rank == 1 || *rank == 2) {
                        read_roots.push(target_ty.clone());
                    }
                }
                IrInstr::McpRegisterTool {
                    input_schema,
                    ret_ty,
                    ..
                } => {
                    if let Some(sname) = input_schema {
                        read_roots.push(IrType::Schema(sname.clone()));
                    }
                    if !matches!(ret_ty, IrType::Void | IrType::Str) {
                        write_roots.push(ret_ty.clone());
                    }
                }
                IrInstr::DbOp {
                    op: crate::ir::DbOpKind::Query | crate::ir::DbOpKind::QueryParams,
                    schema: Some(sname),
                    ..
                } => {
                    db_schemas.insert(sname.clone(), ());
                }
                _ => {}
            }
        }
    }

    if !write_roots.is_empty() {
        let mut seen = HashSet::new();
        let mut visiting = HashSet::new();
        let mut write_order = Vec::new();
        for ty in &write_roots {
            collect_ir_type_rec(ty, schema_map, enum_map, &mut seen, &mut visiting, &mut write_order);
        }
        for ty in &write_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(out, "static void mora_json_write_{}(MoraStrBuf *sb, {} v);", m, ct);
        }
        out.push('\n');
        for ty in &write_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(out, "static void mora_json_write_{}(MoraStrBuf *sb, {} v) {{", m, ct);
            match ty {
                IrType::I64 => {
                    let _ = writeln!(
                        out,
                        "    char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v); mora_sb_push_str(sb, tmp);"
                    );
                }
                IrType::F32 => {
                    let fv = if uses_autograd { "v.val" } else { "v" };
                    let _ = writeln!(out, "    mora_json_write_f32_val(sb, {});", fv);
                }
                IrType::F64 => {
                    let _ = writeln!(
                        out,
                        "    char tmp[48]; snprintf(tmp, sizeof(tmp), \"%.16g\", v); mora_sb_push_str(sb, tmp);"
                    );
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    mora_sb_push_str(sb, v ? \"true\" : \"false\");");
                }
                IrType::Str => {
                    let _ = writeln!(out, "    mora_json_write_escaped_str(sb, v);");
                }
                IrType::Tensor { .. } => {
                    let tv = if uses_autograd { "v.t" } else { "v" };
                    let _ = writeln!(out, "    mora_json_write_tensor(sb, {});", tv);
                }
                IrType::ShapeList => {
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_bytes(sb, \"[\", 1);\n    for (size_t i = 0; i < v.len; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \",\", 1);\n        char tmp[32]; snprintf(tmp, sizeof(tmp), \"%lld\", (long long)v.dims[i]); mora_sb_push_str(sb, tmp);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);"
                    );
                }
                IrType::List(inner) => {
                    let im = ir_type_mangle(inner);
                    let ci = c_type_mode(inner, uses_autograd);
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_bytes(sb, \"[\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *p = v.buf ? (const {} *)v.buf->data : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \",\", 1);\n        mora_json_write_{}(sb, p[i]);\n    }}\n    mora_sb_push_bytes(sb, \"]\", 1);",
                        ci, ci, im
                    );
                }
                IrType::Map(k, val_ty) => {
                    let km = ir_type_mangle(k);
                    let vm = ir_type_mangle(val_ty);
                    let ck = c_type_mode(k, uses_autograd);
                    let cv = c_type_mode(val_ty, uses_autograd);
                    let key_stmt = if **k == IrType::Str {
                        "mora_json_write_escaped_str(sb, pk[i]);".to_string()
                    } else {
                        format!(
                            "MoraStrBuf ksb; mora_sb_init(&ksb); mora_fmt_{}(&ksb, pk[i], false); mora_json_write_escaped_str(sb, ksb.buf ? ksb.buf : \"\"); free(ksb.buf);",
                            km
                        )
                    };
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_bytes(sb, \"{{\", 1);\n    size_t n = v.buf ? v.buf->len : 0;\n    const {} *pk = v.buf ? (const {} *)v.buf->keys : NULL;\n    const {} *pv = v.buf ? (const {} *)v.buf->vals : NULL;\n    for (size_t i = 0; i < n; i++) {{\n        if (i > 0) mora_sb_push_bytes(sb, \",\", 1);\n        {}\n        mora_sb_push_bytes(sb, \":\", 1);\n        mora_json_write_{}(sb, pv[i]);\n    }}\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                        ck, ck, cv, cv, key_stmt, vm
                    );
                }
                IrType::Option(inner) => {
                    let im = ir_type_mangle(inner);
                    let _ = writeln!(
                        out,
                        "    if (v.tag == 0u) mora_sb_push_str(sb, \"null\"); else mora_json_write_{}(sb, v.val);",
                        im
                    );
                }
                IrType::Schema(sname) => {
                    let _ = writeln!(out, "    mora_sb_push_bytes(sb, \"{{\", 1);");
                    if let Some(s) = schema_map.get(sname) {
                        for (idx, (fname, ft)) in s.fields.iter().enumerate() {
                            if idx > 0 {
                                let _ = writeln!(out, "    mora_sb_push_bytes(sb, \",\", 1);");
                            }
                            let fm = ir_type_mangle(ft);
                            let _ = writeln!(
                                out,
                                "    mora_json_write_escaped_str(sb, \"{}\"); mora_sb_push_bytes(sb, \":\", 1); mora_json_write_{}(sb, v.f_{});",
                                fname, fm, fname
                            );
                        }
                    } else {
                        let _ = writeln!(out, "    (void)v;");
                    }
                    let _ = writeln!(out, "    mora_sb_push_bytes(sb, \"}}\", 1);");
                }
                IrType::ProcResult => {
                    let _ = writeln!(
                        out,
                        "    char stbuf[32]; snprintf(stbuf, sizeof(stbuf), \"%lld\", (long long)v.status);\n    mora_sb_push_str(sb, \"{{\\\"status\\\":\"); mora_sb_push_str(sb, stbuf);\n    mora_sb_push_str(sb, \",\\\"stdout\\\":\"); mora_json_write_escaped_str(sb, v.f_stdout);\n    mora_sb_push_str(sb, \",\\\"stderr\\\":\"); mora_json_write_escaped_str(sb, v.f_stderr);\n    mora_sb_push_bytes(sb, \"}}\", 1);"
                    );
                }
                IrType::Request => {
                    let hdr_m = ir_type_mangle(&IrType::Map(
                        Box::new(IrType::Str),
                        Box::new(IrType::Str),
                    ));
                    let _ = writeln!(
                        out,
                        "    mora_sb_push_str(sb, \"{{\\\"method\\\":\"); mora_json_write_escaped_str(sb, v.f_method);\n    mora_sb_push_str(sb, \",\\\"path\\\":\"); mora_json_write_escaped_str(sb, v.f_path);\n    mora_sb_push_str(sb, \",\\\"query\\\":\"); mora_json_write_escaped_str(sb, v.f_query);\n    mora_sb_push_str(sb, \",\\\"body\\\":\"); mora_json_write_escaped_str(sb, v.f_body);\n    mora_sb_push_str(sb, \",\\\"headers\\\":\"); mora_json_write_{}(sb, v.f_headers);\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                        hdr_m
                    );
                }
                IrType::Response => {
                    let hdr_m = ir_type_mangle(&IrType::Map(
                        Box::new(IrType::Str),
                        Box::new(IrType::Str),
                    ));
                    let _ = writeln!(
                        out,
                        "    char stbuf[32]; snprintf(stbuf, sizeof(stbuf), \"%lld\", (long long)v.f_status);\n    mora_sb_push_str(sb, \"{{\\\"status\\\":\"); mora_sb_push_str(sb, stbuf);\n    mora_sb_push_str(sb, \",\\\"content_type\\\":\"); mora_json_write_escaped_str(sb, v.f_content_type);\n    mora_sb_push_str(sb, \",\\\"body\\\":\"); mora_json_write_escaped_str(sb, v.f_body);\n    mora_sb_push_str(sb, \",\\\"headers\\\":\"); mora_json_write_{}(sb, v.f_headers);\n    mora_sb_push_bytes(sb, \"}}\", 1);",
                        hdr_m
                    );
                }
                IrType::Result(_, _)
                | IrType::Enum(_)
                | IrType::Task(_)
                | IrType::Chan(_)
                | IrType::Mutex(_)
                | IrType::RwLock(_)
                | IrType::AtomicI64
                | IrType::AtomicBool
                | IrType::AtomicF64
                | IrType::UnixListener
                | IrType::UnixStream
                | IrType::TcpListener
                | IrType::TcpStream
                | IrType::UdpSocket
                | IrType::WsListener
                | IrType::WsConn
                | IrType::ChildProc => {
                    let _ = writeln!(
                        out,
                        "    MoraStrBuf fsb; mora_sb_init(&fsb); mora_fmt_{}(&fsb, v, false); mora_json_write_escaped_str(sb, fsb.buf ? fsb.buf : \"\"); free(fsb.buf);",
                        m
                    );
                }
                IrType::Void => {
                    let _ = writeln!(out, "    (void)v; mora_sb_push_str(sb, \"null\");");
                }
                IrType::Fn(_, _) => {
                    let _ = writeln!(out, "    (void)v; mora_sb_push_str(sb, \"\"<fn>\"\");");
                }
                IrType::Bytes => {
                    let _ = writeln!(
                        out,
                        "    (void)sb; (void)v; fprintf(stderr, \"error[E0401]: Bytes tidak dapat diserialisasi ke JSON secara langsung; gunakan .to_base64() atau .to_hex()\\n\"); exit(1);"
                    );
                }
                IrType::Ptr => {
                    let _ = writeln!(
                        out,
                        "    if (!v) mora_sb_push_str(sb, \"null\"); else {{ char tmp[32]; snprintf(tmp, sizeof(tmp), \"\\\"0x%llx\\\"\", (unsigned long long)(uintptr_t)v); mora_sb_push_str(sb, tmp); }}"
                    );
                }
            }
            let _ = writeln!(out, "}}\n");
        }
    }

    if !read_roots.is_empty() {
        let mut seen = HashSet::new();
        let mut visiting = HashSet::new();
        let mut read_order = Vec::new();
        for ty in &read_roots {
            collect_ir_type_rec(ty, schema_map, enum_map, &mut seen, &mut visiting, &mut read_order);
        }
        for ty in &read_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(
                out,
                "static {} mora_json_read_{}(MoraJsonCur *c, MoraArena *a);",
                ct, m
            );
        }
        out.push('\n');
        for ty in &read_order {
            let m = ir_type_mangle(ty);
            let ct = c_type_mode(ty, uses_autograd);
            let _ = writeln!(
                out,
                "static {} mora_json_read_{}(MoraJsonCur *c, MoraArena *a) {{",
                ct, m
            );
            match ty {
                IrType::I64 => {
                    let _ = writeln!(out, "    (void)a; return mora_json_parse_i64(c);");
                }
                IrType::F32 => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    (void)a; float fv = mora_json_parse_f32(c); return (MoraAgF32){{ fv, 0.0f, -1, false }};"
                        );
                    } else {
                        let _ = writeln!(out, "    (void)a; return mora_json_parse_f32(c);");
                    }
                }
                IrType::Bool => {
                    let _ = writeln!(out, "    (void)a; return mora_json_parse_bool(c);");
                }
                IrType::Str => {
                    let _ = writeln!(out, "    return mora_json_parse_str(c, a);");
                }
                IrType::Tensor { rank: 1 } => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    MoraTensor t = mora_json_parse_tensor_1d(c, a, -1); return (MoraAgTensor){{ t, -1, false }};"
                        );
                    } else {
                        let _ = writeln!(out, "    return mora_json_parse_tensor_1d(c, a, -1);");
                    }
                }
                IrType::Tensor { rank: 2 } => {
                    if uses_autograd {
                        let _ = writeln!(
                            out,
                            "    MoraTensor t = mora_json_parse_tensor_2d(c, a, -1, -1); return (MoraAgTensor){{ t, -1, false }};"
                        );
                    } else {
                        let _ = writeln!(
                            out,
                            "    return mora_json_parse_tensor_2d(c, a, -1, -1);"
                        );
                    }
                }
                IrType::Option(inner) => {
                    let im = ir_type_mangle(inner);
                    let _ = writeln!(
                        out,
                        "    if (mora_json_peek_null(c)) {{ {0} out = {{0}}; out.tag = 0u; return out; }}\n    {0} out = {{0}}; out.tag = 1u; out.val = mora_json_read_{1}(c, a); return out;",
                        ct, im
                    );
                }
                IrType::List(inner) => {
                    let im = ir_type_mangle(inner);
                    let ci = c_type_mode(inner, uses_autograd);
                    let mark_fn = if type_contains_cow(inner, schema_map, enum_map) {
                        format!("mora_mark_raw_{}", im)
                    } else {
                        "NULL".to_string()
                    };
                    let _ = writeln!(
                        out,
                        "    mora_json_ws(c);\n    if (*c->p != '[') mora_json_fail(\"json: mengharapkan array '['\");\n    c->p++;\n    MoraList out = mora_list_new(sizeof({0}), 0u);\n    mora_json_ws(c);\n    if (*c->p != ']') {{\n        for (;;) {{\n            {0} elem = mora_json_read_{1}(c, a);\n            mora_list_push_raw(&out, &elem, sizeof({0}), {2});\n            mora_json_ws(c);\n            if (*c->p == ',') {{ c->p++; continue; }}\n            if (*c->p == ']') break;\n            mora_json_fail(\"json: array tidak ditutup\");\n        }}\n    }}\n    c->p++;\n    return out;",
                        ci, im, mark_fn
                    );
                }
                IrType::Map(k, val_ty) if **k == IrType::Str => {
                    let vm = ir_type_mangle(val_ty);
                    let cv = c_type_mode(val_ty, uses_autograd);
                    let mark_fn = if type_contains_cow(val_ty, schema_map, enum_map) {
                        format!("mora_mark_raw_{}", vm)
                    } else {
                        "NULL".to_string()
                    };
                    let _ = writeln!(
                        out,
                        "    mora_json_ws(c);\n    if (*c->p != '{{') mora_json_fail(\"json: mengharapkan objek '{{'\");\n    c->p++;\n    MoraMap out = mora_map_new(MORA_KEY_STR, sizeof(const char *), sizeof({0}));\n    mora_json_ws(c);\n    if (*c->p != '}}') {{\n        for (;;) {{\n            const char *k = mora_json_parse_str(c, a);\n            mora_json_ws(c);\n            if (*c->p != ':') mora_json_fail(\"json: mengharapkan ':'\");\n            c->p++;\n            {0} val = mora_json_read_{1}(c, a);\n            mora_map_set_raw(&out, MORA_KEY_STR, sizeof(const char *), sizeof({0}), &k, &val, {2});\n            mora_json_ws(c);\n            if (*c->p == ',') {{ c->p++; continue; }}\n            if (*c->p == '}}') break;\n            mora_json_fail(\"json: objek tidak ditutup\");\n        }}\n    }}\n    c->p++;\n    return out;",
                        cv, vm, mark_fn
                    );
                }
                IrType::Schema(sname) => {
                    let _ = writeln!(
                        out,
                        "    mora_json_ws(c);\n    if (*c->p != '{{') mora_json_fail(\"json: mengharapkan objek '{0}'\");\n    c->p++;\n    {1} out = {{0}};",
                        sname, ct
                    );
                    if let Some(s) = schema_map.get(sname) {
                        for (fname, ft) in &s.fields {
                            if !matches!(ft, IrType::Option(_)) {
                                let _ = writeln!(out, "    bool has_{} = false;", fname);
                            }
                        }
                        let _ = writeln!(out, "    mora_json_ws(c);");
                        let _ = writeln!(out, "    if (*c->p != '}}') {{");
                        let _ = writeln!(out, "        for (;;) {{");
                        let _ = writeln!(out, "            const char *k = mora_json_parse_str(c, a);");
                        let _ = writeln!(out, "            mora_json_ws(c);");
                        let _ = writeln!(out, "            if (*c->p != ':') mora_json_fail(\"json: mengharapkan ':'\");");
                        let _ = writeln!(out, "            c->p++;");
                        if s.fields.is_empty() {
                            let _ = writeln!(out, "            (void)k; mora_json_skip_value(c);");
                        } else {
                            for (idx, (fname, ft)) in s.fields.iter().enumerate() {
                                let kw = if idx == 0 { "if" } else { "else if" };
                                let fm = ir_type_mangle(ft);
                                if matches!(ft, IrType::Option(_)) {
                                    let _ = writeln!(
                                        out,
                                        "            {} (strcmp(k, \"{}\") == 0) {{ out.f_{} = mora_json_read_{}(c, a); }}",
                                        kw, fname, fname, fm
                                    );
                                } else {
                                    let _ = writeln!(
                                        out,
                                        "            {} (strcmp(k, \"{}\") == 0) {{ out.f_{} = mora_json_read_{}(c, a); has_{} = true; }}",
                                        kw, fname, fname, fm, fname
                                    );
                                }
                            }
                            let _ = writeln!(out, "            else {{ mora_json_skip_value(c); }}");
                        }
                        let _ = writeln!(out, "            mora_json_ws(c);");
                        let _ = writeln!(out, "            if (*c->p == ',') {{ c->p++; continue; }}");
                        let _ = writeln!(out, "            if (*c->p == '}}') break;");
                        let _ = writeln!(out, "            mora_json_fail(\"json: objek tidak ditutup\");");
                        let _ = writeln!(out, "        }}");
                        let _ = writeln!(out, "    }}");
                        let _ = writeln!(out, "    c->p++;");
                        for (fname, ft) in &s.fields {
                            if !matches!(ft, IrType::Option(_)) {
                                let _ = writeln!(
                                    out,
                                    "    if (!has_{}) mora_json_fail(\"json: field '{}.{}' hilang\");",
                                    fname, sname, fname
                                );
                            }
                        }
                    } else {
                        let _ = writeln!(out, "    (void)a; mora_json_skip_value(c);");
                    }
                    let _ = writeln!(out, "    return out;");
                }
                IrType::Void => {
                    let _ = writeln!(out, "    (void)a; mora_json_skip_value(c);");
                }
                _ => {
                    let _ = writeln!(
                        out,
                        "    (void)c; (void)a; mora_json_fail(\"json.parse belum mendukung target tipe ini\");\n    {} dummy = {{0}}; return dummy;",
                        ct
                    );
                }
            }
            let _ = writeln!(out, "}}\n");
        }
    }

    for sname in db_schemas.keys() {
        let s_ty = IrType::Schema(sname.clone());
        let s_ct = c_type_mode(&s_ty, uses_autograd);
        let mark_fn = if type_contains_cow(&s_ty, schema_map, enum_map) {
            format!("mora_mark_raw_{}", ir_type_mangle(&s_ty))
        } else {
            "NULL".to_string()
        };
        let _ = writeln!(
            out,
            "static MoraList mora_db_query_{}(MoraArena *a, const char *path, const char *sql, MoraList params, bool has_params) {{",
            sname
        );
        let _ = writeln!(out, "    (void)a;");
        let _ = writeln!(out, "    sqlite3 *db = mora_db_connection(path);");
        let _ = writeln!(out, "    bool stmt_cached = false;");
        let _ = writeln!(
            out,
            "    sqlite3_stmt *stmt = mora_db_prepare_cached(db, sql ? sql : \"\", &stmt_cached);"
        );
        let _ = writeln!(out, "    if (!stmt) {{");
        let _ = writeln!(
            out,
            "        fprintf(stderr, \"error[E0401]: gagal menyiapkan query SQLite: %s\\n\", sqlite3_errmsg(db));"
        );
        let _ = writeln!(out, "        exit(1);");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "    if (has_params) mora_db_bind_str_list(stmt, params);");
        let _ = writeln!(out, "    int ncols = sqlite3_column_count(stmt);");
        if let Some(s) = schema_map.get(sname) {
            for idx in 0..s.fields.len() {
                let _ = writeln!(out, "    int col_{} = -1;", idx);
            }
            let _ = writeln!(out, "    for (int ci = 0; ci < ncols; ci++) {{");
            let _ = writeln!(out, "        const char *cname = sqlite3_column_name(stmt, ci);");
            let _ = writeln!(out, "        if (!cname) continue;");
            for (idx, (fname, _)) in s.fields.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "        if (col_{} < 0 && strcmp(cname, \"{}\") == 0) col_{} = ci;",
                    idx, fname, idx
                );
            }
            let _ = writeln!(out, "    }}");
            for (idx, (fname, _)) in s.fields.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "    if (col_{} < 0) {{ mora_db_stmt_release(stmt, stmt_cached); fprintf(stderr, \"error[E0401]: kolom '{}' tidak ditemukan pada hasil query SQLite\\n\"); exit(1); }}",
                    idx, fname
                );
            }
            let _ = writeln!(
                out,
                "    MoraList out = mora_list_new(sizeof({}), 0u);",
                s_ct
            );
            let _ = writeln!(out, "    int rc;");
            let _ = writeln!(out, "    while ((rc = sqlite3_step(stmt)) == SQLITE_ROW) {{");
            let _ = writeln!(out, "        {} row = {{0}};", s_ct);
            for (idx, (fname, ft)) in s.fields.iter().enumerate() {
                match ft {
                    IrType::I64 => {
                        let _ = writeln!(out, "        row.f_{} = mora_db_col_i64(stmt, col_{});", fname, idx);
                    }
                    IrType::F32 => {
                        if uses_autograd {
                            let _ = writeln!(
                                out,
                                "        row.f_{} = (MoraAgF32){{ mora_db_col_f32(stmt, col_{}), 0.0f, -1, false }};",
                                fname, idx
                            );
                        } else {
                            let _ = writeln!(out, "        row.f_{} = mora_db_col_f32(stmt, col_{});", fname, idx);
                        }
                    }
                    IrType::Bool => {
                        let _ = writeln!(out, "        row.f_{} = mora_db_col_bool(stmt, col_{});", fname, idx);
                    }
                    IrType::Str => {
                        let _ = writeln!(out, "        row.f_{} = mora_db_col_str(a, stmt, col_{});", fname, idx);
                    }
                    _ => {}
                }
            }
            let _ = writeln!(
                out,
                "        mora_list_push_raw(&out, &row, sizeof({}), {});",
                s_ct, mark_fn
            );
            let _ = writeln!(out, "    }}");
            let _ = writeln!(out, "    if (rc != SQLITE_DONE) {{");
            let _ = writeln!(
                out,
                "        fprintf(stderr, \"error[E0401]: gagal membaca baris SQLite: %s\\n\", sqlite3_errmsg(db));"
            );
            let _ = writeln!(out, "        mora_db_stmt_release(stmt, stmt_cached); exit(1);");
            let _ = writeln!(out, "    }}");
        } else {
            let _ = writeln!(out, "    (void)ncols;");
            let _ = writeln!(
                out,
                "    MoraList out = mora_list_new(sizeof({}), 0u);",
                s_ct
            );
        }
        let _ = writeln!(out, "    mora_db_stmt_release(stmt, stmt_cached);");
        let _ = writeln!(out, "    return out;");
        let _ = writeln!(out, "}}\n");
    }
}

pub(super) fn emit_server_adapters(
    out: &mut String,
    program: &IrProgram,
    uses_autograd: bool,
    forward_only: bool,
) {
    let mut http_handlers: BTreeMap<String, ()> = BTreeMap::new();
    let mut mcp_tools: BTreeMap<String, (Option<String>, IrType)> = BTreeMap::new();
    let mut ffi_callbacks: BTreeMap<String, (Vec<IrType>, IrType)> = BTreeMap::new();

    for func in &program.functions {
        for instr in &func.instrs {
            match instr {
                IrInstr::HttpServe { handler_fn, .. } => {
                    http_handlers.insert(handler_fn.clone(), ());
                }
                IrInstr::McpRegisterTool {
                    handler_fn,
                    input_schema,
                    ret_ty,
                    ..
                } => {
                    mcp_tools
                        .entry(handler_fn.clone())
                        .or_insert_with(|| (input_schema.clone(), ret_ty.clone()));
                }
                IrInstr::FfiCallback {
                    func: cb_fn,
                    params,
                    ret_ty,
                    ..
                } => {
                    ffi_callbacks
                        .entry(cb_fn.clone())
                        .or_insert_with(|| (params.clone(), ret_ty.clone()));
                }
                _ => {}
            }
        }
    }

    for (cb_fn, (params, ret_ty)) in &ffi_callbacks {
        let cf = super::c_fn_ident(cb_fn);
        let c_params = if params.is_empty() {
            "void".to_string()
        } else {
            params
                .iter()
                .enumerate()
                .map(|(i, pt)| format!("{} p_{}", c_type(pt), i))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let sig = format!("static {} mora_cb_{}({})", c_type(ret_ty), cb_fn, c_params);
        if forward_only {
            let _ = writeln!(out, "{};", sig);
            continue;
        }
        let _ = writeln!(out, "{} {{", sig);
        let _ = writeln!(out, "    MoraArenaPool pool = {{NULL, 0}};");
        let mut call_args = vec!["&pool".to_string(), "1".to_string()];
        for (i, pt) in params.iter().enumerate() {
            if uses_autograd {
                match pt {
                    IrType::F32 => call_args.push(format!("mora_ag_float(p_{})", i)),
                    IrType::Tensor { .. } => call_args.push(format!("mora_ag_wrap(p_{})", i)),
                    _ => call_args.push(format!("p_{}", i)),
                }
            } else {
                call_args.push(format!("p_{}", i));
            }
        }
        let call_expr = format!("{}({})", cf, call_args.join(", "));
        match ret_ty {
            IrType::Void => {
                let _ = writeln!(out, "    {};", call_expr);
                let _ = writeln!(out, "    mora_pool_free(&pool);");
            }
            IrType::F32 if uses_autograd => {
                let _ = writeln!(out, "    float res = {}.val;", call_expr);
                let _ = writeln!(out, "    mora_pool_free(&pool);");
                let _ = writeln!(out, "    return res;");
            }
            IrType::Tensor { .. } if uses_autograd => {
                let _ = writeln!(out, "    MoraTensor res = {}.t;", call_expr);
                let _ = writeln!(out, "    mora_pool_free(&pool);");
                let _ = writeln!(out, "    return res;");
            }
            other => {
                let _ = writeln!(out, "    {} res = {};", c_type(other), call_expr);
                let _ = writeln!(out, "    mora_pool_free(&pool);");
                let _ = writeln!(out, "    return res;");
            }
        }
        let _ = writeln!(out, "}}\n");
    }

    for handler_fn in http_handlers.keys() {
        let cf = super::c_fn_ident(handler_fn);
        if forward_only {
            let _ = writeln!(
                out,
                "static MoraHttpResponse mora_http_adapter_{}(MoraArenaPool *pool, MoraHttpRequest req);",
                handler_fn
            );
        } else {
            let _ = writeln!(
                out,
                "static MoraHttpResponse mora_http_adapter_{}(MoraArenaPool *pool, MoraHttpRequest req) {{\n    return {}(pool, 0, req);\n}}\n",
                handler_fn, cf
            );
        }
    }

    for (handler_fn, (input_schema, ret_ty)) in &mcp_tools {
        let cf = super::c_fn_ident(handler_fn);
        let sig = format!(
            "static const char *mora_mcp_adapter_{}(MoraArenaPool *pool, const char *args_json, bool *is_object_out, bool *is_plain_text_out, bool *parse_err_out, const char **err_msg_out)",
            handler_fn
        );
        if forward_only {
            let _ = writeln!(out, "{};", sig);
            continue;
        }
        let _ = writeln!(out, "{} {{", sig);
        let _ = writeln!(
            out,
            "    *is_object_out = false; *is_plain_text_out = false; *parse_err_out = false; *err_msg_out = NULL;"
        );
        let call_expr = if let Some(sname) = input_schema {
            let sty = IrType::Schema(sname.clone());
            let sct = c_type_mode(&sty, uses_autograd);
            let sm = ir_type_mangle(&sty);
            let _ = writeln!(out, "    {} arg = {{0}};", sct);
            let _ = writeln!(out, "    g_mora_json_catch = true;");
            let _ = writeln!(
                out,
                "    if (setjmp(g_mora_json_jmp) != 0) {{ g_mora_json_catch = false; *parse_err_out = true; *err_msg_out = g_mora_json_err_msg; return \"\"; }}"
            );
            let _ = writeln!(
                out,
                "    {{ MoraJsonCur _cur = {{ args_json ? args_json : \"{{}}\" }}; arg = mora_json_read_{}(&_cur, &g_mora_sys_arena); mora_json_ws(&_cur); if (*_cur.p != '\\0') mora_json_fail(\"karakter sisa argumen JSON\"); }}",
                sm
            );
            let _ = writeln!(out, "    g_mora_json_catch = false;");
            format!("{}(pool, 0, arg)", cf)
        } else {
            let _ = writeln!(out, "    (void)args_json;");
            format!("{}(pool, 0)", cf)
        };

        match ret_ty {
            IrType::Void => {
                let _ = writeln!(out, "    {};", call_expr);
                let _ = writeln!(out, "    *is_plain_text_out = true;");
                let _ = writeln!(out, "    return \"ok\";");
            }
            IrType::Str => {
                let _ = writeln!(out, "    const char *res = {};", call_expr);
                let _ = writeln!(out, "    *is_plain_text_out = true;");
                let _ = writeln!(out, "    return res ? res : \"\";");
            }
            other => {
                let rct = c_type_mode(other, uses_autograd);
                let rm = ir_type_mangle(other);
                let is_obj = matches!(other, IrType::Schema(_) | IrType::Map(_, _));
                let _ = writeln!(out, "    {} res = {};", rct, call_expr);
                if is_obj {
                    let _ = writeln!(out, "    *is_object_out = true;");
                }
                let _ = writeln!(
                    out,
                    "    MoraStrBuf _sb; mora_sb_init(&_sb); mora_json_write_{}(&_sb, res); return mora_sb_finish(&g_mora_sys_arena, &_sb);",
                    rm
                );
            }
        }
        let _ = writeln!(out, "}}\n");
    }

    if forward_only && (!http_handlers.is_empty() || !mcp_tools.is_empty() || !ffi_callbacks.is_empty()) {
        out.push('\n');
    }
}

