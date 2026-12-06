// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
//
// Zero-GCC / Zero-LLVM Direct x86-64 Windows PE64 Machine-Code Backend.
// Emits standalone ~3-4 KiB native x86-64 .exe binaries directly from Mora IR
// in memory with ZERO external compiler, linker, or runtime dependencies.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::ast::{BinaryOp, UnaryOp};
use crate::fast_hash::{fast_map, FastMap};
use crate::ir::{IrFn, IrInstr, IrLValueStep, IrProgram, IrType, LabelId, Reg, VarId};

const IMAGE_BASE: u64 = 0x0000_0001_4000_0000;
const SECTION_ALIGN: u32 = 0x1000;
const FILE_ALIGN: u32 = 0x200;
const TEXT_RVA: u32 = 0x1000;

// IAT slot indices in kernel32.dll import table
const IAT_EXIT_PROCESS: usize = 0;
const IAT_GET_STD_HANDLE: usize = 1;
const IAT_WRITE_FILE: usize = 2;
const IAT_GET_PROCESS_HEAP: usize = 3;
const IAT_HEAP_ALLOC: usize = 4;

fn align_up(v: u32, a: u32) -> u32 {
    (v + a - 1) & !(a - 1)
}

#[derive(Clone, Copy)]
enum FixupKind {
    /// Call/jump to another offset inside `.text` (relative to next RIP)
    TextTarget(usize),
    /// RIP-relative call to IAT slot `i`: `call qword ptr [rip + disp32]`
    IatSlot(usize),
    /// RIP-relative LEA to `.rdata` byte offset: `lea rax, [rip + disp32]`
    RdataOff(usize),
}

struct X64Asm {
    code: Vec<u8>,
    fixups: Vec<(usize, FixupKind)>, // (offset of disp32 inside `code`, kind)
}

impl X64Asm {
    fn new() -> Self {
        Self {
            code: Vec::with_capacity(4096),
            fixups: Vec::with_capacity(128),
        }
    }

    #[inline(always)]
    fn pos(&self) -> usize {
        self.code.len()
    }

    #[inline(always)]
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    #[inline(always)]
    fn emit_u32(&mut self, v: u32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    #[inline(always)]
    fn emit_i32(&mut self, v: i32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    #[inline(always)]
    fn emit_u64(&mut self, v: u64) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    // --- Core x86-64 instructions ---
    fn push_rbp(&mut self) {
        self.emit(&[0x55]);
    }
    fn pop_rbp(&mut self) {
        self.emit(&[0x5D]);
    }
    fn mov_rbp_rsp(&mut self) {
        self.emit(&[0x48, 0x89, 0xE5]);
    }
    fn mov_rsp_rbp(&mut self) {
        self.emit(&[0x48, 0x89, 0xEC]);
    }
    fn ret(&mut self) {
        self.emit(&[0xC3]);
    }
    fn sub_rsp_imm32(&mut self, n: u32) {
        self.emit(&[0x48, 0x81, 0xEC]);
        self.emit_u32(n);
    }

    /// `mov rax, imm64`
    fn mov_rax_imm64(&mut self, val: i64) {
        if val == 0 {
            self.emit(&[0x31, 0xC0]); // xor eax, eax
        } else if (i32::MIN as i64..=i32::MAX as i64).contains(&val) {
            self.emit(&[0x48, 0xC7, 0xC0]); // mov rax, sign-extended imm32
            self.emit_i32(val as i32);
        } else {
            self.emit(&[0x48, 0xB8]);
            self.emit_u64(val as u64);
        }
    }

    /// `mov rcx, imm64`
    fn mov_rcx_imm64(&mut self, val: i64) {
        if val == 0 {
            self.emit(&[0x31, 0xC9]);
        } else if (i32::MIN as i64..=i32::MAX as i64).contains(&val) {
            self.emit(&[0x48, 0xC7, 0xC1]);
            self.emit_i32(val as i32);
        } else {
            self.emit(&[0x48, 0xB9]);
            self.emit_u64(val as u64);
        }
    }

    /// `mov rdx, imm64`
    fn mov_rdx_imm64(&mut self, val: i64) {
        if val == 0 {
            self.emit(&[0x31, 0xD2]);
        } else if (i32::MIN as i64..=i32::MAX as i64).contains(&val) {
            self.emit(&[0x48, 0xC7, 0xC2]);
            self.emit_i32(val as i32);
        } else {
            self.emit(&[0x48, 0xBA]);
            self.emit_u64(val as u64);
        }
    }

    /// `mov rax, [rbp + disp32]`
    fn load_rax_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x8B, 0x85]);
        self.emit_i32(disp);
    }

    /// `mov rcx, [rbp + disp32]`
    fn load_rcx_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x8B, 0x8D]);
        self.emit_i32(disp);
    }

    /// `mov rdx, [rbp + disp32]`
    fn load_rdx_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x8B, 0x95]);
        self.emit_i32(disp);
    }

    /// `mov r8, [rbp + disp32]`
    fn load_r8_rbp(&mut self, disp: i32) {
        self.emit(&[0x4C, 0x8B, 0x85]);
        self.emit_i32(disp);
    }

    /// `mov r9, [rbp + disp32]`
    fn load_r9_rbp(&mut self, disp: i32) {
        self.emit(&[0x4C, 0x8B, 0x8D]);
        self.emit_i32(disp);
    }

    /// `lea rcx, [rbp + disp32]`
    fn lea_rcx_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x8D, 0x8D]);
        self.emit_i32(disp);
    }

    /// `mov [rbp + disp32], rax`
    fn store_rax_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x89, 0x85]);
        self.emit_i32(disp);
    }

    /// `mov [rbp + disp32], rcx`
    fn store_rcx_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x89, 0x8D]);
        self.emit_i32(disp);
    }

    /// `mov [rbp + disp32], rdx`
    fn store_rdx_rbp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x89, 0x95]);
        self.emit_i32(disp);
    }

    /// `mov [rbp + disp32], r8`
    fn store_r8_rbp(&mut self, disp: i32) {
        self.emit(&[0x4C, 0x89, 0x85]);
        self.emit_i32(disp);
    }

    /// `mov [rbp + disp32], r9`
    fn store_r9_rbp(&mut self, disp: i32) {
        self.emit(&[0x4C, 0x89, 0x8D]);
        self.emit_i32(disp);
    }

    /// `mov [rsp + disp32], rax`
    fn store_rax_rsp(&mut self, disp: i32) {
        self.emit(&[0x48, 0x89, 0x84, 0x24]);
        self.emit_i32(disp);
    }

    /// `mov rax, [rax + disp32]`
    fn load_rax_from_rax_off(&mut self, disp: i32) {
        self.emit(&[0x48, 0x8B, 0x80]);
        self.emit_i32(disp);
    }

    /// `mov [rax + disp32], rcx`
    fn store_rcx_to_rax_off(&mut self, disp: i32) {
        self.emit(&[0x48, 0x89, 0x88]);
        self.emit_i32(disp);
    }

    /// `call qword ptr [rip + iat_slot]`
    fn call_iat(&mut self, slot: usize) {
        self.emit(&[0xFF, 0x15]);
        let fix = self.pos();
        self.emit_i32(0);
        self.fixups.push((fix, FixupKind::IatSlot(slot)));
    }

    /// `lea rax, [rip + rdata_off]`
    fn lea_rax_rdata(&mut self, rdata_off: usize) {
        self.emit(&[0x48, 0x8D, 0x05]);
        let fix = self.pos();
        self.emit_i32(0);
        self.fixups.push((fix, FixupKind::RdataOff(rdata_off)));
    }

    /// `lea rcx, [rip + rdata_off]`
    fn lea_rcx_rdata(&mut self, rdata_off: usize) {
        self.emit(&[0x48, 0x8D, 0x0D]);
        let fix = self.pos();
        self.emit_i32(0);
        self.fixups.push((fix, FixupKind::RdataOff(rdata_off)));
    }

    /// Emit `call rel32`, returning the fixup position to patch once target is known.
    fn call_rel32_placeholder(&mut self) -> usize {
        self.emit(&[0xE8]);
        let fix = self.pos();
        self.emit_i32(0);
        fix
    }

    fn call_text(&mut self, target_off: usize) {
        let fix = self.call_rel32_placeholder();
        self.fixups.push((fix, FixupKind::TextTarget(target_off)));
    }

    /// Emit `jmp rel32`, returning fixup offset.
    fn jmp_rel32_placeholder(&mut self) -> usize {
        self.emit(&[0xE9]);
        let fix = self.pos();
        self.emit_i32(0);
        fix
    }

    /// Emit `je rel32` (jump if zero / false), returning fixup offset.
    fn jz_rel32_placeholder(&mut self) -> usize {
        self.emit(&[0x0F, 0x84]);
        let fix = self.pos();
        self.emit_i32(0);
        fix
    }

    fn patch_rel32(&mut self, fix_pos: usize, target_pos: usize) {
        let next_rip = (fix_pos + 4) as i64;
        let disp = (target_pos as i64) - next_rip;
        let bytes = (disp as i32).to_le_bytes();
        self.code[fix_pos..fix_pos + 4].copy_from_slice(&bytes);
    }
}

