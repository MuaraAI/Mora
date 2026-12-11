// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::fmt;

use super::types::{IrInstr, IrLValueStep, IrProgram};

impl fmt::Display for IrProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for s in &self.schemas {
            writeln!(f, "schema {} {{", s.name)?;
            for (fname, fty) in &s.fields {
                writeln!(f, "    {}: {}", fname, fty)?;
            }
            writeln!(f, "}}\n")?;
        }
        for e in &self.enums {
            writeln!(f, "enum {} {{", e.name)?;
            for (vname, fts) in &e.variants {
                if fts.is_empty() {
                    writeln!(f, "    {}", vname)?;
                } else {
                    let ps: Vec<String> = fts.iter().map(|t| t.to_string()).collect();
                    writeln!(f, "    {}({})", vname, ps.join(", "))?;
                }
            }
            writeln!(f, "}}\n")?;
        }
        for ef in &self.extern_fns {
            let params: Vec<String> = ef.params.iter().map(|t| t.to_string()).collect();
            writeln!(f, "extern fn {}({}) -> {}\n", ef.name, params.join(", "), ef.ret_ty)?;
        }
        for func in &self.functions {
            let params: Vec<String> = func
                .params
                .iter()
                .enumerate()
                .map(|(idx, (v, t))| {
                    if idx == 0 && func.mut_self {
                        format!("var {}: {}", v, t)
                    } else {
                        format!("{}: {}", v, t)
                    }
                })
                .collect();
            writeln!(f, "fn {}({}) -> {} {{", func.name, params.join(", "), func.ret_ty)?;
            for instr in &func.instrs {
                writeln!(f, "    {}", instr)?;
            }
            writeln!(f, "}}\n")?;
        }
        Ok(())
    }
}

