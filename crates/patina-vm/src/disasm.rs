//! Disassembler — pretty-prints `CodeObject` bytecode for debugging.
//!
//! Usage in the VM REPL:
//!   `,dis (expression)`  — compile and print bytecode without executing

use crate::types::code_object::{Arity, CodeObject, CodeObjectId};
use crate::types::instruction::Instruction;
use patina_core::{LinkIdx, LinkTable};
use std::borrow::Cow;
use std::collections::HashMap;

/// Pretty-print a `CodeObject` and all nested lambdas reachable from it.
///
/// `nested` holds the lambdas compiled alongside `top` — the shape the
/// compiler returns.
pub fn disassemble(top: &CodeObject, nested: &[CodeObject]) {
    let by_id: HashMap<CodeObjectId, &CodeObject> = nested.iter().map(|c| (c.id, c)).collect();
    let mut visited = std::collections::HashSet::new();
    disassemble_one(top, 0, &by_id, &mut visited);
}

fn disassemble_one(
    co: &CodeObject,
    depth: usize,
    by_id: &HashMap<CodeObjectId, &CodeObject>,
    visited: &mut std::collections::HashSet<CodeObjectId>,
) {
    if !visited.insert(co.id) {
        return;
    }

    let indent = "  ".repeat(depth);
    let name = co.name.as_deref().unwrap_or("<anonymous>");
    let arity_str = match &co.arity {
        Arity::Fixed(n) => format!("{} args", n),
        Arity::Variadic(n) => format!("≥{} args (variadic)", n),
    };

    println!(
        "{}┌─ CodeObject #{} \"{}\" ({}, {} regs, {} instructions)",
        indent,
        co.id,
        name,
        arity_str,
        co.num_regs,
        co.instructions.len(),
    );

    // Collect nested lambda ids referenced by MakeClosure instructions.
    let mut nested_ids: Vec<CodeObjectId> = Vec::new();

    for (pc, instr) in co.instructions.iter().enumerate() {
        let line = format_instruction(instr, &co.links, &mut nested_ids);
        println!("{}│  {:>4}  {}", indent, pc, line);
    }

    println!("{}└─ end #{}", indent, co.id);

    // Recursively disassemble nested lambdas in the order they appear.
    for id in nested_ids {
        if let Some(nested) = by_id.get(&id) {
            println!();
            disassemble_one(nested, depth + 1, by_id, visited);
        }
    }
}

/// Format an inline primitive opcode (Track P P3): `Mnemonic  rD ← name(rA, …)`.
fn fmt_inline_prim(mnemonic: &str, dst: u16, name: &str, args: &[u16]) -> String {
    let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
    fmt_prim_operands(mnemonic, dst, name, &a)
}

fn fmt_imm_prim(
    mnemonic: &str,
    dst: u16,
    name: &str,
    a: u16,
    imm: patina_core::tagged_value::TaggedValue,
) -> String {
    fmt_prim_operands(
        mnemonic,
        dst,
        name,
        &[format!("r{}", a), format!("{:?}", imm)],
    )
}

/// Shared layout for every inline-primitive mnemonic line.
fn fmt_prim_operands(mnemonic: &str, dst: u16, name: &str, operands: &[String]) -> String {
    format!(
        "{:<13}r{} ← {}({})",
        mnemonic,
        dst,
        name,
        operands.join(", ")
    )
}