struct SchemaLayout {
    field_offsets: FastMap<String, i32>,
    size_bytes: u32,
}

/// Check if an `IrProgram` (reachable from `main`) is supported by the direct x86-64 PE64 backend.
pub fn can_compile_x64(program: &IrProgram) -> Result<(), String> {
    let reachable = collect_reachable_fns(program)?;
    let fn_map: HashMap<&str, &IrFn> = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    for name in &reachable {
        let f = fn_map
            .get(name.as_str())
            .ok_or_else(|| format!("missing function '{}'", name))?;
        for (_, ty) in &f.params {
            check_ty_supported(ty)?;
        }
        check_ty_supported(&f.ret_ty)?;
        for v in &f.locals {
            check_ty_supported(&v.ty)?;
        }
        for instr in &f.instrs {
            check_instr_supported(instr)?;
        }
    }
    Ok(())
}

fn check_ty_supported(ty: &IrType) -> Result<(), String> {
    match ty {
        IrType::I64 | IrType::F32 | IrType::Bool | IrType::Str | IrType::Void | IrType::Ptr
        | IrType::Schema(_) => Ok(()),
        other => Err(format!("x64 backend does not yet support type '{}'", other)),
    }
}

fn check_instr_supported(instr: &IrInstr) -> Result<(), String> {
    match instr {
        IrInstr::ArenaMark { .. }
        | IrInstr::ArenaReset { .. }
        | IrInstr::PromoteStr { .. }
        | IrInstr::ConstInt { .. }
        | IrInstr::ConstFloat { .. }
        | IrInstr::ConstBool { .. }
        | IrInstr::ConstStr { .. }
        | IrInstr::LoadVar { .. }
        | IrInstr::StoreVar { .. }
        | IrInstr::StructInit { .. }
        | IrInstr::FieldGet { .. }
        | IrInstr::Call { .. }
        | IrInstr::CallMutSelf { .. }
        | IrInstr::Label(_)
        | IrInstr::Jump(_)
        | IrInstr::JumpIfFalse { .. }
        | IrInstr::LoopStart { .. }
        | IrInstr::LoopEnd { .. }
        | IrInstr::Return(_)
        | IrInstr::OsExit { .. } => Ok(()),
        IrInstr::Unary { ty, .. } => match ty {
            IrType::I64 | IrType::F32 | IrType::Bool => Ok(()),
            _ => Err(format!("x64 backend unary unsupported for {}", ty)),
        },
        IrInstr::Binary {
            lhs_ty,
            rhs_ty,
            out_ty,
            ..
        } => {
            if matches!(lhs_ty, IrType::I64 | IrType::F32 | IrType::Bool)
                && matches!(rhs_ty, IrType::I64 | IrType::F32 | IrType::Bool)
                && matches!(out_ty, IrType::I64 | IrType::F32 | IrType::Bool)
            {
                Ok(())
            } else {
                Err(format!(
                    "x64 backend binary unsupported for {} op {} -> {}",
                    lhs_ty, rhs_ty, out_ty
                ))
            }
        }
        IrInstr::CastInt { src_ty, .. } => match src_ty {
            IrType::I64 | IrType::F32 | IrType::Bool => Ok(()),
            _ => Err(format!("x64 backend CastInt unsupported for {}", src_ty)),
        },
        IrInstr::CastFloat { src_ty, .. } => match src_ty {
            IrType::I64 | IrType::F32 | IrType::Bool => Ok(()),
            _ => Err(format!("x64 backend CastFloat unsupported for {}", src_ty)),
        },
        IrInstr::FieldSet { path, .. } => {
            if path.iter().all(|s| matches!(s, IrLValueStep::Field { .. })) {
                Ok(())
            } else {
                Err("x64 backend FieldSet supports struct field paths only".to_string())
            }
        }
        IrInstr::Print { ty, .. } => match ty {
            IrType::I64 | IrType::Bool | IrType::Str => Ok(()),
            _ => Err(format!("x64 backend print unsupported for {}", ty)),
        },
        other => Err(format!(
            "x64 backend does not yet support IR instruction {:?}",
            std::mem::discriminant(other)
        )),
    }
}

