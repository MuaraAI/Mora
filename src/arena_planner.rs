// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

use std::collections::{HashMap, HashSet};

use crate::ir::{ArenaRegion, IrFn, IrInstr, IrProgram, IrType, LabelId, Reg, VarId};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArenaPlanStats {
    pub frame_allocs: usize,
    pub caller_allocs: usize,
    pub promoted_returns: usize,
    pub loop_arena_resets: usize,
}

pub fn plan_arenas(program: &mut IrProgram) -> ArenaPlanStats {
    let mut stats = ArenaPlanStats::default();
    for func in &mut program.functions {
        plan_fn_arenas(func, &mut stats);
    }
    stats
}

fn instr_allocates_frame(instr: &IrInstr) -> bool {
    match instr {
        IrInstr::TensorZeros { region, .. }
        | IrInstr::TensorOnes { region, .. }
        | IrInstr::TensorRand { region, .. }
        | IrInstr::TensorRelu { region, .. }
        | IrInstr::TensorTranspose { region, .. }
        | IrInstr::TensorReshape { region, .. }
        | IrInstr::TensorPermute { region, .. }
        | IrInstr::TensorConcat { region, .. }
        | IrInstr::TensorSplit { region, .. }
        | IrInstr::TensorExp { region, .. }
        | IrInstr::TensorLog { region, .. }
        | IrInstr::TensorSigmoid { region, .. }
        | IrInstr::TensorTanh { region, .. }
        | IrInstr::TensorSoftmax { region, .. }
        | IrInstr::TensorSilu { region, .. }
        | IrInstr::GpuMatmulFused { region, .. }
        | IrInstr::TensorRmsNorm { region, .. }
        | IrInstr::TensorEmbed { region, .. }
        | IrInstr::TensorRope { region, .. }
        | IrInstr::TensorCacheWrite { region, .. }
        | IrInstr::TensorKvAttention { region, .. }
        | IrInstr::TensorCausalAttention { region, .. }
        | IrInstr::EnvGet { region, .. }
        | IrInstr::EnvGetOr { region, .. }
        | IrInstr::GgufMeta { region, .. }
        | IrInstr::GgufLoad { region, .. }
        | IrInstr::TensorConst { region, .. }
        | IrInstr::AutogradTrack { region, .. }
        | IrInstr::AutogradDetach { region, .. }
        | IrInstr::AutogradGrad { region, .. }
        | IrInstr::ToStr { region, .. }
        | IrInstr::IoReadLine { region, .. }
        | IrInstr::ProcRun { region, .. } => *region == ArenaRegion::Frame,
        IrInstr::Unary { ty, region, .. } => {
            *region == ArenaRegion::Frame && matches!(ty, IrType::Tensor { .. })
        }
        IrInstr::UnixOp { region, .. } | IrInstr::HttpClientRequest { region, .. } => {
            *region == ArenaRegion::Frame
        }
        IrInstr::Binary { out_ty, region, .. } => {
            *region == ArenaRegion::Frame && matches!(out_ty, IrType::Tensor { .. } | IrType::Str)
        }
        IrInstr::StrOp { out_ty, region, .. }
        | IrInstr::FsOp { out_ty, region, .. }
        | IrInstr::BytesOp { out_ty, region, .. } => {
            *region == ArenaRegion::Frame && matches!(out_ty, IrType::Str)
        }
        IrInstr::Call { ret_ty, region, .. } | IrInstr::CallMutSelf { ret_ty, region, .. } => {
            *region == ArenaRegion::Frame && matches!(ret_ty, IrType::Tensor { .. } | IrType::Str)
        }
        _ => false,
    }
}

fn var_needs_arena(ty: &IrType) -> bool {
    matches!(
        ty,
        IrType::Tensor { .. }
            | IrType::Str
            | IrType::Bytes
            | IrType::List(_)
            | IrType::Map(_, _)
            | IrType::Schema(_)
            | IrType::ProcResult
            | IrType::Option(_)
            | IrType::Result(_, _)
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
    )
}

