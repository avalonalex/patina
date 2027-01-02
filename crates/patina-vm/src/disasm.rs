//! Disassembler — pretty-prints `CodeObject` bytecode for debugging.
//!
//! Usage in the VM REPL:
//!   `,dis (expression)`  — compile and print bytecode without executing
//!
//! Every unit that the VM loads, a library's as a program's, goes to the log
//! that `PATINA_CODE_LOG` names, if it names one (`log_unit`).

use crate::types::code_object::CodeRef;
use crate::types::code_object::{Arity, CodeObject, CodeObjectId};
use crate::types::instruction::{Instruction, Right, TestOp, literal_operand};
use patina_core::tagged_value::TaggedValue;
use patina_core::{Heap, LinkIdx, LinkTable};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Pretty-print a `CodeObject` and all nested lambdas reachable from it.
///
/// `nested` holds the lambdas compiled alongside `top` — the shape the
/// compiler returns.
pub fn disassemble(top: &CodeObject, nested: &[CodeObject]) {
    let by_id: HashMap<CodeObjectId, &CodeObject> = nested.iter().map(|c| (c.id, c)).collect();
    let mut visited = std::collections::HashSet::new();
    disassemble_one(top, 0, &by_id, &mut visited);
}

/// Write the unit whose top code is `desc`, which has just been loaded, to
/// the log ([`patina_core::code_log`]): each of its procedures once, in the
/// order in which closures of them are made, with its constants.
#[cold]
pub(crate) fn log_unit(heap: &Heap, desc: TaggedValue) {
    let mut text = String::from("UNIT\n");
    let mut members = vec![desc];
    let mut next = 0;
    while let Some(&desc) = members.get(next) {
        let code = CodeRef::of(heap, desc).expect("the code of a loaded unit");
        let links = heap.vm_code_links(desc).expect("and its table");
        let parts = heap.vm_code_parts(desc).expect("and its constants");
        // SAFETY: a descriptor's constants are `len` words that are written
        // once, as it is made, and hold while it lives: `desc` is the top
        // code of a unit that `load_unit` still has, or a constant of it.
        let constants = unsafe { std::slice::from_raw_parts(parts.constants, parts.len) };
        let named = |link| Cow::Owned(patina_core::code_log::operand(&links, heap, link));
        let _ = writeln!(
            text,
            "CODE {next} {:?} {:?} regs={}",
            code.name.as_deref().unwrap_or(""),
            code.arity,
            code.num_regs
        );
        for instr in &code.instructions {
            let mut line = format_naming(instr, &named, &mut Vec::new());
            match instr {
                Instruction::LoadConst { idx, .. } => {
                    let value = constants[*idx as usize];
                    let written = patina_core::debug_format::format_tagged_with_scopes(value, heap);
                    let _ = write!(line, " {written:?}");
                    if value.is_pair() || value.is_vector() || value.is_string() {
                        let _ = write!(line, "@{:x}", value.raw_bits());
                    }
                }
                Instruction::MakeClosure { code, .. } => {
                    let made = constants[code.constant_index()];
                    let at = members.iter().position(|&member| member == made);
                    let at = at.unwrap_or_else(|| {
                        members.push(made);
                        members.len() - 1
                    });
                    let _ = write!(line, " CODE {at}");
                }
                _ => {}
            }
            let _ = writeln!(text, "  {line}");
        }
        next += 1;
    }
    patina_core::code_log::write(&text);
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

/// A test, whose predicate the name shows, and its operands.
fn fmt_test(mnemonic: &str, test: TestOp, dst: u16, name: &str, a: u16, b: u16) -> String {
    match test.right() {
        Right::Nothing => fmt_inline_prim(mnemonic, dst, name, &[a]),
        Right::Register => fmt_inline_prim(mnemonic, dst, name, &[a, b]),
        Right::Literal => fmt_imm_prim(mnemonic, dst, name, a, literal_operand(b)),
    }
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
    let name = |link: LinkIdx| -> Cow<'_, str> {
        let spelling = &**links.name(link);
        if links.is_pinned(link) {
            Cow::Owned(format!("{spelling}@linked"))
        } else {
            Cow::Borrowed(spelling)
        }
    };
    format_naming(instr, &name, nested)
}

/// [`format_instruction`], with `named` for how a global operand is printed.
fn format_naming<'n>(
    instr: &Instruction,
    named: &dyn Fn(LinkIdx) -> Cow<'n, str>,
    nested: &mut Vec<CodeObjectId>,
) -> String {
    let name = |link: &LinkIdx| named(*link);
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
        Instruction::Cons {
            a, b, dst, link, ..
        } => fmt_inline_prim("Cons", *dst, &name(link), &[*a, *b]),
        Instruction::Car { src, dst, link, .. } => {
            fmt_inline_prim("Car", *dst, &name(link), &[*src])
        }
        Instruction::Cdr { src, dst, link, .. } => {
            fmt_inline_prim("Cdr", *dst, &name(link), &[*src])
        }
        Instruction::Cxr {
            path: _,
            src,
            dst,
            link,
            ..
        } => fmt_inline_prim("Cxr", *dst, &name(link), &[*src]),
        Instruction::Test {
            test,
            a,
            b,
            dst,
            link,
            ..
        } => fmt_test("Test", *test, *dst, &name(link), *a, *b),
        Instruction::TestJumpUnless {
            test,
            a,
            b,
            dst,
            target,
            link,
            ..
        } => {
            let test = fmt_test("TestJumpU", *test, *dst, &name(link), *a, *b);
            format!("{test} → {target}")
        }
        Instruction::AddImm {
            a, imm, dst, link, ..
        } => fmt_imm_prim("AddImm", *dst, &name(link), *a, *imm),
        Instruction::SubImm {
            a, imm, dst, link, ..
        } => fmt_imm_prim("SubImm", *dst, &name(link), *a, *imm),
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
        Instruction::PopHandler => "PopHandler".to_string(),
        Instruction::RefuseReturn => "RefuseReturn".to_string(),
        Instruction::ResumeRaise => "ResumeRaise".to_string(),
        Instruction::ResumeForce => "ResumeForce".to_string(),
        Instruction::ResumePrimitive => "ResumePrimitive".to_string(),
        Instruction::CollectAtCall { at } => format!("CollectAtCall {at:?}"),
        Instruction::LoadLibraryAtCall => "LoadLibraryAtCall".to_string(),
        Instruction::Nop => "Nop".to_string(),
    }
}