/// One instruction's line, a global operand printed as the spelling its
/// code's link table holds at its index, and a pinned operand, one the
/// desugarer linked (#837), marked `@linked`: `globals[car@linked]`, which
/// two operands of one spelling, linked and not, tell apart.
pub fn format_instruction(
    instr: &Instruction,
    links: &LinkTable,
    nested: &mut Vec<CodeObjectId>,
) -> String {
    let name = |link: &LinkIdx| -> Cow<'_, str> {
        let spelling = &**links.name(*link);
        if links.is_pinned(*link) {
            Cow::Owned(format!("{spelling}@linked"))
        } else {
            Cow::Borrowed(spelling)
        }
    };
    match instr {
        Instruction::LoadImmediate { dst, val } => {
            format!("LoadImm      r{} ← {:?}", dst, val)
        }
        Instruction::LoadConst { dst, idx } => {
            format!("LoadConst    r{} ← const[{}]", dst, idx)
        }
        Instruction::Move { dst, src } => {
            format!("Move         r{} ← r{}", dst, src)
        }
        Instruction::LoadSelf { dst } => format!("LoadSelf     r{} ← closure", dst),
        Instruction::LoadClosure { dst, slot } => {
            format!("LoadClosure  r{} ← closure[{}]", dst, slot)
        }
        Instruction::LoadGlobal { dst, link } => {
            format!("LoadGlobal   r{} ← globals[{}]", dst, name(link))
        }
        Instruction::StoreGlobal { link, src } => {
            format!("StoreGlobal  globals[{}] ← r{}", name(link), src)
        }
        Instruction::AllocCell { dst, src } => {
            format!("AllocCell    r{} ← box(r{})", dst, src)
        }
        Instruction::ReadCell { dst, cell } => {
            format!("ReadCell     r{} ← *r{}", dst, cell)
        }
        Instruction::WriteCell { cell, src } => {
            format!("WriteCell    *r{} ← r{}", cell, src)
        }
        Instruction::MakeClosure {
            dst,
            code,
            free_vars,
        } => {
            // A label before the load, which names nested code to list;
            // a constant's index after it.
            nested.extend(code.as_label());
            let fv: Vec<String> = free_vars.iter().map(|r| format!("r{}", r)).collect();
            format!(
                "MakeClosure  r{} ← closure({}, [{}])",
                dst,
                code,
                fv.join(", ")
            )
        }
        Instruction::Jump { target } => {
            format!("Jump         → {}", target)
        }
        Instruction::JumpIf { cond, target } => {
            format!("JumpIf       r{} → {}", cond, target)
        }
        Instruction::JumpUnless { cond, target } => {
            format!("JumpUnless   r{} → {}", cond, target)
        }
        Instruction::JumpUnlessShadowed { form, target } => {
            format!("JumpUnlessShadowed {:?} → {}", form, target)
        }
        Instruction::Call { func, args, dst } => {
            let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
            format!("Call         r{} ← r{}({})", dst, func, a.join(", "))
        }
        Instruction::TailCall { func, args } => {
            let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
            format!("TailCall     r{}({})", func, a.join(", "))
        }
        Instruction::Apply { func, args, dst } => {
            let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
            format!("Apply        r{} ← r{}({}...)", dst, func, a.join(", "))
        }
        Instruction::TailApply { func, args } => {
            let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
            format!("TailApply    r{}({}...)", func, a.join(", "))
        }
        Instruction::Return { val } => {
            format!("Return       r{}", val)
        }
        Instruction::CallPrimitiveDirect {
            func_id, args, dst, ..
        } => {
            let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
            format!("CallPrimDir  r{} ← #{}({})", dst, func_id.0, a.join(", "))
        }
        Instruction::CallPrimitive {
            func_id,
            link,
            args,
            dst,
            ..
        } => {
            let a: Vec<String> = args.iter().map(|r| format!("r{}", r)).collect();
            format!(
                "CallPrim     r{} ← {}#{}({})",
                dst,
                name(link),
                func_id.0,
                a.join(", ")
            )
        }
        Instruction::Add {
            a, b, dst, link, ..
        } => fmt_inline_prim("Add", *dst, &name(link), &[*a, *b]),
        Instruction::Sub {
            a, b, dst, link, ..
        } => fmt_inline_prim("Sub", *dst, &name(link), &[*a, *b]),
        Instruction::Mul {
            a, b, dst, link, ..
        } => fmt_inline_prim("Mul", *dst, &name(link), &[*a, *b]),
        Instruction::Lt {
            a, b, dst, link, ..
        } => fmt_inline_prim("Lt", *dst, &name(link), &[*a, *b]),
        Instruction::NumEq {
            a, b, dst, link, ..
        } => fmt_inline_prim("NumEq", *dst, &name(link), &[*a, *b]),
        Instruction::Eq {
            a, b, dst, link, ..
        } => fmt_inline_prim("Eq", *dst, &name(link), &[*a, *b]),
        Instruction::Cons {
            a, b, dst, link, ..
        } => fmt_inline_prim("Cons", *dst, &name(link), &[*a, *b]),
        Instruction::Car { src, dst, link, .. } => {
            fmt_inline_prim("Car", *dst, &name(link), &[*src])
        }
        Instruction::Cdr { src, dst, link, .. } => {
            fmt_inline_prim("Cdr", *dst, &name(link), &[*src])
        }
        Instruction::Not { src, dst, link, .. } => {
            fmt_inline_prim("Not", *dst, &name(link), &[*src])
        }
        Instruction::TestJumpUnless {
            test,
            a,
            b,
            dst,
            target,
            link,
            ..
        } => {
            let operands = [*a, *b];
            format!(
                "{} → {}",
                fmt_inline_prim("TestJumpU", *dst, &name(link), &operands[..test.arity()]),
                target
            )
        }
        Instruction::AddImm {
            a, imm, dst, link, ..
        } => fmt_imm_prim("AddImm", *dst, &name(link), *a, *imm),
        Instruction::SubImm {
            a, imm, dst, link, ..
        } => fmt_imm_prim("SubImm", *dst, &name(link), *a, *imm),
        Instruction::LtImm {
            a, imm, dst, link, ..
        } => fmt_imm_prim("LtImm", *dst, &name(link), *a, *imm),
        Instruction::NumEqImm {
            a, imm, dst, link, ..
        } => fmt_imm_prim("NumEqImm", *dst, &name(link), *a, *imm),
        Instruction::NullP { src, dst, link, .. } => {
            fmt_inline_prim("NullP", *dst, &name(link), &[*src])
        }
        Instruction::PairP { src, dst, link, .. } => {
            fmt_inline_prim("PairP", *dst, &name(link), &[*src])
        }
        Instruction::VectorP { src, dst, link, .. } => {
            fmt_inline_prim("VectorP", *dst, &name(link), &[*src])
        }
        Instruction::VectorRef {
            v, i, dst, link, ..
        } => fmt_inline_prim("VectorRef", *dst, &name(link), &[*v, *i]),
        Instruction::VectorSet {
            v,
            i,
            val,
            dst,
            link,
            ..
        } => fmt_inline_prim("VectorSet", *dst, &name(link), &[*v, *i, *val]),
        Instruction::Define { link, src } => {
            format!("Define       globals[{}] ← r{}", name(link), src)
        }
        Instruction::AbortToPrompt { tag, val, dst } => {
            format!("AbortToPrompt tag=r{}, val=r{} (hole r{})", tag, val, dst)
        }
        Instruction::CaptureComposable { dst, tag } => {
            format!("CaptureComposable r{} ← r{}", dst, tag)
        }
        Instruction::InvokeContinuation {
            cont,
            val,
            composable,
        } => {
            format!("InvokeCont   r{}(r{}) composable={}", cont, val, composable)
        }
        Instruction::CallWithValues {
            dst,
            consumer,
            producer_result,
        } => {
            format!(
                "CallWithValues r{} ← r{}(values-or r{})",
                dst, consumer, producer_result
            )
        }
        Instruction::TailCallWithValues {
            consumer,
            producer_result,
        } => {
            format!(
                "TailCallWithValues r{}(values-or r{})",
                consumer, producer_result
            )
        }
        Instruction::PushWind { before, after } => {
            format!("PushWind      before=r{} after=r{}", before, after)
        }
        Instruction::PopWind => "PopWind".to_string(),
        Instruction::ResumeWindJump => "ResumeWindJump".to_string(),
        Instruction::ResumeComposableInvoke => "ResumeComposableInvoke".to_string(),
        Instruction::ResumeRaise => "ResumeRaise".to_string(),
        Instruction::ResumeForce => "ResumeForce".to_string(),
        Instruction::ResumePrimitive => "ResumePrimitive".to_string(),
        Instruction::CollectAtCall { at } => format!("CollectAtCall {at:?}"),
        Instruction::LoadLibraryAtCall => "LoadLibraryAtCall".to_string(),
        Instruction::Nop => "Nop".to_string(),
    }
}