fn plan_fn_arenas(func: &mut IrFn, stats: &mut ArenaPlanStats) {
    let has_frame_allocs = func.instrs.iter().any(instr_allocates_frame);
    if !has_frame_allocs {
        return;
    }

    // Analyze loops (`LoopStart .. LoopEnd`) for O(1) per-iteration arena reset.
    let mut loop_pairs = Vec::new();
    let mut stack = Vec::new();
    for (idx, instr) in func.instrs.iter().enumerate() {
        match instr {
            IrInstr::LoopStart {
                id,
                header,
                cont,
                exit,
            } => {
                stack.push((idx, *id, *header, *cont, *exit));
            }
            IrInstr::LoopEnd { id } => {
                if let Some((start_idx, sid, header, cont, exit)) = stack.pop() {
                    if sid == *id {
                        loop_pairs.push((start_idx, idx, sid, header, cont, exit));
                    }
                }
            }
            _ => {}
        }
    }

    let mut safe_loops: Vec<(usize, usize, usize, LabelId, LabelId, LabelId)> = Vec::new();
    for (start_idx, end_idx, lid, header, cont, exit) in loop_pairs {
        let loop_has_alloc = func.instrs[start_idx..=end_idx]
            .iter()
            .any(instr_allocates_frame);
        if !loop_has_alloc {
            continue;
        }

        // Collect Vars of arena-backed types stored inside the loop
        let mut stored_arena_vars: HashSet<VarId> = HashSet::new();
        for instr in &func.instrs[start_idx..=end_idx] {
            match instr {
                IrInstr::StoreVar { var, ty, .. } if var_needs_arena(ty) => {
                    stored_arena_vars.insert(*var);
                }
                IrInstr::FieldSet { var, ty, .. } if var_needs_arena(ty) => {
                    stored_arena_vars.insert(*var);
                }
                IrInstr::ListSet { var, .. }
                | IrInstr::ListPush { var, .. }
                | IrInstr::MapSet { var, .. }
                | IrInstr::MapRemove { var, .. }
                | IrInstr::BytesSet { var, .. }
                | IrInstr::BytesMutOp { var, .. }
                | IrInstr::CallMutSelf {
                    target_var: var, ..
                } => {
                    stored_arena_vars.insert(*var);
                }
                _ => {}
            }
        }

        // Check if any stored_arena_var is a function param or referenced outside [start_idx..=end_idx]
        let mut escapes_loop = func
            .params
            .iter()
            .any(|(pid, _)| stored_arena_vars.contains(pid));
        for (idx, instr) in func.instrs.iter().enumerate() {
            if escapes_loop {
                break;
            }
            if idx >= start_idx && idx <= end_idx {
                continue;
            }
            match instr {
                IrInstr::LoadVar { var, .. }
                | IrInstr::StoreVar { var, .. }
                | IrInstr::FieldSet { var, .. }
                | IrInstr::ListSet { var, .. }
                | IrInstr::ListPush { var, .. }
                | IrInstr::MapSet { var, .. }
                | IrInstr::MapRemove { var, .. }
                | IrInstr::BytesSet { var, .. }
                | IrInstr::BytesMutOp { var, .. }
                | IrInstr::CallMutSelf {
                    target_var: var, ..
                } if stored_arena_vars.contains(var) => {
                    escapes_loop = true;
                    break;
                }
                _ => {}
            }
        }

        if !escapes_loop {
            safe_loops.push((start_idx, end_idx, lid, header, cont, exit));
        }
    }

    if !safe_loops.is_empty() {
        // Loop marks start at 1 because 0 is reserved for the function frame.
        let mut header_to_mark: HashMap<LabelId, usize> = HashMap::new();
        let mut cont_to_mark: HashMap<LabelId, usize> = HashMap::new();
        let mut exit_to_mark: HashMap<LabelId, usize> = HashMap::new();

        for (offset, (_s, _e, _lid, header, cont, exit)) in safe_loops.iter().enumerate() {
            let mark_id = offset + 1;
            header_to_mark.insert(*header, mark_id);
            cont_to_mark.insert(*cont, mark_id);
            exit_to_mark.insert(*exit, mark_id);
        }

        let mut out = Vec::with_capacity(func.instrs.len() + safe_loops.len() * 4);
        let mut out_spans = Vec::with_capacity(out.capacity());
        let mut active_marks: Vec<(LabelId, LabelId, LabelId, usize)> = Vec::new(); // (header, cont, exit, mark_id)

        for (index, instr) in func.instrs.iter().enumerate() {
            match instr {
                IrInstr::Label(lbl) => {
                    out.push(instr.clone());
                    if let Some(&mark_id) = header_to_mark.get(lbl) {
                        out.push(IrInstr::ArenaMark {
                            id: mark_id,
                            region: ArenaRegion::Frame,
                        });
                        stats.loop_arena_resets += 1;
                    }
                    if let Some(&mark_id) = exit_to_mark.get(lbl) {
                        out.push(IrInstr::ArenaReset {
                            id: mark_id,
                            region: ArenaRegion::Frame,
                        });
                    }
                }
                IrInstr::LoopStart {
                    cont, exit, header, ..
                } => {
                    out.push(instr.clone());
                    if let Some(&mark_id) = header_to_mark.get(header) {
                        active_marks.push((*header, *cont, *exit, mark_id));
                    }
                }
                IrInstr::LoopEnd { .. } => {
                    let _ = active_marks.pop();
                    out.push(instr.clone());
                }
                IrInstr::Jump(target) => {
                    // Reset any active loop mark whose header, cont, or exit is the jump target
                    for &(h, c, e, mark_id) in active_marks.iter().rev() {
                        if *target == h || *target == c || *target == e {
                            out.push(IrInstr::ArenaReset {
                                id: mark_id,
                                region: ArenaRegion::Frame,
                            });
                            break;
                        }
                    }
                    out.push(instr.clone());
                }
                _ => out.push(instr.clone()),
            }
            out_spans.resize(out.len(), func.instr_spans.get(index).copied().flatten());
        }
        func.instrs = out;
        func.instr_spans = out_spans;
    }

    // Wrap function body in frame ArenaMark(0) and promote escaped returns before reset.
    let mut final_instrs = Vec::with_capacity(func.instrs.len() + 8);
    let mut final_spans = vec![None];
    final_instrs.push(IrInstr::ArenaMark {
        id: 0,
        region: ArenaRegion::Frame,
    });

    for (index, instr) in func.instrs.iter().enumerate() {
        match instr {
            IrInstr::Return(Some((ret_reg, IrType::Tensor { rank }))) => {
                let promoted = Reg(func.num_regs);
                func.num_regs += 1;
                final_instrs.push(IrInstr::PromoteTensor {
                    dst: promoted,
                    src: *ret_reg,
                });
                final_instrs.push(IrInstr::ArenaReset {
                    id: 0,
                    region: ArenaRegion::Frame,
                });
                final_instrs.push(IrInstr::Return(Some((
                    promoted,
                    IrType::Tensor { rank: *rank },
                ))));
                stats.promoted_returns += 1;
                stats.caller_allocs += 1;
            }
            IrInstr::Return(Some((ret_reg, IrType::Str))) => {
                let promoted = Reg(func.num_regs);
                func.num_regs += 1;
                final_instrs.push(IrInstr::PromoteStr {
                    dst: promoted,
                    src: *ret_reg,
                });
                final_instrs.push(IrInstr::ArenaReset {
                    id: 0,
                    region: ArenaRegion::Frame,
                });
                final_instrs.push(IrInstr::Return(Some((promoted, IrType::Str))));
                stats.promoted_returns += 1;
                stats.caller_allocs += 1;
            }
            IrInstr::Return(other) => {
                final_instrs.push(IrInstr::ArenaReset {
                    id: 0,
                    region: ArenaRegion::Frame,
                });
                final_instrs.push(IrInstr::Return(other.clone()));
            }
            other => {
                if instr_allocates_frame(other) {
                    stats.frame_allocs += 1;
                }
                final_instrs.push(other.clone());
            }
        }
        final_spans.resize(
            final_instrs.len(),
            func.instr_spans.get(index).copied().flatten(),
        );
    }

    // Ensure ArenaReset(0) at implicit end of void functions
    if !matches!(final_instrs.last(), Some(IrInstr::Return(_))) {
        final_instrs.push(IrInstr::ArenaReset {
            id: 0,
            region: ArenaRegion::Frame,
        });
    }

    func.instrs = final_instrs;
    final_spans.resize(func.instrs.len(), None);
    func.instr_spans = final_spans;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_source;
    use crate::ir::lower_program;
    use crate::span::SourceFile;

    #[test]
    fn arena_planner_marks_promotes_and_resets_loop_and_frame() {
        let code = r#"
fn step_fn(x: f32[4, 16], w: f32[16, 8], b: f32[8]) -> f32[4, 8] {
    let h = x @ w + b
    return relu(h)
}

fn main() {
    let x = zeros(4, 16)
    let w = rand(16, 8)
    let b = zeros(8)
    var acc = 0.0
    for step in 0..10 {
        let out = step_fn(x, w, b)
        acc = acc + sum(out)
    }
    print(acc)
}
"#;
        let src = SourceFile::new("arena_test.mr", code);
        let checked = check_source("arena_test.mr", code).unwrap();
        let mut ir = lower_program(&src, &checked).unwrap();
        let stats = plan_arenas(&mut ir);

        assert!(stats.frame_allocs > 0);
        assert_eq!(stats.promoted_returns, 1);
        assert_eq!(stats.loop_arena_resets, 1);

        let rendered = format!("{}", ir);
        assert!(rendered.contains("ARENA_MARK #0 [frame]"));
        assert!(rendered.contains("ARENA_MARK #1 [frame]"));
        assert!(rendered.contains("PROMOTE_TO_CALLER"));
        assert!(rendered.contains("ARENA_RESET #1 [frame]"));
        assert!(rendered.contains("ARENA_RESET #0 [frame]"));
    }
}