fn collect_reachable_fns(program: &IrProgram) -> Result<Vec<String>, String> {
    let fn_map: HashMap<&str, &IrFn> = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    if !fn_map.contains_key("main") {
        return Err("fungsi 'main()' wajib ada untuk backend x64".to_string());
    }
    let mut visited = HashSet::new();
    let mut queue = vec!["main".to_string()];
    let mut ordered = Vec::new();
    while let Some(name) = queue.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some(f) = fn_map.get(name.as_str()) {
            ordered.push(name);
            for instr in &f.instrs {
                match instr {
                    IrInstr::Call { func, .. } | IrInstr::CallMutSelf { func, .. } => {
                        if fn_map.contains_key(func.as_str()) && !visited.contains(func) {
                            queue.push(func.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(ordered)
}

/// Compile `IrProgram` directly into a standalone Windows x64 PE64 executable byte vector
/// with ZERO external compiler, linker, or runtime dependencies.
pub fn emit_pe64_exe(program: &IrProgram) -> Result<Vec<u8>, String> {
    can_compile_x64(program)?;
    let reachable_names = collect_reachable_fns(program)?;
    let fn_map: HashMap<&str, &IrFn> = program
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();

    // Build flat 8-byte-per-field schema layouts
    let mut schemas: FastMap<String, SchemaLayout> = fast_map();
    for s in &program.schemas {
        let mut field_offsets = fast_map();
        for (idx, (fname, _)) in s.fields.iter().enumerate() {
            field_offsets.insert(fname.clone(), (idx * 8) as i32);
        }
        let size_bytes = ((s.fields.len().max(1)) * 8) as u32;
        schemas.insert(
            s.name.clone(),
            SchemaLayout {
                field_offsets,
                size_bytes,
            },
        );
    }

    let mut asm = X64Asm::new();
    let mut rdata: Vec<u8> = Vec::with_capacity(256);
    let mut str_pool: FastMap<String, usize> = fast_map();
    let intern_str = |s: &str, rdata: &mut Vec<u8>, pool: &mut FastMap<String, usize>| -> usize {
        if let Some(&off) = pool.get(s) {
            return off;
        }
        let off = rdata.len();
        rdata.extend_from_slice(s.as_bytes());
        rdata.push(0);
        pool.insert(s.to_string(), off);
        off
    };

    let true_str_off = intern_str("true\n", &mut rdata, &mut str_pool);
    let false_str_off = intern_str("false\n", &mut rdata, &mut str_pool);

    // =========================================================================
    // 1. Entry point `_start` at .text offset 0
    // =========================================================================
    // On Win64 entry, RSP is 16n+8. `sub rsp, 0x28` makes RSP 16-byte aligned + 32B shadow space.
    asm.sub_rsp_imm32(0x28);
    // Initialize global flat bump arena (256 KiB) in callee-saved R15
    asm.call_iat(IAT_GET_PROCESS_HEAP);
    asm.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax
    asm.emit(&[0x31, 0xD2]); // xor edx, edx (dwFlags = 0)
    asm.emit(&[0x41, 0xB8]); // mov r8d, 0x40000 (256 KiB)
    asm.emit_u32(0x40000);
    asm.call_iat(IAT_HEAP_ALLOC);
    asm.emit(&[0x49, 0x89, 0xC7]); // mov r15, rax
    let main_call_fix = asm.call_rel32_placeholder();
    asm.emit(&[0x31, 0xC9]); // xor ecx, ecx (exit code 0)
    asm.call_iat(IAT_EXIT_PROCESS);
    asm.emit(&[0xCC]); // int3

    // =========================================================================
    // 2. Runtime helper `_rt_write_stdout(rcx = buf, edx = len)`
    // =========================================================================
    let rt_write_stdout = asm.pos();
    // Save rcx (buf) and rdx (len) across GetStdHandle(-11)
    asm.push_rbp();
    asm.mov_rbp_rsp();
    asm.sub_rsp_imm32(0x40); // 32B shadow + 8B 5th arg + 8B written + 16B saved args
    asm.store_rcx_rbp(-8);
    asm.store_rdx_rbp(-16);
    asm.mov_rcx_imm64(-11); // STD_OUTPUT_HANDLE = (DWORD)-11
    asm.call_iat(IAT_GET_STD_HANDLE);
    asm.emit(&[0x48, 0x89, 0xC1]); // mov rcx, rax (hFile)
    asm.load_rdx_rbp(-8); // rdx = lpBuffer
    asm.load_r8_rbp(-16); // r8 = nNumberOfBytesToWrite
    asm.emit(&[0x4C, 0x8D, 0x4D, 0xE8]); // lea r9, [rbp - 24] (&written)
    asm.emit(&[0x48, 0xC7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00]); // mov qword [rsp+0x20], 0 (lpOverlapped)
    asm.call_iat(IAT_WRITE_FILE);
    asm.mov_rsp_rbp();
    asm.pop_rbp();
    asm.ret();

    // =========================================================================
    // 3. Runtime helper `_rt_print_cstr(rcx = nul_terminated_str)`
    // =========================================================================
    let rt_print_cstr = asm.pos();
    asm.push_rbp();
    asm.mov_rbp_rsp();
    asm.sub_rsp_imm32(0x30);
    // Compute strlen(rcx) in rdx
    asm.emit(&[0x31, 0xD2]); // xor edx, edx
    let strlen_loop = asm.pos();
    asm.emit(&[0x80, 0x3C, 0x11, 0x00]); // cmp byte ptr [rcx + rdx], 0
    let strlen_done_jz = asm.jz_rel32_placeholder();
    asm.emit(&[0x48, 0xFF, 0xC2]); // inc rdx
    let strlen_back = asm.jmp_rel32_placeholder();
    asm.patch_rel32(strlen_back, strlen_loop);
    let strlen_done = asm.pos();
    asm.patch_rel32(strlen_done_jz, strlen_done);
    asm.call_text(rt_write_stdout);
    // Write trailing '\n'
    asm.emit(&[0xC6, 0x45, 0xF8, 0x0A]); // mov byte ptr [rbp - 8], '\n'
    asm.emit(&[0x48, 0x8D, 0x4D, 0xF8]); // lea rcx, [rbp - 8]
    asm.mov_rdx_imm64(1);
    asm.call_text(rt_write_stdout);
    asm.mov_rsp_rbp();
    asm.pop_rbp();
    asm.ret();

    // =========================================================================
    // 4. Runtime helper `_rt_print_i64(rcx = value)`
    // =========================================================================
    let rt_print_i64 = asm.pos();
    asm.push_rbp();
    asm.mov_rbp_rsp();
    asm.sub_rsp_imm32(0x50); // buffer at [rbp - 32 .. rbp] + 32B shadow
    // r9 = write cursor starting at rbp - 1, store '\n'
    asm.emit(&[0x4C, 0x8D, 0x4D, 0xFF]); // lea r9, [rbp - 1]
    asm.emit(&[0x41, 0xC6, 0x01, 0x0A]); // mov byte ptr [r9], '\n'
    // Check sign: r10d = negative flag (0 or 1), rax = abs(rcx)
    asm.emit(&[0x48, 0x89, 0xC8]); // mov rax, rcx
    asm.emit(&[0x45, 0x31, 0xD2]); // xor r10d, r10d
    asm.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
    // jns non_neg
    asm.emit(&[0x79, 0x06]); // jns +6
    asm.emit(&[0x41, 0xB2, 0x01]); // mov r10b, 1 (3 bytes)
    asm.emit(&[0x48, 0xF7, 0xD8]); // neg rax (3 bytes)
    // r8 = 10
    asm.emit(&[0x41, 0xB8, 0x0A, 0x00, 0x00, 0x00]); // mov r8d, 10
    let div_loop = asm.pos();
    asm.emit(&[0x31, 0xD2]); // xor edx, edx
    asm.emit(&[0x49, 0xF7, 0xF0]); // div r8 (unsigned rdx:rax / 10 -> q=rax, r=rdx; works for i64::MIN too!)
    asm.emit(&[0x80, 0xC2, 0x30]); // add dl, '0'
    asm.emit(&[0x49, 0xFF, 0xC9]); // dec r9
    asm.emit(&[0x41, 0x88, 0x11]); // mov byte ptr [r9], dl
    asm.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
    // jnz div_loop
    asm.emit(&[0x0F, 0x85]);
    let div_back = asm.pos();
    asm.emit_i32(0);
    asm.patch_rel32(div_back, div_loop);
    // If negative (r10b != 0), prepend '-'
    asm.emit(&[0x45, 0x84, 0xD2]); // test r10b, r10b
    asm.emit(&[0x74, 0x07]); // jz +7
    asm.emit(&[0x49, 0xFF, 0xC9]); // dec r9 (3 bytes)
    asm.emit(&[0x41, 0xC6, 0x01, 0x2D]); // mov byte ptr [r9], '-' (4 bytes)
    // Call _rt_write_stdout(rcx = r9, rdx = rbp - r9)
    asm.emit(&[0x4C, 0x89, 0xC9]); // mov rcx, r9
    asm.emit(&[0x48, 0x89, 0xEA]); // mov rdx, rbp
    asm.emit(&[0x4C, 0x29, 0xCA]); // sub rdx, r9
    asm.call_text(rt_write_stdout);
    asm.mov_rsp_rbp();
    asm.pop_rbp();
    asm.ret();

    // =========================================================================
    // 5. Runtime helper `_rt_print_bool(rcx = 0 or 1)`
    // =========================================================================
    let rt_print_bool = asm.pos();
    asm.push_rbp();
    asm.mov_rbp_rsp();
    asm.sub_rsp_imm32(0x20);
    asm.emit(&[0x48, 0x85, 0xC9]); // test rcx, rcx
    let bool_false_jz = asm.jz_rel32_placeholder();
    asm.lea_rcx_rdata(true_str_off);
    asm.mov_rdx_imm64(5);
    let bool_jmp_call = asm.jmp_rel32_placeholder();
    let bool_false_pos = asm.pos();
    asm.patch_rel32(bool_false_jz, bool_false_pos);
    asm.lea_rcx_rdata(false_str_off);
    asm.mov_rdx_imm64(6);
    let bool_do_call = asm.pos();
    asm.patch_rel32(bool_jmp_call, bool_do_call);
    asm.call_text(rt_write_stdout);
    asm.mov_rsp_rbp();
    asm.pop_rbp();
    asm.ret();

    // =========================================================================
    // 6. Compile all reachable Mora IR functions directly to x86-64
    // =========================================================================
    let mut fn_offsets: FastMap<String, usize> = fast_map();
    let mut call_fixups: Vec<(usize, String)> = Vec::new();

    for fname in &reachable_names {
        let func = fn_map[fname.as_str()];
        let fstart = asm.pos();
        fn_offsets.insert(fname.clone(), fstart);

        emit_ir_fn(
            func,
            &schemas,
            &mut asm,
            &mut rdata,
            &mut str_pool,
            &mut call_fixups,
            rt_print_i64,
            rt_print_bool,
            rt_print_cstr,
        )?;
    }

    // Patch `_start -> main` and all inter-function calls
    let main_off = *fn_offsets
        .get("main")
        .ok_or_else(|| "missing compiled main".to_string())?;
    asm.patch_rel32(main_call_fix, main_off);
    for (fix_pos, target_name) in call_fixups {
        let target_off = *fn_offsets
            .get(&target_name)
            .ok_or_else(|| format!("unresolved x64 call target '{}'", target_name))?;
        asm.patch_rel32(fix_pos, target_off);
    }

    // =========================================================================
    // 7. Assemble PE64 sections (.text, .rdata, .idata) & resolve RIP fixups
    // =========================================================================
    if rdata.is_empty() {
        rdata.push(0);
    }
    let text_vsize = asm.code.len() as u32;
    let text_fsize = align_up(text_vsize.max(1), FILE_ALIGN);
    let rdata_rva = TEXT_RVA + align_up(text_vsize.max(1), SECTION_ALIGN);
    let rdata_vsize = rdata.len() as u32;
    let rdata_fsize = align_up(rdata_vsize.max(1), FILE_ALIGN);
    let idata_rva = rdata_rva + align_up(rdata_vsize.max(1), SECTION_ALIGN);

    let (idata, iat_rva, iat_size, iat_slot_rvas) = build_kernel32_idata(idata_rva);
    let idata_vsize = idata.len() as u32;
    let idata_fsize = align_up(idata_vsize.max(1), FILE_ALIGN);
    let size_of_image = idata_rva + align_up(idata_vsize.max(1), SECTION_ALIGN);

    // Resolve all RIP-relative fixups in `.text`
    for (fix_pos, kind) in &asm.fixups {
        let next_rip_rva = TEXT_RVA as i64 + (*fix_pos as i64) + 4;
        let target_rva: i64 = match *kind {
            FixupKind::TextTarget(off) => TEXT_RVA as i64 + off as i64,
            FixupKind::IatSlot(slot) => iat_slot_rvas[slot] as i64,
            FixupKind::RdataOff(off) => rdata_rva as i64 + off as i64,
        };
        let disp = (target_rva - next_rip_rva) as i32;
        asm.code[*fix_pos..*fix_pos + 4].copy_from_slice(&disp.to_le_bytes());
    }

    // Build final PE64 file bytes
    let headers_size = FILE_ALIGN; // 0x200 (512 B)
    let text_foff = headers_size;
    let rdata_foff = text_foff + text_fsize;
    let idata_foff = rdata_foff + rdata_fsize;
    let total_file_size = (idata_foff + idata_fsize) as usize;

    let mut pe = vec![0u8; total_file_size];

    // DOS Header
    pe[0] = b'M';
    pe[1] = b'Z';
    write_u32(&mut pe, 0x3C, 0x80); // e_lfanew = 0x80

    // PE Signature
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");

    // COFF File Header (0x84..0x98)
    let coff = 0x84usize;
    write_u16(&mut pe, coff, 0x8664); // IMAGE_FILE_MACHINE_AMD64
    write_u16(&mut pe, coff + 2, 3); // NumberOfSections = 3
    write_u16(&mut pe, coff + 16, 240); // SizeOfOptionalHeader
    write_u16(&mut pe, coff + 18, 0x0022); // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE

    // Optional Header PE32+ (0x98..0x188)
    let opt = coff + 20;
    write_u16(&mut pe, opt, 0x020B); // PE32+
    write_u32(&mut pe, opt + 4, text_fsize); // SizeOfCode
    write_u32(&mut pe, opt + 8, rdata_fsize + idata_fsize); // SizeOfInitializedData
    write_u32(&mut pe, opt + 16, TEXT_RVA); // AddressOfEntryPoint
    write_u32(&mut pe, opt + 20, TEXT_RVA); // BaseOfCode
    write_u64(&mut pe, opt + 24, IMAGE_BASE); // ImageBase
    write_u32(&mut pe, opt + 32, SECTION_ALIGN);
    write_u32(&mut pe, opt + 36, FILE_ALIGN);
    write_u16(&mut pe, opt + 40, 6); // MajorOSVersion
    write_u16(&mut pe, opt + 48, 6); // MajorSubsystemVersion
    write_u32(&mut pe, opt + 56, size_of_image); // SizeOfImage
    write_u32(&mut pe, opt + 60, headers_size); // SizeOfHeaders
    write_u16(&mut pe, opt + 68, 3); // IMAGE_SUBSYSTEM_WINDOWS_CUI
    write_u16(&mut pe, opt + 70, 0x8160); // HIGH_ENTROPY_VA | DYNAMIC_BASE | NX_COMPAT | TSA
    write_u64(&mut pe, opt + 72, 0x0010_0000); // SizeOfStackReserve (1 MiB)
    write_u64(&mut pe, opt + 80, 0x0000_4000); // SizeOfStackCommit
    write_u64(&mut pe, opt + 88, 0x0010_0000); // SizeOfHeapReserve (1 MiB)
    write_u64(&mut pe, opt + 96, 0x0000_4000); // SizeOfHeapCommit
    write_u32(&mut pe, opt + 108, 16); // NumberOfRvaAndSizes

    // DataDirectory[1]: Import Table
    let dd = opt + 112;
    write_u32(&mut pe, dd + 8, idata_rva);
    write_u32(&mut pe, dd + 12, idata_vsize);
    // DataDirectory[12]: IAT
    write_u32(&mut pe, dd + 12 * 8, iat_rva);
    write_u32(&mut pe, dd + 12 * 8 + 4, iat_size);

    // Section Headers (0x188..0x200 -> 3 * 40 = 120 bytes -> ends exactly at 0x200!)
    let sec0 = opt + 240;
    write_section_hdr(&mut pe, sec0, b".text\0\0\0", text_vsize, TEXT_RVA, text_fsize, text_foff, 0x6000_0020);
    write_section_hdr(&mut pe, sec0 + 40, b".rdata\0\0", rdata_vsize, rdata_rva, rdata_fsize, rdata_foff, 0x4000_0040);
    write_section_hdr(&mut pe, sec0 + 80, b".idata\0\0", idata_vsize, idata_rva, idata_fsize, idata_foff, 0xC000_0040);

    // Copy section payloads
    pe[text_foff as usize..text_foff as usize + asm.code.len()].copy_from_slice(&asm.code);
    pe[rdata_foff as usize..rdata_foff as usize + rdata.len()].copy_from_slice(&rdata);
    pe[idata_foff as usize..idata_foff as usize + idata.len()].copy_from_slice(&idata);

    Ok(pe)
}

pub fn compile_x64_pe_to_file(program: &IrProgram, output_path: &Path) -> Result<(), String> {
    let pe_bytes = emit_pe64_exe(program)?;
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("gagal membuat direktori '{}': {}", parent.display(), e))?;
        }
    }
    fs::write(output_path, &pe_bytes)
        .map_err(|e| format!("gagal menulis PE64 '{}': {}", output_path.display(), e))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_ir_fn(
    func: &IrFn,
    schemas: &FastMap<String, SchemaLayout>,
    asm: &mut X64Asm,
    rdata: &mut Vec<u8>,
    str_pool: &mut FastMap<String, usize>,
    call_fixups: &mut Vec<(usize, String)>,
    rt_print_i64: usize,
    rt_print_bool: usize,
    rt_print_cstr: usize,
) -> Result<(), String> {
    // Stack frame layout (all slots 8 bytes relative to RBP):
    //   [rbp - 8] .. [rbp - 8*num_vars]                 : local variables (indexed by VarId.0)
    //   [rbp - 8*(num_vars+1)] ..                       : virtual registers (indexed by Reg.0)
    //   [rbp - 8*(num_vars + num_regs + 1)]             : hidden mut_self caller ptr slot (if func.mut_self)
    let max_var = func
        .locals
        .iter()
        .map(|v| v.id.0 + 1)
        .chain(func.params.iter().map(|(v, _)| v.0 + 1))
        .max()
        .unwrap_or(0);
    let num_regs = func.num_regs;
    let extra_slot = if func.mut_self { 1 } else { 0 };
    let total_slots = max_var + num_regs + extra_slot;

    // Max outgoing stack args across all calls in this function
    let max_call_args = func
        .instrs
        .iter()
        .map(|ins| match ins {
            IrInstr::Call { args, .. } => args.len(),
            IrInstr::CallMutSelf { args, .. } => args.len() + 1,
            _ => 0,
        })
        .max()
        .unwrap_or(0);
    let out_arg_bytes = ((max_call_args.max(4) * 8) as u32).max(32);
    let frame_bytes = align_up((total_slots * 8) as u32 + out_arg_bytes + 16, 16);

    let var_disp = |v: VarId| -> i32 { -(((v.0 + 1) * 8) as i32) };
    let reg_disp = |r: Reg| -> i32 { -(((max_var + r.0 + 1) * 8) as i32) };
    let mut_self_ptr_disp: i32 = -(((max_var + num_regs + 1) * 8) as i32);

    let mut var_tys: FastMap<usize, IrType> = fast_map();
    for v in &func.locals {
        var_tys.insert(v.id.0, v.ty.clone());
    }
    for (v, ty) in &func.params {
        var_tys.insert(v.0, ty.clone());
    }

    // Prologue
    asm.push_rbp();
    asm.mov_rbp_rsp();
    asm.sub_rsp_imm32(frame_bytes);

    // Spill incoming Win64 ABI arguments into parameter VarId slots
    for (idx, (vid, _)) in func.params.iter().enumerate() {
        let dst = var_disp(*vid);
        if idx == 0 && func.mut_self {
            // Caller passed pointer to receiver's VarId slot in RCX: save ptr and deref into v0
            asm.store_rcx_rbp(mut_self_ptr_disp);
            asm.emit(&[0x48, 0x8B, 0x01]); // mov rax, [rcx]
            asm.store_rax_rbp(dst);
            continue;
        }
        match idx {
            0 => asm.store_rcx_rbp(dst),
            1 => asm.store_rdx_rbp(dst),
            2 => asm.store_r8_rbp(dst),
            3 => asm.store_r9_rbp(dst),
            n => {
                // Caller placed arg n at [caller_rsp + n*8] => [rbp + 16 + n*8]
                let caller_off = (16 + n * 8) as i32;
                asm.load_rax_rbp(caller_off);
                asm.store_rax_rbp(dst);
            }
        }
    }

    let mut label_positions: FastMap<usize, usize> = fast_map();
    let mut label_fixups: Vec<(usize, LabelId)> = Vec::new();
    let mut ret_fixups: Vec<usize> = Vec::new();

    for instr in &func.instrs {
        match instr {
            IrInstr::ArenaMark { .. }
            | IrInstr::ArenaReset { .. }
            | IrInstr::LoopStart { .. }
            | IrInstr::LoopEnd { .. } => {}
            IrInstr::PromoteStr { dst, src } => {
                asm.load_rax_rbp(reg_disp(*src));
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::ConstInt { dst, val } => {
                asm.mov_rax_imm64(*val);
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::ConstBool { dst, val } => {
                asm.mov_rax_imm64(if *val { 1 } else { 0 });
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::ConstFloat { dst, val } => {
                let bits = val.to_bits() as i64;
                asm.mov_rax_imm64(bits);
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::ConstStr { dst, val } => {
                let off = if let Some(&existing) = str_pool.get(val) {
                    existing
                } else {
                    let o = rdata.len();
                    rdata.extend_from_slice(val.as_bytes());
                    rdata.push(0);
                    str_pool.insert(val.clone(), o);
                    o
                };
                asm.lea_rax_rdata(off);
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::LoadVar { dst, var, .. } => {
                asm.load_rax_rbp(var_disp(*var));
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::StoreVar { var, src, .. } => {
                asm.load_rax_rbp(reg_disp(*src));
                asm.store_rax_rbp(var_disp(*var));
            }
            IrInstr::Unary { dst, op, src, ty, .. } => {
                asm.load_rax_rbp(reg_disp(*src));
                match (op, ty) {
                    (UnaryOp::Neg, IrType::I64) => asm.emit(&[0x48, 0xF7, 0xD8]), // neg rax
                    (UnaryOp::Neg, IrType::F32) => {
                        asm.emit(&[0x35]); // xor eax, 0x80000000
                        asm.emit_u32(0x8000_0000);
                    }
                    (UnaryOp::Not, IrType::Bool) => {
                        asm.emit(&[0x48, 0x83, 0xF0, 0x01]); // xor rax, 1
                    }
                    _ => return Err(format!("unsupported x64 unary {:?} {:?}", op, ty)),
                }
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::Binary {
                dst,
                op,
                lhs,
                rhs,
                lhs_ty,
                ..
            } => {
                if *lhs_ty == IrType::F32 {
                    // SSE2 scalar float ops in xmm0 / xmm1
                    asm.load_rax_rbp(reg_disp(*lhs));
                    asm.emit(&[0x66, 0x0F, 0x6E, 0xC0]); // movd xmm0, eax
                    asm.load_rcx_rbp(reg_disp(*rhs));
                    asm.emit(&[0x66, 0x0F, 0x6E, 0xC9]); // movd xmm1, ecx
                    match op {
                        BinaryOp::Add => {
                            asm.emit(&[0xF3, 0x0F, 0x58, 0xC1]); // addss xmm0, xmm1
                            asm.emit(&[0x66, 0x0F, 0x7E, 0xC0]); // movd eax, xmm0
                        }
                        BinaryOp::Sub => {
                            asm.emit(&[0xF3, 0x0F, 0x5C, 0xC1]); // subss xmm0, xmm1
                            asm.emit(&[0x66, 0x0F, 0x7E, 0xC0]);
                        }
                        BinaryOp::Mul => {
                            asm.emit(&[0xF3, 0x0F, 0x59, 0xC1]); // mulss xmm0, xmm1
                            asm.emit(&[0x66, 0x0F, 0x7E, 0xC0]);
                        }
                        BinaryOp::Div => {
                            asm.emit(&[0xF3, 0x0F, 0x5E, 0xC1]); // divss xmm0, xmm1
                            asm.emit(&[0x66, 0x0F, 0x7E, 0xC0]);
                        }
                        BinaryOp::Eq | BinaryOp::NotEq | BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                            asm.emit(&[0x0F, 0x2E, 0xC1]); // ucomiss xmm0, xmm1
                            asm.emit(&[0x31, 0xC0]); // xor eax, eax
                            let setcc = match op {
                                BinaryOp::Eq => 0x94, // sete
                                BinaryOp::NotEq => 0x95, // setne
                                BinaryOp::Lt => 0x92, // setb
                                BinaryOp::LtEq => 0x96, // setbe
                                BinaryOp::Gt => 0x97, // seta
                                BinaryOp::GtEq => 0x93, // setae
                                _ => unreachable!(),
                            };
                            asm.emit(&[0x0F, setcc, 0xC0]); // setcc al
                        }
                        _ => return Err(format!("unsupported f32 op {:?}", op)),
                    }
                    asm.store_rax_rbp(reg_disp(*dst));
                } else {
                    asm.load_rax_rbp(reg_disp(*lhs));
                    asm.load_rcx_rbp(reg_disp(*rhs));
                    match op {
                        BinaryOp::Add => asm.emit(&[0x48, 0x01, 0xC8]), // add rax, rcx
                        BinaryOp::Sub => asm.emit(&[0x48, 0x29, 0xC8]), // sub rax, rcx
                        BinaryOp::Mul => asm.emit(&[0x48, 0x0F, 0xAF, 0xC1]), // imul rax, rcx
                        BinaryOp::Div => {
                            asm.emit(&[0x48, 0x99]); // cqo
                            asm.emit(&[0x48, 0xF7, 0xF9]); // idiv rcx
                        }
                        BinaryOp::Mod => {
                            asm.emit(&[0x48, 0x99]); // cqo
                            asm.emit(&[0x48, 0xF7, 0xF9]); // idiv rcx
                            asm.emit(&[0x48, 0x89, 0xD0]); // mov rax, rdx
                        }
                        BinaryOp::And => asm.emit(&[0x48, 0x21, 0xC8]), // and rax, rcx
                        BinaryOp::Or => asm.emit(&[0x48, 0x09, 0xC8]), // or rax, rcx
                        BinaryOp::Eq | BinaryOp::NotEq | BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                            asm.emit(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                            let setcc = match op {
                                BinaryOp::Eq => 0x94, // sete
                                BinaryOp::NotEq => 0x95, // setne
                                BinaryOp::Lt => 0x9C, // setl
                                BinaryOp::LtEq => 0x9E, // setle
                                BinaryOp::Gt => 0x9F, // setg
                                BinaryOp::GtEq => 0x9D, // setge
                                _ => unreachable!(),
                            };
                            asm.emit(&[0x0F, setcc, 0xC0]); // setcc al
                            asm.emit(&[0x48, 0x0F, 0xB6, 0xC0]); // movzx rax, al
                        }
                        _ => return Err(format!("unsupported i64/bool op {:?}", op)),
                    }
                    asm.store_rax_rbp(reg_disp(*dst));
                }
            }
            IrInstr::CastInt { dst, src, src_ty } => {
                asm.load_rax_rbp(reg_disp(*src));
                if *src_ty == IrType::F32 {
                    asm.emit(&[0x66, 0x0F, 0x6E, 0xC0]); // movd xmm0, eax
                    asm.emit(&[0xF3, 0x48, 0x0F, 0x2C, 0xC0]); // cvttss2si rax, xmm0
                }
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::CastFloat { dst, src, src_ty } => {
                asm.load_rax_rbp(reg_disp(*src));
                if *src_ty != IrType::F32 {
                    asm.emit(&[0xF3, 0x48, 0x0F, 0x2A, 0xC0]); // cvtsi2ss xmm0, rax
                    asm.emit(&[0x66, 0x0F, 0x7E, 0xC0]); // movd eax, xmm0
                }
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::StructInit { dst, schema, fields } => {
                let lay = schemas
                    .get(schema)
                    .ok_or_else(|| format!("unknown schema '{}'", schema))?;
                // O(1) bump-pointer allocation from global arena R15 (2 instructions!)
                asm.emit(&[0x4C, 0x89, 0xF8]); // mov rax, r15
                asm.emit(&[0x49, 0x81, 0xC7]); // add r15, size_bytes
                asm.emit_u32(lay.size_bytes);
                for (fname, freg, _) in fields {
                    let foff = *lay
                        .field_offsets
                        .get(fname)
                        .ok_or_else(|| format!("unknown field '{}.{}'", schema, fname))?;
                    asm.load_rcx_rbp(reg_disp(*freg));
                    asm.store_rcx_to_rax_off(foff);
                }
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::FieldGet {
                dst,
                obj,
                schema,
                field,
                ..
            } => {
                let lay = schemas
                    .get(schema)
                    .ok_or_else(|| format!("unknown schema '{}'", schema))?;
                let foff = *lay
                    .field_offsets
                    .get(field)
                    .ok_or_else(|| format!("unknown field '{}.{}'", schema, field))?;
                asm.load_rax_rbp(reg_disp(*obj));
                asm.load_rax_from_rax_off(foff);
                asm.store_rax_rbp(reg_disp(*dst));
            }
            IrInstr::FieldSet {
                var, path, val, ..
            } => {
                asm.load_rax_rbp(var_disp(*var));
                if path.is_empty() {
                    return Err("empty FieldSet path".to_string());
                }
                for step in &path[..path.len() - 1] {
                    if let IrLValueStep::Field {
                        owner_schema,
                        field,
                    } = step
                    {
                        let lay = schemas
                            .get(owner_schema)
                            .ok_or_else(|| format!("unknown schema '{}'", owner_schema))?;
                        let foff = *lay
                            .field_offsets
                            .get(field)
                            .ok_or_else(|| format!("unknown field '{}.{}'", owner_schema, field))?;
                        asm.load_rax_from_rax_off(foff);
                    }
                }
                if let IrLValueStep::Field {
                    owner_schema,
                    field,
                } = &path[path.len() - 1]
                {
                    let lay = schemas
                        .get(owner_schema)
                        .ok_or_else(|| format!("unknown schema '{}'", owner_schema))?;
                    let foff = *lay
                        .field_offsets
                        .get(field)
                        .ok_or_else(|| format!("unknown field '{}.{}'", owner_schema, field))?;
                    asm.load_rcx_rbp(reg_disp(*val));
                    asm.store_rcx_to_rax_off(foff);
                }
            }
            IrInstr::Call {
                dst,
                func: callee,
                args,
                ret_ty,
                ..
            } => {
                // Place stack args >= 4 first so register loads don't clobber anything
                for (idx, (areg, _)) in args.iter().enumerate().skip(4) {
                    asm.load_rax_rbp(reg_disp(*areg));
                    asm.store_rax_rsp((idx * 8) as i32);
                }
                for (idx, (areg, _)) in args.iter().enumerate().take(4) {
                    match idx {
                        0 => asm.load_rcx_rbp(reg_disp(*areg)),
                        1 => asm.load_rdx_rbp(reg_disp(*areg)),
                        2 => asm.load_r8_rbp(reg_disp(*areg)),
                        3 => asm.load_r9_rbp(reg_disp(*areg)),
                        _ => unreachable!(),
                    }
                }
                let fix = asm.call_rel32_placeholder();
                call_fixups.push((fix, callee.clone()));
                if *ret_ty != IrType::Void {
                    asm.store_rax_rbp(reg_disp(*dst));
                }
            }
            IrInstr::CallMutSelf {
                dst,
                func: callee,
                target_var,
                target_path,
                args,
                ret_ty,
                ..
            } => {
                if !target_path.is_empty() {
                    return Err("x64 CallMutSelf nested field receiver not yet supported".to_string());
                }
                // Extra args shifted by +1 (arg 0 is &target_var in RCX)
                for (idx, (areg, _)) in args.iter().enumerate() {
                    let pos = idx + 1;
                    if pos >= 4 {
                        asm.load_rax_rbp(reg_disp(*areg));
                        asm.store_rax_rsp((pos * 8) as i32);
                    }
                }
                asm.lea_rcx_rbp(var_disp(*target_var));
                for (idx, (areg, _)) in args.iter().enumerate().take(3) {
                    match idx {
                        0 => asm.load_rdx_rbp(reg_disp(*areg)),
                        1 => asm.load_r8_rbp(reg_disp(*areg)),
                        2 => asm.load_r9_rbp(reg_disp(*areg)),
                        _ => unreachable!(),
                    }
                }
                let fix = asm.call_rel32_placeholder();
                call_fixups.push((fix, callee.clone()));
                if *ret_ty != IrType::Void {
                    asm.store_rax_rbp(reg_disp(*dst));
                }
            }
            IrInstr::Print { src, ty } => {
                asm.load_rcx_rbp(reg_disp(*src));
                match ty {
                    IrType::I64 => asm.call_text(rt_print_i64),
                    IrType::Bool => asm.call_text(rt_print_bool),
                    IrType::Str => asm.call_text(rt_print_cstr),
                    _ => return Err(format!("x64 print unsupported for {}", ty)),
                }
            }
            IrInstr::OsExit { code } => {
                asm.load_rcx_rbp(reg_disp(*code));
                asm.call_iat(IAT_EXIT_PROCESS);
            }
            IrInstr::Label(lbl) => {
                label_positions.insert(lbl.0, asm.pos());
            }
            IrInstr::Jump(lbl) => {
                let fix = asm.jmp_rel32_placeholder();
                label_fixups.push((fix, *lbl));
            }
            IrInstr::JumpIfFalse { cond, target } => {
                asm.load_rax_rbp(reg_disp(*cond));
                asm.emit(&[0x48, 0x85, 0xC0]); // test rax, rax
                let fix = asm.jz_rel32_placeholder();
                label_fixups.push((fix, *target));
            }
            IrInstr::Return(opt) => {
                if let Some((r, _)) = opt {
                    asm.load_rax_rbp(reg_disp(*r));
                } else {
                    asm.emit(&[0x31, 0xC0]); // xor eax, eax
                }
                let fix = asm.jmp_rel32_placeholder();
                ret_fixups.push(fix);
            }
            other => {
                return Err(format!(
                    "x64 backend unsupported IR instruction {:?}",
                    std::mem::discriminant(other)
                ));
            }
        }
    }

    // Shared epilogue (also handles mut_self write-back!)
    let epilogue_pos = asm.pos();
    for fix in ret_fixups {
        asm.patch_rel32(fix, epilogue_pos);
    }
    if func.mut_self {
        if let Some((sv, _)) = func.params.first() {
            // Preserve return value in RAX while writing back [rbp - sv] -> *[mut_self_ptr_disp]
            asm.load_rcx_rbp(mut_self_ptr_disp);
            asm.load_rdx_rbp(var_disp(*sv));
            asm.emit(&[0x48, 0x89, 0x11]); // mov [rcx], rdx
        }
    }
    asm.mov_rsp_rbp();
    asm.pop_rbp();
    asm.ret();

    // Patch intra-function labels
    for (fix, lbl) in label_fixups {
        let target = *label_positions
            .get(&lbl.0)
            .ok_or_else(|| format!("missing label L{} in {}", lbl.0, func.name))?;
        asm.patch_rel32(fix, target);
    }

    Ok(())
}

fn build_kernel32_idata(idata_rva: u32) -> (Vec<u8>, u32, u32, [u32; 5]) {
    let imports = [
        "ExitProcess",
        "GetStdHandle",
        "WriteFile",
        "GetProcessHeap",
        "HeapAlloc",
    ];
    let n = imports.len();
    // Layout:
    //   0x00 .. 0x28 : 2 x IMAGE_IMPORT_DESCRIPTOR (40 bytes)
    //   0x28 .. 0x28 + (n+1)*8 : ILT
    //   iat_off .. iat_off + (n+1)*8 : IAT
    //   dll_name_off : "kernel32.dll\0"
    //   hn_off : Hint/Name entries (2-byte aligned)
    let ilt_off = 40u32;
    let thunk_bytes = ((n + 1) * 8) as u32;
    let iat_off = ilt_off + thunk_bytes;
    let dll_name_off = iat_off + thunk_bytes;
    let dll_name = b"kernel32.dll\0";
    let mut cursor = align_up(dll_name_off + dll_name.len() as u32, 2);

    let mut hn_rvas = [0u32; 5];
    let mut hn_blobs = Vec::new();
    for (i, name) in imports.iter().enumerate() {
        hn_rvas[i] = idata_rva + cursor;
        let mut entry = Vec::with_capacity(2 + name.len() + 2);
        entry.extend_from_slice(&0u16.to_le_bytes()); // Hint = 0
        entry.extend_from_slice(name.as_bytes());
        entry.push(0);
        if entry.len() % 2 != 0 {
            entry.push(0);
        }
        cursor += entry.len() as u32;
        hn_blobs.push(entry);
    }

    let mut buf = vec![0u8; cursor as usize];
    // IMAGE_IMPORT_DESCRIPTOR[0]
    write_u32(&mut buf, 0, idata_rva + ilt_off); // OriginalFirstThunk (ILT)
    write_u32(&mut buf, 12, idata_rva + dll_name_off); // Name
    write_u32(&mut buf, 16, idata_rva + iat_off); // FirstThunk (IAT)

    // Populate ILT & IAT
    let mut iat_slot_rvas = [0u32; 5];
    for i in 0..n {
        let entry_val = hn_rvas[i] as u64;
        write_u64(&mut buf, (ilt_off as usize) + i * 8, entry_val);
        write_u64(&mut buf, (iat_off as usize) + i * 8, entry_val);
        iat_slot_rvas[i] = idata_rva + iat_off + (i as u32) * 8;
    }

    buf[dll_name_off as usize..dll_name_off as usize + dll_name.len()].copy_from_slice(dll_name);
    let mut w = align_up(dll_name_off + dll_name.len() as u32, 2) as usize;
    for blob in hn_blobs {
        buf[w..w + blob.len()].copy_from_slice(&blob);
        w += blob.len();
    }

    (buf, idata_rva + iat_off, thunk_bytes, iat_slot_rvas)
}

#[allow(clippy::too_many_arguments)]
fn write_section_hdr(
    buf: &mut [u8],
    off: usize,
    name: &[u8; 8],
    vsize: u32,
    rva: u32,
    fsize: u32,
    foff: u32,
    chars: u32,
) {
    buf[off..off + 8].copy_from_slice(name);
    write_u32(buf, off + 8, vsize);
    write_u32(buf, off + 12, rva);
    write_u32(buf, off + 16, fsize);
    write_u32(buf, off + 20, foff);
    write_u32(buf, off + 36, chars);
}

#[inline(always)]
fn write_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

#[inline(always)]
fn write_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

#[inline(always)]
fn write_u64(buf: &mut [u8], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::lower_program;
    use crate::span::SourceFile;

    #[test]
    fn direct_x64_emits_valid_pe64_and_runs_on_windows() {
        let code = r#"
schema Box { x: i64, width: i64 }
schema Stack { b: Box, top: i64, gap: i64 }
impl Stack {
    fn take(var self, h: i64) -> i64 {
        let y = self.top
        self.top = self.top + h + self.gap
        return y + self.b.x
    }
}
fn fib(n: i64) -> i64 {
    if n <= 1 { return n }
    return fib(n - 1) + fib(n - 2)
}
fn main() {
    var s = Stack { b: Box { x: 10, width: 100 }, top: 5, gap: 3 }
    let a = s.take(20)
    let b = s.take(10)
    print(a)
    print(b)
    print(fib(10))
    print(true)
    print("mora-x64-ok")
}
"#;
        let src = SourceFile::new("x64_test.mr", code);
        let checked = crate::check_loaded(&src).expect("check ok");
        let ir = lower_program(&src, &checked).expect("ir ok");
        let pe = emit_pe64_exe(&ir).expect("pe64 emit ok");
        assert_eq!(&pe[0..2], b"MZ");
        assert_eq!(&pe[0x80..0x84], b"PE\0\0");
        assert!(pe.len() <= 8192, "expected tiny PE64 <= 8 KiB, got {}", pe.len());

        #[cfg(target_os = "windows")]
        {
            let exe = std::env::temp_dir().join(format!("mora_x64_test_{}.exe", std::process::id()));
            fs::write(&exe, &pe).unwrap();
            let out = std::process::Command::new(&exe).output().expect("run x64 pe");
            let _ = fs::remove_file(&exe);
            assert!(out.status.success(), "exit={:?} stderr={}", out.status.code(), String::from_utf8_lossy(&out.stderr));
            let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
            assert_eq!(stdout, "15\n38\n55\ntrue\nmora-x64-ok\n");
        }
    }
}
