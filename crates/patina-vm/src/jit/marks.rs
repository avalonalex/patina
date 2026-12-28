//! The marks for what a program redefines (`PRD/JIT_PRD.md` §5.6).
//!
//! Compiled code does some primitives itself, `car` and `+` among them, and a
//! program may give any of their names another value. Each has a bit in one word
//! of the machine's, set for good when that happens, and so have the two control
//! forms that the bytecode has instructions for. A fragment tests the bits of
//! all it does once, where it starts, which is a procedure's start or where a
//! call comes back: no other instruction that it runs itself can redefine
//! anything. With one of them set, the interpreter runs the body.
//!
//! That one of these primitives has its old value again changes nothing here,
//! as the owner decided on 2026-12-27 (#1441).

use crate::compiler::primitive_calls::{InlineOp, inline_op_for};
use crate::types::code_object::CodeBody;
use crate::types::instruction::{ControlForm, Instruction, TestOp};

fn of(op: InlineOp) -> u32 {
    let bit = match op {
        InlineOp::Add => 0,
        InlineOp::Sub => 1,
        InlineOp::Mul => 2,
        InlineOp::Cons => 3,
        InlineOp::Car => 4,
        InlineOp::Cdr => 5,
        // All of them, `cadr` to `cddddr`.
        InlineOp::Cxr(_) => 6,
        InlineOp::VectorRef => 7,
        InlineOp::VectorSet => 8,
        InlineOp::Test(test) => match test {
            TestOp::Not => 9,
            TestOp::NullP => 10,
            TestOp::PairP => 11,
            TestOp::VectorP => 12,
            TestOp::SymbolP => 13,
            TestOp::Eq => 14,
            TestOp::ZeroP => 15,
            TestOp::Lt | TestOp::LtLiteral => 16,
            TestOp::Gt | TestOp::GtLiteral => 17,
            TestOp::Le | TestOp::LeLiteral => 18,
            TestOp::Ge | TestOp::GeLiteral => 19,
            TestOp::NumEq | TestOp::NumEqLiteral => 20,
        },
    };
    1 << bit
}

/// The mark of the primitive that the registry has as `qualified_name`, or none.
pub(crate) fn of_primitive(qualified_name: &str) -> u32 {
    inline_op_for(qualified_name).map_or(0, of)
}

pub(crate) fn of_control(form: ControlForm) -> u32 {
    u32::from(form.bit()) << 24
}

/// The marks that the compiled code of `body` relies on.
pub(crate) fn of_body(body: &CodeBody) -> u32 {
    (body.instructions.iter()).fold(0, |marks, instruction| marks | of_instruction(instruction))
}

/// The mark that `instruction` relies on, or none.
pub(super) fn of_instruction(instruction: &Instruction) -> u32 {
    use Instruction::*;
    of(match *instruction {
        Add { .. } | AddImm { .. } => InlineOp::Add,
        Sub { .. } | SubImm { .. } => InlineOp::Sub,
        Mul { .. } => InlineOp::Mul,
        Cons { .. } => InlineOp::Cons,
        Car { .. } => InlineOp::Car,
        Cdr { .. } => InlineOp::Cdr,
        Cxr { path, .. } => InlineOp::Cxr(path),
        VectorRef { .. } => InlineOp::VectorRef,
        VectorSet { .. } => InlineOp::VectorSet,
        Test { test, .. } | TestJumpUnless { test, .. } => InlineOp::Test(test),
        JumpUnlessShadowed { form, .. } => return of_control(form),
        _ => return 0,
    })
}