impl fmt::Display for IrInstr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrInstr::ArenaMark { id, region } => write!(f, "ARENA_MARK #{} [{}]", id, region),
            IrInstr::ArenaReset { id, region } => write!(f, "ARENA_RESET #{} [{}]", id, region),
            IrInstr::PromoteTensor { dst, src } => {
                write!(f, "{} = PROMOTE_TO_CALLER {}", dst, src)
            }
            IrInstr::PromoteStr { dst, src } => {
                write!(f, "{} = PROMOTE_STR_TO_CALLER {}", dst, src)
            }
            IrInstr::ConstInt { dst, val } => write!(f, "{} = CONST_I64 {}", dst, val),
            IrInstr::ConstFloat { dst, val } => write!(f, "{} = CONST_F32 {}", dst, val),
            IrInstr::ConstF64 { dst, val } => write!(f, "{} = CONST_F64 {}", dst, val),
            IrInstr::ConstBool { dst, val } => write!(f, "{} = CONST_BOOL {}", dst, val),
            IrInstr::ConstStr { dst, val } => write!(f, "{} = CONST_STR {:?}", dst, val),
            IrInstr::LoadVar { dst, var, ty } => write!(f, "{} = LOAD {} : {}", dst, var, ty),
            IrInstr::StoreVar { var, src, ty } => write!(f, "STORE {} = {} : {}", var, src, ty),
            IrInstr::Unary {
                dst,
                op,
                src,
                ty,
                region,
            } => write!(f, "{} = UNARY {:?} {} : {} [{}]", dst, op, src, ty, region),
            IrInstr::Binary {
                dst,
                op,
                lhs,
                rhs,
                out_ty,
                region,
                ..
            } => write!(
                f,
                "{} = BIN {:?} {}, {} : {} [{}]",
                dst, op, lhs, rhs, out_ty, region
            ),
            IrInstr::TensorZeros { dst, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_ZEROS [{}] [{}]", dst, d.join(", "), region)
            }
            IrInstr::TensorOnes { dst, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_ONES [{}] [{}]", dst, d.join(", "), region)
            }
            IrInstr::TensorRand { dst, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_RAND [{}] [{}]", dst, d.join(", "), region)
            }
            IrInstr::TensorRelu { dst, src, region } => {
                write!(f, "{} = TENSOR_RELU {} [{}]", dst, src, region)
            }
            IrInstr::TensorTranspose { dst, src, region } => {
                write!(f, "{} = TENSOR_TRANSPOSE {} [{}]", dst, src, region)
            }
            IrInstr::TensorReshape { dst, src, dims, region } => {
                let d: Vec<String> = dims.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_RESHAPE {}, [{}] [{}]", dst, src, d.join(", "), region)
            }
            IrInstr::TensorPermute { dst, src, axes, region } => {
                let a: Vec<String> = axes.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TENSOR_PERMUTE {}, [{}] [{}]", dst, src, a.join(", "), region)
            }
            IrInstr::TensorConcat { dst, a, b, axis, region } => {
                write!(f, "{} = TENSOR_CONCAT {}, {}, {} [{}]", dst, a, b, axis, region)
            }
            IrInstr::TensorSplit { dst, src, axis, chunks, region } => {
                write!(f, "{} = TENSOR_SPLIT {}, {}, {} [{}]", dst, src, axis, chunks, region)
            }
            IrInstr::TensorExp { dst, src, region } => {
                write!(f, "{} = TENSOR_EXP {} [{}]", dst, src, region)
            }
            IrInstr::TensorLog { dst, src, region } => {
                write!(f, "{} = TENSOR_LOG {} [{}]", dst, src, region)
            }
            IrInstr::TensorSigmoid { dst, src, region } => {
                write!(f, "{} = TENSOR_SIGMOID {} [{}]", dst, src, region)
            }
            IrInstr::TensorTanh { dst, src, region } => {
                write!(f, "{} = TENSOR_TANH {} [{}]", dst, src, region)
            }
            IrInstr::TensorSoftmax { dst, src, region } => {
                write!(f, "{} = TENSOR_SOFTMAX {} [{}]", dst, src, region)
            }
            IrInstr::TensorSilu { dst, src, region } => {
                write!(f, "{} = TENSOR_SILU {} [{}]", dst, src, region)
            }
            IrInstr::GpuMatmulFused {
                dst,
                lhs,
                rhs,
                bias,
                act,
                region,
            } => {
                if let Some(b) = bias {
                    write!(
                        f,
                        "{} = GPU_MATMUL_FUSED({} @ {} + {}, act={}) [{}]",
                        dst, lhs, rhs, b, act, region
                    )
                } else {
                    write!(
                        f,
                        "{} = GPU_MATMUL_FUSED({} @ {}, act={}) [{}]",
                        dst, lhs, rhs, act, region
                    )
                }
            }
            IrInstr::TensorRmsNorm {
                dst,
                x,
                weight,
                eps,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_RMSNORM {}, {}, {} [{}]",
                    dst, x, weight, eps, region
                )
            }
            IrInstr::TensorEmbed {
                dst,
                table,
                id,
                region,
            } => {
                write!(f, "{} = TENSOR_EMBED {}, {} [{}]", dst, table, id, region)
            }
            IrInstr::TensorRope {
                dst,
                x,
                pos,
                theta,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_ROPE {}, {}, {} [{}]",
                    dst, x, pos, theta, region
                )
            }
            IrInstr::TensorCacheWrite {
                dst,
                cache,
                pos,
                row,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_CACHE_WRITE {}, {}, {} [{}]",
                    dst, cache, pos, row, region
                )
            }
            IrInstr::TensorKvAttention {
                dst,
                q,
                k_cache,
                v_cache,
                kv_len,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_KV_ATTN {}, {}, {}, {} [{}]",
                    dst, q, k_cache, v_cache, kv_len, region
                )
            }
            IrInstr::TensorCausalAttention {
                dst,
                q,
                k,
                v,
                region,
            } => {
                write!(
                    f,
                    "{} = TENSOR_CAUSAL_ATTN {}, {}, {} [{}]",
                    dst, q, k, v, region
                )
            }
            IrInstr::TensorArgmax { dst, src } => write!(f, "{} = TENSOR_ARGMAX {}", dst, src),
            IrInstr::TensorSum { dst, src } => write!(f, "{} = TENSOR_SUM {}", dst, src),
            IrInstr::TensorMean { dst, src } => write!(f, "{} = TENSOR_MEAN {}", dst, src),
            IrInstr::TensorMseLoss { dst, pred, target } => {
                write!(f, "{} = TENSOR_MSE_LOSS {}, {}", dst, pred, target)
            }
            IrInstr::TensorCrossEntropy {
                dst,
                logits,
                targets,
            } => write!(f, "{} = TENSOR_CROSS_ENTROPY {}, {}", dst, logits, targets),
            IrInstr::TensorShape { dst, src } => write!(f, "{} = TENSOR_SHAPE {}", dst, src),
            IrInstr::ShapeLen { dst, src } => write!(f, "{} = SHAPE_LEN {}", dst, src),
            IrInstr::ShapeIndex { dst, src, idx } => {
                write!(f, "{} = SHAPE_INDEX {}[{}]", dst, src, idx)
            }
            IrInstr::StrLen { dst, src } => write!(f, "{} = STR_LEN {}", dst, src),
            IrInstr::EnvGet { dst, key, region } => {
                write!(f, "{} = ENV_GET {} [{}]", dst, key, region)
            }
            IrInstr::EnvGetOr {
                dst,
                key,
                default,
                region,
            } => {
                write!(f, "{} = ENV_GET_OR {}, {} [{}]", dst, key, default, region)
            }
            IrInstr::GgufMeta {
                dst,
                path,
                key,
                region,
            } => {
                write!(f, "{} = GGUF_META {}, {} [{}]", dst, path, key, region)
            }
            IrInstr::GgufLoad {
                dst,
                path,
                name,
                region,
            } => {
                write!(f, "{} = GGUF_LOAD {}, {} [{}]", dst, path, name, region)
            }
            IrInstr::GgufSave {
                path,
                name,
                tensor,
                quant,
            } => {
                write!(f, "GGUF_SAVE {}, {}, {}, {:?}", path, name, tensor, quant)
            }
            IrInstr::GgufSetMeta { path, key, value } => {
                write!(f, "GGUF_SET_META {}, {}, {}", path, key, value)
            }
            IrInstr::TensorConst {
                dst,
                shape,
                data,
                region,
            } => {
                let s: Vec<String> = shape.iter().map(|d| d.to_string()).collect();
                write!(
                    f,
                    "{} = TENSOR_CONST [{}]({} elems) [{}]",
                    dst,
                    s.join(", "),
                    data.len(),
                    region
                )
            }
            IrInstr::AutogradReset => write!(f, "AUTOGRAD_RESET"),
            IrInstr::AutogradTrack { dst, src, region } => {
                write!(f, "{} = AUTOGRAD_TRACK {} [{}]", dst, src, region)
            }
            IrInstr::AutogradDetach { dst, src, region } => {
                write!(f, "{} = AUTOGRAD_DETACH {} [{}]", dst, src, region)
            }
            IrInstr::AutogradBackward { loss } => {
                write!(f, "AUTOGRAD_BACKWARD {}", loss)
            }
            IrInstr::AutogradGrad { dst, src, region } => {
                write!(f, "{} = AUTOGRAD_GRAD {} [{}]", dst, src, region)
            }
            IrInstr::AssertTensorShape { src, expected_dims } => {
                let parts: Vec<String> = expected_dims
                    .iter()
                    .map(|d| match d {
                        Some(v) => v.to_string(),
                        None => "?".to_string(),
                    })
                    .collect();
                write!(f, "ASSERT_SHAPE {}, [{}]", src, parts.join(", "))
            }
            IrInstr::Assert { cond, message } => match message {
                Some(m) => write!(f, "ASSERT {} {}", cond, m),
                None => write!(f, "ASSERT {}", cond),
            },
            IrInstr::AssertEq {
                lhs,
                rhs,
                lhs_ty,
                rhs_ty,
            } => write!(f, "ASSERT_EQ {}, {} [{}, {}]", lhs, rhs, lhs_ty, rhs_ty),
            IrInstr::AssertNear { lhs, rhs, tol } => {
                write!(f, "ASSERT_NEAR {}, {}, {}", lhs, rhs, tol)
            }
            IrInstr::CastInt { dst, src, .. } => write!(f, "{} = CAST_I64 {}", dst, src),
            IrInstr::CastFloat { dst, src, .. } => write!(f, "{} = CAST_F32 {}", dst, src),
            IrInstr::CastF64 { dst, src, .. } => write!(f, "{} = CAST_F64 {}", dst, src),
            IrInstr::ToStr {
                dst, src, region, ..
            } => write!(f, "{} = TO_STR {} [{}]", dst, src, region),
            IrInstr::StructInit { dst, schema, .. } => {
                write!(f, "{} = STRUCT_INIT {}", dst, schema)
            }
            IrInstr::FieldGet {
                dst, obj, field, ..
            } => write!(f, "{} = FIELD_GET {}.{}", dst, obj, field),
            IrInstr::FieldSet { var, path, val, .. } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx, .. } => format!("[{}]", idx),
                        IrLValueStep::MapIndex { key, .. } => format!("[{}]", key),
                    })
                    .collect();
                write!(f, "FIELD_SET {}{} = {}", var, p.join(""), val)
            }
            IrInstr::ListNew { dst, elem_ty, items } => {
                let args: Vec<String> = items.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = LIST_NEW<{}> [{}]", dst, elem_ty, args.join(", "))
            }
            IrInstr::ListLen { dst, src } => write!(f, "{} = LIST_LEN {}", dst, src),
            IrInstr::ListGet {
                dst,
                list,
                idx,
                elem_ty,
            } => {
                write!(f, "{} = LIST_GET<{}> {}[{}]", dst, elem_ty, list, idx)
            }
            IrInstr::ListSet {
                var,
                path,
                idx,
                val,
                elem_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key, .. } => format!("[{}]", key),
                    })
                    .collect();
                write!(f, "LIST_SET<{}> {}{}[{}] = {}", elem_ty, var, p.join(""), idx, val)
            }
            IrInstr::ListPush {
                var,
                path,
                val,
                elem_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key, .. } => format!("[{}]", key),
                    })
                    .collect();
                write!(f, "LIST_PUSH<{}> {}{}.push({})", elem_ty, var, p.join(""), val)
            }
            IrInstr::ListAppend {
                dst,
                list,
                val,
                elem_ty,
            } => {
                write!(f, "{} = LIST_APPEND<{}>({}, {})", dst, elem_ty, list, val)
            }
            IrInstr::ShapeToList { dst, src } => write!(f, "{} = SHAPE_TO_LIST {}", dst, src),
            IrInstr::StrOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = STR_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::MapNew {
                dst,
                key_ty,
                val_ty,
                entries,
            } => {
                let es: Vec<String> = entries.iter().map(|(k, v)| format!("{}: {}", k, v)).collect();
                write!(
                    f,
                    "{} = MAP_NEW<{}, {}> {{{}}}",
                    dst,
                    key_ty,
                    val_ty,
                    es.join(", ")
                )
            }
            IrInstr::MapLen { dst, src } => write!(f, "{} = MAP_LEN {}", dst, src),
            IrInstr::MapGet {
                dst,
                map,
                key,
                key_ty,
                val_ty,
            } => write!(f, "{} = MAP_GET<{}, {}> {}[{}]", dst, key_ty, val_ty, map, key),
            IrInstr::MapGetOr {
                dst,
                map,
                key,
                default,
                key_ty,
                val_ty,
            } => write!(
                f,
                "{} = MAP_GET_OR<{}, {}>({}, {}, {})",
                dst, key_ty, val_ty, map, key, default
            ),
            IrInstr::MapHas {
                dst,
                map,
                key,
                key_ty,
            } => write!(f, "{} = MAP_HAS<{}>({}, {})", dst, key_ty, map, key),
            IrInstr::MapSet {
                var,
                path,
                key,
                val,
                key_ty,
                val_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                write!(
                    f,
                    "MAP_SET<{}, {}> {}{}[{}] = {}",
                    key_ty,
                    val_ty,
                    var,
                    p.join(""),
                    key,
                    val
                )
            }
            IrInstr::MapRemove {
                dst,
                var,
                path,
                key,
                key_ty,
                val_ty,
            } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                write!(
                    f,
                    "{} = MAP_REMOVE<{}, {}> {}{}.remove({})",
                    dst,
                    key_ty,
                    val_ty,
                    var,
                    p.join(""),
                    key
                )
            }
            IrInstr::MapKeys { dst, map, key_ty } => {
                write!(f, "{} = MAP_KEYS<{}>({})", dst, key_ty, map)
            }
            IrInstr::MapValues { dst, map, val_ty } => {
                write!(f, "{} = MAP_VALUES<{}>({})", dst, val_ty, map)
            }
            IrInstr::FsOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = FS_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::TermOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TERM_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::PtyOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = PTY_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::SysAiOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = {}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::OsArgs { dst } => write!(f, "{} = OS_ARGS()", dst),
            IrInstr::OsExit { code } => write!(f, "OS_EXIT {}", code),
            IrInstr::OsPid { dst } => write!(f, "{} = OS_PID()", dst),
            IrInstr::OsChmod { path, mode } => write!(f, "OS_CHMOD {}, {}", path, mode),
            IrInstr::ProcRun {
                dst,
                cmd,
                args,
                env,
                region,
            } => {
                if let Some(e) = env {
                    write!(f, "{} = PROC_RUN({}, {}, {}) [{}]", dst, cmd, args, e, region)
                } else {
                    write!(f, "{} = PROC_RUN({}, {}) [{}]", dst, cmd, args, region)
                }
            }
            IrInstr::Eprint { src, ty } => write!(f, "EPRINT {} : {}", src, ty),
            IrInstr::IoReadLine { dst, region } => {
                write!(f, "{} = IO_READ_LINE() [{}]", dst, region)
            }
            IrInstr::IoReadExact { dst, len, region } => {
                write!(f, "{} = IO_READ_EXACT({}) [{}]", dst, len, region)
            }
            IrInstr::IoWriteBytes { dst, data } => {
                write!(f, "{} = IO_WRITE_BYTES({})", dst, data)
            }
            IrInstr::TimeOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = TIME_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::MathOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = MATH_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::CryptoOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = CRYPTO_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::RegexOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = REGEX_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::ArchiveOp {
                dst,
                op,
                arg,
                region,
                ..
            } => write!(f, "{} = {}({}) [{}]", dst, op, arg, region),
            IrInstr::HttpQueryParam {
                dst,
                query,
                key,
                region,
            } => write!(f, "{} = HTTP_QUERY_PARAM({}, {}) [{}]", dst, query, key, region),
            IrInstr::HttpBinaryOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = HTTP_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::TensorCosineSim {
                dst,
                a,
                b,
                out_ty,
                region,
            } => write!(f, "{} = COSINE_SIM<{}>({}, {}) [{}]", dst, out_ty, a, b, region),
            IrInstr::TensorL2Norm {
                dst,
                src,
                out_ty,
                region,
            } => write!(f, "{} = L2_NORM<{}>({}) [{}]", dst, out_ty, src, region),
            IrInstr::TensorTopk {
                dst,
                scores,
                k,
                region,
            } => write!(f, "{} = TOPK({}, {}) [{}]", dst, scores, k, region),
            IrInstr::JsonStringify {
                dst,
                src,
                src_ty,
                region,
            } => write!(f, "{} = JSON_STRINGIFY<{}>({}) [{}]", dst, src_ty, src, region),
            IrInstr::ConfigToJson {
                dst,
                format,
                raw,
                region,
            } => write!(f, "{} = {}_TO_JSON({}) [{}]", dst, format, raw, region),
            IrInstr::JsonParse {
                dst,
                raw,
                target_ty,
                region,
                ..
            } => write!(f, "{} = JSON_PARSE<{}>({}) [{}]", dst, target_ty, raw, region),
            IrInstr::DbOp {
                dst,
                op,
                args,
                schema,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                if let Some(s) = schema {
                    write!(f, "{} = DB_{}<{}>({}) [{}]", dst, op, s, a.join(", "), region)
                } else {
                    write!(f, "{} = DB_{}({}) [{}]", dst, op, a.join(", "), region)
                }
            }
            IrInstr::TensorIndex { dst, src, idx } => {
                write!(f, "{} = TENSOR_INDEX({}, {})", dst, src, idx)
            }
            IrInstr::HttpHeaderGet {
                dst,
                src,
                name,
                region,
                ..
            } => write!(f, "{} = HTTP_HEADER_GET({}, {}) [{}]", dst, src, name, region),
            IrInstr::HttpMakeResponse {
                dst,
                status,
                body,
                region,
                ..
            } => write!(f, "{} = HTTP_MAKE_RESPONSE({}, {}) [{}]", dst, status, body, region),
            IrInstr::HttpSseResponse {
                dst,
                events,
                region,
                ..
            } => write!(f, "{} = HTTP_SSE_RESPONSE({}) [{}]", dst, events, region),
            IrInstr::HttpServe {
                addr, handler_fn, ..
            } => write!(f, "HTTP_SERVE({}, {})", addr, handler_fn),
            IrInstr::McpRegisterTool {
                name, handler_fn, ..
            } => write!(f, "MCP_REGISTER_TOOL({}, {})", name, handler_fn),
            IrInstr::McpDispatchJsonrpc {
                dst,
                body,
                server_name,
                server_version,
                region,
            } => write!(
                f,
                "{} = MCP_DISPATCH_JSONRPC({}, {}, {}) [{}]",
                dst, body, server_name, server_version, region
            ),
            IrInstr::McpServeStdio {
                server_name,
                server_version,
            } => write!(f, "MCP_SERVE_STDIO({}, {})", server_name, server_version),
            IrInstr::McpServeHttp {
                addr,
                server_name,
                server_version,
                ..
            } => write!(f, "MCP_SERVE_HTTP({}, {}, {})", addr, server_name, server_version),
            IrInstr::OptionSome { dst, val, inner_ty } => {
                write!(f, "{} = OPTION_SOME<{}>({})", dst, inner_ty, val)
            }
            IrInstr::OptionNone { dst, inner_ty } => {
                write!(f, "{} = OPTION_NONE<{}>", dst, inner_ty)
            }
            IrInstr::ResultOk {
                dst,
                val,
                ok_ty,
                err_ty,
            } => write!(f, "{} = RESULT_OK<{}, {}>({})", dst, ok_ty, err_ty, val),
            IrInstr::ResultErr {
                dst,
                val,
                ok_ty,
                err_ty,
            } => write!(f, "{} = RESULT_ERR<{}, {}>({})", dst, ok_ty, err_ty, val),
            IrInstr::EnumInit {
                dst,
                enum_name,
                tag,
                fields,
            } => {
                let fs: Vec<String> = fields.iter().map(|(r, _)| r.to_string()).collect();
                write!(f, "{} = ENUM_INIT {}#{}({})", dst, enum_name, tag, fs.join(", "))
            }
            IrInstr::SumTag { dst, src, sum_ty } => {
                write!(f, "{} = SUM_TAG<{}>({})", dst, sum_ty, src)
            }
            IrInstr::SumField {
                dst,
                src,
                sum_ty,
                tag,
                field_idx,
                ..
            } => {
                write!(f, "{} = SUM_FIELD<{}>({}#{}[{}])", dst, sum_ty, src, tag, field_idx)
            }
            IrInstr::Call {
                dst,
                func,
                args,
                ret_ty,
                region,
            } => {
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(
                    f,
                    "{} = CALL {}({}) -> {} [{}]",
                    dst,
                    func,
                    a.join(", "),
                    ret_ty,
                    region
                )
            }
            IrInstr::MakeClosure {
                dst,
                fn_name,
                captures,
                ..
            } => {
                let cs: Vec<String> = captures.iter().map(|(r, _)| r.to_string()).collect();
                write!(f, "{} = MAKE_CLOSURE {}({})", dst, fn_name, cs.join(", "))
            }
            IrInstr::CallClosure {
                dst,
                callee,
                args,
                ret_ty,
            } => {
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(
                    f,
                    "{} = CALL_CLOSURE {}({}) -> {}",
                    dst,
                    callee,
                    a.join(", "),
                    ret_ty
                )
            }
            IrInstr::CallMutSelf {
                dst,
                func,
                target_var,
                target_path,
                args,
                ret_ty,
                region,
                ..
            } => {
                let p: Vec<String> = target_path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(
                    f,
                    "{} = CALL_MUT_SELF {}({}{}; {}) -> {} [{}]",
                    dst,
                    func,
                    target_var,
                    p.join(""),
                    a.join(", "),
                    ret_ty,
                    region
                )
            }
            IrInstr::ExternCall {
                dst,
                func,
                args,
                ret_ty,
            } => {
                let a: Vec<String> = args.iter().map(|(r, _)| r.to_string()).collect();
                write!(f, "{} = EXTERN_CALL {}({}) -> {}", dst, func, a.join(", "), ret_ty)
            }
            IrInstr::FfiOp { dst, op, arg, arg2, arg3 } => match (arg, arg2, arg3) {
                (Some(r1), Some(r2), Some(r3)) => write!(f, "{} = FFI_{}({}, {}, {})", dst, op, r1, r2, r3),
                (Some(r1), Some(r2), None) => write!(f, "{} = FFI_{}({}, {})", dst, op, r1, r2),
                (Some(r1), None, None) => write!(f, "{} = FFI_{}({})", dst, op, r1),
                _ => write!(f, "{} = FFI_{}()", dst, op),
            },
            IrInstr::FfiCallback { dst, func, ret_ty, .. } => {
                write!(f, "{} = FFI_CALLBACK({}) -> {}", dst, func, ret_ty)
            }
            IrInstr::Spawn {
                dst,
                func_name,
                args,
                ret_ty,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = SPAWN {}({}) -> {}", dst, func_name, a.join(", "), ret_ty)
            }
            IrInstr::Join { dst, task, ret_ty } => {
                write!(f, "{} = JOIN({}) -> {}", dst, task, ret_ty)
            }
            IrInstr::ChanNew { dst, elem_ty, cap } => match cap {
                Some(c) => write!(f, "{} = CHAN_NEW<{}>({})", dst, elem_ty, c),
                None => write!(f, "{} = CHAN_NEW<{}>()", dst, elem_ty),
            },
            IrInstr::ChanSend {
                dst,
                chan,
                val,
                try_only,
                ..
            } => {
                let kind = if *try_only { "CHAN_TRY_SEND" } else { "CHAN_SEND" };
                write!(f, "{} = {}({}, {})", dst, kind, chan, val)
            }
            IrInstr::ChanRecv {
                dst,
                chan,
                timeout_ms,
                try_only,
                ..
            } => {
                if *try_only {
                    write!(f, "{} = CHAN_TRY_RECV({})", dst, chan)
                } else if let Some(ms) = timeout_ms {
                    write!(f, "{} = CHAN_RECV({}, timeout={})", dst, chan, ms)
                } else {
                    write!(f, "{} = CHAN_RECV({})", dst, chan)
                }
            }
            IrInstr::ChanClose { chan } => write!(f, "CHAN_CLOSE({})", chan),
            IrInstr::ChanIsClosed { dst, chan } => write!(f, "{} = CHAN_IS_CLOSED({})", dst, chan),
            IrInstr::ChanLen { dst, chan } => write!(f, "{} = CHAN_LEN({})", dst, chan),
            IrInstr::MutexNew { dst, init, elem_ty } => {
                write!(f, "{} = MUTEX_NEW<{}>({})", dst, elem_ty, init)
            }
            IrInstr::MutexOp {
                dst,
                mutex,
                op,
                arg,
                ..
            } => match arg {
                Some(a) => write!(f, "{} = MUTEX_{}({}, {})", dst, op, mutex, a),
                None => write!(f, "{} = MUTEX_{}({})", dst, op, mutex),
            },
            IrInstr::RwLockNew { dst, init, elem_ty } => {
                write!(f, "{} = RWLOCK_NEW<{}>({})", dst, elem_ty, init)
            }
            IrInstr::RwLockOp {
                dst,
                rwlock,
                op,
                arg,
                ..
            } => match arg {
                Some(a) => write!(f, "{} = RWLOCK_{}({}, {})", dst, op, rwlock, a),
                None => write!(f, "{} = RWLOCK_{}({})", dst, op, rwlock),
            },
            IrInstr::AtomicNew { dst, init, kind } => {
                write!(f, "{} = ATOMIC_NEW<{}>({})", dst, kind, init)
            }
            IrInstr::AtomicOp {
                dst,
                atomic,
                op,
                arg,
                arg2,
                kind,
            } => match (arg, arg2) {
                (Some(a), Some(b)) => write!(
                    f,
                    "{} = ATOMIC_{}<{}>({}, {}, {})",
                    dst, op, kind, atomic, a, b
                ),
                (Some(a), None) => write!(f, "{} = ATOMIC_{}<{}>({}, {})", dst, op, kind, atomic, a),
                _ => write!(f, "{} = ATOMIC_{}<{}>({})", dst, op, kind, atomic),
            },
            IrInstr::SelectWait { winner_dst, arms } => {
                write!(f, "{} = SELECT_WAIT({} arms)", winner_dst, arms.len())
            }
            IrInstr::UnixListen { dst, path, mode } => match mode {
                Some(m) => write!(f, "{} = UNIX_LISTEN({}, mode={})", dst, path, m),
                None => write!(f, "{} = UNIX_LISTEN({})", dst, path),
            },
            IrInstr::UnixConnect { dst, path } => write!(f, "{} = UNIX_CONNECT({})", dst, path),
            IrInstr::UnixOp {
                dst,
                target,
                op,
                arg,
                region,
                ..
            } => match arg {
                Some(a) => write!(f, "{} = UNIX_{}({}, {}) [{}]", dst, op, target, a, region),
                None => write!(f, "{} = UNIX_{}({}) [{}]", dst, op, target, region),
            },
            IrInstr::NetOp {
                dst,
                op,
                args,
                region,
                ..
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(f, "{} = NET_{}({}) [{}]", dst, op, a.join(", "), region)
            }
            IrInstr::OsSignalChan { dst, signals, region } => {
                write!(f, "{} = OS_SIGNAL_CHAN({}) [{}]", dst, signals, region)
            }
            IrInstr::ProcSpawn { dst, cmd, args, env, region } => match env {
                Some(e) => write!(f, "{} = PROC_SPAWN({}, {}, {}) [{}]", dst, cmd, args, e, region),
                None => write!(f, "{} = PROC_SPAWN({}, {}) [{}]", dst, cmd, args, region),
            },
            IrInstr::ChildProcOp { dst, proc, op, arg, region, .. } => match arg {
                Some(a) => write!(f, "{} = CHILD_{}({}, {}) [{}]", dst, op, proc, a, region),
                None => write!(f, "{} = CHILD_{}({}) [{}]", dst, op, proc, region),
            },
            IrInstr::HttpClientRequest {
                dst,
                method,
                url,
                return_response,
                region,
                ..
            } => {
                let kind = if *return_response {
                    "HTTP_REQUEST"
                } else {
                    "HTTP_TEXT"
                };
                write!(f, "{} = {}({}, {}) [{}]", dst, kind, method, url, region)
            }
            IrInstr::BytesOp {
                dst,
                op,
                args,
                out_ty,
                region,
            } => {
                let a: Vec<String> = args.iter().map(|r| r.to_string()).collect();
                write!(
                    f,
                    "{} = BYTES_{}({}) -> {} [{}]",
                    dst,
                    op,
                    a.join(", "),
                    out_ty,
                    region
                )
            }
            IrInstr::BytesSet { var, path, idx, val } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                write!(f, "BYTES_SET {}{}[{}] = {}", var, p.join(""), idx, val)
            }
            IrInstr::BytesMutOp { var, path, op, arg } => {
                let p: Vec<String> = path
                    .iter()
                    .map(|s| match s {
                        IrLValueStep::Field { field, .. } => format!(".{}", field),
                        IrLValueStep::Index { idx: ir, .. } => format!("[{}]", ir),
                        IrLValueStep::MapIndex { key: kr, .. } => format!("[{}]", kr),
                    })
                    .collect();
                match arg {
                    Some(a) => write!(f, "BYTES_{}({}{}, {})", op, var, p.join(""), a),
                    None => write!(f, "BYTES_{}({}{})", op, var, p.join("")),
                }
            }
            IrInstr::Print { src, ty } => write!(f, "PRINT {} : {}", src, ty),
            IrInstr::LoopStart { id, .. } => write!(f, "LOOP_START #{}", id),
            IrInstr::LoopEnd { id } => write!(f, "LOOP_END #{}", id),
            IrInstr::Label(l) => write!(f, "{}:", l),
            IrInstr::Jump(l) => write!(f, "JMP {}", l),
            IrInstr::JumpIfFalse { cond, target } => write!(f, "JZ {}, {}", cond, target),
            IrInstr::Return(Some((r, t))) => write!(f, "RET {} : {}", r, t),
            IrInstr::Return(None) => write!(f, "RET void"),
            IrInstr::PushDefer(l) => write!(f, "PUSH_DEFER {}", l),
            IrInstr::PopDefer => write!(f, "POP_DEFER"),
            IrInstr::HandlerEnd => write!(f, "HANDLER_END"),
        }
    }
}
