//! Register liveness over a body's final bytecode (#1410).
//!
//! A register is **live** at a pc if some path from there reads it before
//! writing it. Pass 5 computes that once a body's code is final, and the
//! answer at each pc a frame can be suspended at becomes the body's register
//! maps (`RegisterMaps`): what a collection traces of a frame, and what a
//! capture keeps of its copy. Every other register is cleared there.
//!
//! **One sweep, from the last pc to the first.** Every jump the compiler
//! emits goes forward, since a loop in Scheme is a call, so each pc's
//! successors are done before it and nothing is computed twice.
//!
//! **At a suspension the instruction before the pc is not finished.** Its
//! operands have been read. The register it writes, its *destination*, is
//! live at the pc if the code goes on to read it, and holds a harmless value
//! until the result arrives: a call that runs Scheme or raises puts it there
//! (`ExecutionState::await_destination`). So a map may name a register whose
//! value has not come yet, and never one with something left over from before
//! the call.
//!
//! **A tail call gives its frame away,** so nothing is live after one. A
//! frame is found there while a primitive the tail call reached calls back
//! into the program, or while a handler runs for an error of the call's own.
//! Neither goes back to the frame's code.
//!
//! Until #1410 the maps came from the ranges of registers that pass 4 gave to
//! each expression, by a forward analysis of what may have been written, and
//! a variable stayed a root until its procedure returned. A range says
//! nothing of a register given out of stack order, as compiling `let` in
//! place gives them.

use crate::types::Reg;
use crate::types::code_object::{Arity, CodeBody};
use crate::types::instruction::{Instruction, Right};

/// The registers live at each pc of a body.
pub(crate) struct Liveness {
    /// Words per pc, at least one.
    width: usize,
    /// `width` words for each pc, the one past the end included. Register
    /// `r` is bit `r % 64` of a pc's word `r / 64`.
    words: Vec<u64>,
}

impl Liveness {
    /// The liveness of `instructions`, a body of `num_regs` registers whose
    /// jumps are patched and which nothing rewrites afterwards.
    pub(super) fn of(instructions: &[Instruction], num_regs: u16) -> Self {
        let mut live = Self::where_reached(instructions, num_regs);
        let width = live.width;
        // The row after a tail call was some jump's landing until here.
        for (pc, instruction) in instructions.iter().enumerate() {
            if is_tail_call(instruction) {
                live.words[width * (pc + 1)..][..width].fill(0);
            }
        }
        live
    }

    /// [`Self::of`], but the row after a tail call is for the jumps that land
    /// there: what the compiled tier asks, whose code does (#1441).
    pub(crate) fn where_reached(instructions: &[Instruction], num_regs: u16) -> Self {
        let width = usize::from(num_regs).div_ceil(64).max(1);
        let mut words = vec![0; width * (instructions.len() + 1)];
        for (pc, instruction) in instructions.iter().enumerate().rev() {
            let (row, later) = words[width * pc..].split_at_mut(width);
            for_each_successor(instruction, pc, |next| {
                assert!(next > pc, "a jump back, from pc {pc} to {next}");
                let from = width * (next - pc - 1);
                for (word, &live) in row.iter_mut().zip(&later[from..from + width]) {
                    *word |= live;
                }
            });
            if let Some(dst) = destination(instruction) {
                row[usize::from(dst) / 64] &= !(1 << (dst % 64));
            }
            for_each_read(instruction, |reg| {
                row[usize::from(reg) / 64] |= 1 << (reg % 64);
            });
        }
        Liveness { width, words }
    }

    /// Hand-made rows, `width` words each, for the tests of what reads them.
    #[cfg(test)]
    pub(super) fn from_rows(width: usize, words: Vec<u64>) -> Self {
        Liveness { width, words }
    }

    /// Whether register `reg` is live at `pc`.
    #[cfg(feature = "jit")]
    pub(crate) fn has(&self, pc: usize, reg: Reg) -> bool {
        let row = &self.words[self.width * pc..][..self.width];
        row[usize::from(reg) / 64] >> (reg % 64) & 1 != 0
    }

    pub(super) fn width(&self) -> usize {
        self.width
    }

    /// Each pc's row, the pc past the end last.
    pub(super) fn rows(&self) -> impl Iterator<Item = &[u64]> {
        self.words.chunks_exact(self.width)
    }

    /// Panic unless every register that an instruction reads, and every one
    /// that the map of a pc a frame can be suspended at names, was written on
    /// every path to it (the arguments count as written).
    ///
    /// A second analysis on purpose, forward where the maps' is backward and
    /// from what is *written*: a register that a map names and nothing wrote
    /// holds whatever the window held before, and a release build of the
    /// compiled tier will not have filled it (`PRD/JIT_PRD.md`, D5). For
    /// check builds, which run it on every body they compile.
    pub(super) fn assert_written(&self, instructions: &[Instruction], arguments: u16) {
        let width = self.width;
        let row = |words: &[u64], pc: usize| words[width * pc..][..width].to_vec();
        let has = |set: &[u64], reg: Reg| set[usize::from(reg) / 64] & 1 << (reg % 64) != 0;
        let covers = |set: &[u64], map: &[u64]| map.iter().zip(set).all(|(&m, &s)| m & !s == 0);
        // The registers written on every path to each pc: all of them where
        // no path has been found, so that the first one found decides.
        let mut written = vec![u64::MAX; width * (instructions.len() + 1)];
        let mut reached = vec![false; instructions.len() + 1];
        written[..width].fill(0);
        for reg in 0..arguments {
            written[usize::from(reg) / 64] |= 1 << (reg % 64);
        }
        reached[0] = true;
        assert!(
            covers(&row(&written, 0), &row(&self.words, 0)),
            "the map at a body's entry names a register that is no argument: {:x?}",
            row(&self.words, 0)
        );
        for (pc, instruction) in instructions.iter().enumerate() {
            if !reached[pc] {
                continue;
            }
            let mut after = row(&written, pc);
            for_each_read(instruction, |reg| {
                assert!(
                    has(&after, reg),
                    "{instruction:?} at pc {pc} reads r{reg}, which some path to it never wrote"
                );
            });
            if let Some(dst) = destination(instruction) {
                after[usize::from(dst) / 64] |= 1 << (dst % 64);
            }
            assert!(
                !suspends_after(instruction) || covers(&after, &row(&self.words, pc + 1)),
                "the map at pc {} names a register that some path never wrote: {:x?}, of {:x?}",
                pc + 1,
                row(&self.words, pc + 1),
                after
            );
            for_each_successor(instruction, pc, |next| {
                reached[next] = true;
                for (word, &set) in written[width * next..][..width].iter_mut().zip(&after) {
                    *word &= set;
                }
            });
        }
    }
}

/// Whether `instruction` hands its frame to its callee.
fn is_tail_call(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::TailCall { .. }
            | Instruction::TailApply { .. }
            | Instruction::TailCallWithValues { .. }
    )
}

/// Call `f` with each pc that control can go to from `instruction` at `pc`.
///
/// A fused predicate has three: its true answer skips the `JumpUnless` kept
/// after it, its false one jumps, and its slow path runs the kept branch.
fn for_each_successor(instruction: &Instruction, pc: usize, mut f: impl FnMut(usize)) {
    match *instruction {
        Instruction::Jump { target } => f(target),
        Instruction::JumpIf { target, .. }
        | Instruction::JumpUnless { target, .. }
        | Instruction::JumpUnlessShadowed { target, .. } => {
            f(pc + 1);
            f(target);
        }
        Instruction::TestJumpUnless { target, .. } => {
            f(pc + 1);
            f(pc + 2);
            f(target);
        }
        Instruction::Return { .. }
        | Instruction::TailCall { .. }
        | Instruction::TailApply { .. }
        | Instruction::TailCallWithValues { .. }
        // A stub's last instruction, which gives its frame up or runs again.
        | Instruction::ResumeWindJump
        | Instruction::ResumeComposableInvoke
        | Instruction::RefuseReturn => {}
        _ => f(pc + 1),
    }
}

/// Call `f` with each register `instruction` reads. Exhaustive, and with
/// every field named or passed over by `..` only where no register is left,
/// so that a new operand cannot silently be called dead.
fn for_each_read(instruction: &Instruction, mut f: impl FnMut(Reg)) {
    use Instruction::*;
    match instruction {
        &Move { src, dst: _ }
        | &StoreGlobal { src, link: _ }
        | &Define { src, link: _ }
        | &AllocCell { src, dst: _ } => f(src),
        &ReadCell { cell, dst: _ } => f(cell),
        &WriteCell { cell, src } => {
            f(cell);
            f(src);
        }
        MakeClosure {
            free_vars,
            dst: _,
            code: _,
        } => free_vars.iter().copied().for_each(f),
        &JumpIf { cond, target: _ } | &JumpUnless { cond, target: _ } => f(cond),
        Call { func, args, dst: _ }
        | TailCall { func, args }
        | Apply { func, args, dst: _ }
        | TailApply { func, args } => {
            f(*func);
            args.iter().copied().for_each(f);
        }
        &Return { val } => f(val),
        CallPrimitive { args, .. } | CallPrimitiveDirect { args, .. } => {
            args.iter().copied().for_each(f)
        }
        &Add { a, b, .. } | &Sub { a, b, .. } | &Mul { a, b, .. } | &Cons { a, b, .. } => {
            f(a);
            f(b);
        }
        &Test { test, a, b, .. } | &TestJumpUnless { test, a, b, .. } => {
            f(a);
            if test.right() == Right::Register {
                f(b);
            }
        }
        &AddImm { a, .. } | &SubImm { a, .. } => f(a),
        &Car { src, .. } | &Cdr { src, .. } | &Cxr { src, .. } => f(src),
        &VectorRef { v, i, .. } => {
            f(v);
            f(i);
        }
        &VectorSet { v, i, val, .. } => {
            f(v);
            f(i);
            f(val);
        }
        &CallWithValues {
            consumer,
            producer_result,
            dst: _,
        }
        | &TailCallWithValues {
            consumer,
            producer_result,
        } => {
            f(consumer);
            f(producer_result);
        }
        &PushWind { before, after } => {
            f(before);
            f(after);
        }
        &AbortToPrompt { tag, val, dst: _ } => {
            f(tag);
            f(val);
        }
        &CaptureComposable { tag, dst: _ } => f(tag),
        &InvokeContinuation {
            cont,
            val,
            composable: _,
        } => {
            f(cont);
            f(val);
        }
        LoadConst { dst: _, idx: _ }
        | LoadImmediate { dst: _, val: _ }
        | LoadClosure { dst: _, slot: _ }
        | LoadSelf { dst: _ }
        | LoadGlobal { dst: _, link: _ }
        | Jump { target: _ }
        | JumpUnlessShadowed { form: _, target: _ }
        | PopWind
        | Nop => {}
        ResumeWindJump
        | ResumeComposableInvoke
        | PopHandler
        | RefuseReturn
        | ResumeRaise
        | ResumeForce
        | ResumePrimitive
        | CollectAtCall { .. }
        | LoadLibraryAtCall => never_compiled(),
    }
}

/// Refuse code whose operands are not inside its frame, its constants, its
/// link table and itself (#1422): `constants` and `names` are how many of the
/// latter two it has. Asked once, where code is loaded, compiled and
/// hand-built alike, because the dispatch loop asks no more:
///
/// - it reads and writes an instruction's registers, and a callee's
///   parameters, by address, in a window of the code's `num_regs`
///   (`Running::get`, `Running::call`);
/// - it reads constants by address (`Running::constant`), and its closure's
///   free variables, of which it has as many as the code counts
///   (`Running::free_variable`);
/// - it goes from an instruction to the next, or to a jump's target, with no
///   test of where the code ends (`Running::fetch`, `Running::jump`).
///
/// A jump goes forward, too, so that every loop of a program passes a call,
/// and with it a poll (`PRD/GC_PRD.md` §12, #700).
///
/// The instructions of the runtime's stubs that are not listed above
/// (`never_compiled`) name no register: what they do is done outside the
/// loop, through accessors that check.
pub(crate) fn check_operands(code: &CodeBody, constants: usize, names: usize) {
    use Instruction::*;
    let len = code.instructions.len();
    let refuse = |pc: usize, why: &str| -> ! {
        panic!(
            "{:?} at pc {pc} of #{}: {why}",
            code.instructions[pc], code.id
        )
    };
    let parameters = match code.arity {
        Arity::Fixed(n) => n as usize,
        Arity::Variadic(n) => n as usize + 1,
    };
    assert!(
        len > 0 && parameters <= code.num_regs as usize,
        "#{} has {len} instructions, and {} registers for {parameters} parameters",
        code.id,
        code.num_regs
    );
    for (pc, instruction) in code.instructions.iter().enumerate() {
        for_each_successor(instruction, pc, |next| {
            if next <= pc || next >= len {
                refuse(pc, "it goes backwards, or out of its code");
            }
        });
        let index = match instruction {
            LoadConst { idx, .. } => Some(*idx as usize),
            MakeClosure { code, .. } => Some(code.constant_index()),
            ResumeWindJump
            | ResumeComposableInvoke
            | PopHandler
            | RefuseReturn
            | ResumeRaise
            | ResumeForce
            | ResumePrimitive
            | CollectAtCall { .. }
            | LoadLibraryAtCall => continue,
            _ => None,
        };
        if index.is_some_and(|index| index >= constants) {
            refuse(pc, "it names a constant its code does not have");
        }
        if instruction
            .link()
            .is_some_and(|link| link as usize >= names)
        {
            refuse(pc, "it names a link its unit does not have");
        }
        if matches!(instruction, LoadClosure { slot, .. } if *slot >= code.num_free) {
            refuse(pc, "it names a free variable its closure does not have");
        }
        let mut register = |reg: Reg| {
            if reg >= code.num_regs {
                refuse(pc, "it names a register its frame does not have");
            }
        };
        for_each_read(instruction, &mut register);
        if let Some(dst) = destination(instruction) {
            register(dst);
        }
    }
}

/// One more than the highest register `instructions` name, or 0 with none.
pub(super) fn registers_named(instructions: &[Instruction]) -> u16 {
    let mut count = 0;
    for instruction in instructions {
        let mut name = |reg: Reg| count = count.max(reg + 1);
        for_each_read(instruction, &mut name);
        if let Some(dst) = destination(instruction) {
            name(dst);
        }
    }
    count
}

/// The register `instruction` writes its result into. Exhaustive, so that a
/// new destination-bearing opcode cannot silently lose a root.
///
/// The dispatch loop asks it too, of an instruction that raised
/// (`route_error`).
pub(crate) fn destination(instruction: &Instruction) -> Option<Reg> {
    use Instruction::*;
    match *instruction {
        LoadConst { dst, .. }
        | LoadImmediate { dst, .. }
        | Move { dst, .. }
        | LoadClosure { dst, .. }
        | LoadSelf { dst }
        | LoadGlobal { dst, .. }
        | AllocCell { dst, .. }
        | ReadCell { dst, .. }
        | MakeClosure { dst, .. }
        | Call { dst, .. }
        | Apply { dst, .. }
        | CallPrimitive { dst, .. }
        | CallPrimitiveDirect { dst, .. }
        | Add { dst, .. }
        | Sub { dst, .. }
        | Mul { dst, .. }
        | Cons { dst, .. }
        | Car { dst, .. }
        | Cdr { dst, .. }
        | Cxr { dst, .. }
        | Test { dst, .. }
        | TestJumpUnless { dst, .. }
        | AddImm { dst, .. }
        | SubImm { dst, .. }
        | VectorRef { dst, .. }
        | VectorSet { dst, .. }
        | CallWithValues { dst, .. }
        | AbortToPrompt { dst, .. }
        | CaptureComposable { dst, .. } => Some(dst),
        StoreGlobal { .. }
        | WriteCell { .. }
        | Jump { .. }
        | JumpIf { .. }
        | JumpUnless { .. }
        | JumpUnlessShadowed { .. }
        | TailCall { .. }
        | TailApply { .. }
        | Return { .. }
        | TailCallWithValues { .. }
        | PushWind { .. }
        | PopWind
        | Define { .. }
        | InvokeContinuation { .. }
        | Nop => None,
        // A stub's own registers are its runtime's to write.
        ResumeWindJump
        | ResumeComposableInvoke
        | PopHandler
        | RefuseReturn
        | ResumeRaise
        | ResumeForce
        | ResumePrimitive
        | CollectAtCall { .. }
        | LoadLibraryAtCall => None,
    }
}

/// Whether a frame running `instructions` can be suspended at `pc`, where a
/// collection can scan it or a capture copy it (GC_PRD §11.1 invariant 2,
/// #905): its pc 0, where a frame's entry polls, and the pc after each
/// instruction [`suspends_after`] names. A frame is never found anywhere
/// else, so only these pcs have a map, and a check build refuses a frame
/// found at any other (`gc_roots::scan_frames`).
pub(super) fn is_suspension_point(instructions: &[Instruction], pc: usize) -> bool {
    pc == 0 || suspends_after(&instructions[pc - 1])
}

/// Whether a frame can be suspended just after `instruction`, with its pc
/// past it (#905). Exhaustive, as [`destination`] is, so that a new
/// opcode has to be placed. Yes for:
/// - a call that returns to the frame, whose generic return polls and from
///   whose pc a resumable primitive's stub or a callee runs: `Call`,
///   `Apply`, `CallWithValues`, `CallPrimitive`, `CallPrimitiveDirect`;
/// - every inline primitive opcode, the total ones too: each deoptimizes to
///   a call of whatever its name is bound to once that is shadowed
///   (`exec_call_primitive`), from this pc, and the partial ones take the
///   same path on operands the fast path cannot answer (the fused test's
///   pc after is the kept `JumpUnless`);
/// - a tail call, which raises from its frame when its callee is no
///   procedure, and runs a primitive or parameter callee with the frame
///   still on the stack, so that a capture in its callback holds the frame
///   at the pc after it;
/// - an instruction that can raise, whose error a handler may catch with a
///   raise stub over the frame (`vm_raise_value`): an unbound global's read
///   or assignment, and the internal errors `LoadConst`, `LoadClosure`,
///   `LoadSelf`, `ReadCell` and `WriteCell` answer, which `is_catchable` lets a handler
///   catch too;
/// - a capture or a jump of a continuation, which holds the frame at the
///   pc after it or raises from it: `AbortToPrompt`, `CaptureComposable`,
///   `InvokeContinuation`.
///
/// No for an instruction that neither calls, polls, raises nor captures.
pub(super) fn suspends_after(instruction: &Instruction) -> bool {
    use Instruction::*;
    match *instruction {
        Call { .. }
        | Apply { .. }
        | CallWithValues { .. }
        | CallPrimitive { .. }
        | CallPrimitiveDirect { .. }
        | Add { .. }
        | Sub { .. }
        | Mul { .. }
        | Cons { .. }
        | Car { .. }
        | Cdr { .. }
        | Cxr { .. }
        | Test { .. }
        | TestJumpUnless { .. }
        | AddImm { .. }
        | SubImm { .. }
        | VectorRef { .. }
        | VectorSet { .. }
        | TailCall { .. }
        | TailApply { .. }
        | TailCallWithValues { .. }
        | LoadGlobal { .. }
        | StoreGlobal { .. }
        | LoadConst { .. }
        | LoadClosure { .. }
        | LoadSelf { .. }
        | ReadCell { .. }
        | WriteCell { .. }
        | AbortToPrompt { .. }
        | CaptureComposable { .. }
        | InvokeContinuation { .. } => true,
        LoadImmediate { .. }
        | Move { .. }
        | MakeClosure { .. }
        | AllocCell { .. }
        | Jump { .. }
        | JumpIf { .. }
        | JumpUnless { .. }
        | JumpUnlessShadowed { .. }
        | Return { .. }
        | Define { .. }
        | PushWind { .. }
        | PopWind
        | Nop => false,
        ResumeWindJump
        | ResumeComposableInvoke
        | PopHandler
        | RefuseReturn
        | ResumeRaise
        | ResumeForce
        | ResumePrimitive
        | CollectAtCall { .. }
        | LoadLibraryAtCall => never_compiled(),
    }
}

fn never_compiled() -> ! {
    unreachable!("never compiled: the runtime builds its stubs with every register live")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::instruction::{ClosureCode, PrimitiveEntry, PrimitiveFnId, TestOp};
    use patina_core::TaggedValue;

    const REGS: u16 = 70;

    fn call(func: Reg, args: &[Reg], dst: Reg) -> Instruction {
        Instruction::Call {
            func,
            args: args.into(),
            dst,
        }
    }

    fn test_jump(test: TestOp, a: Reg, b: Reg, dst: Reg, target: usize) -> Instruction {
        Instruction::TestJumpUnless {
            test,
            a,
            b,
            dst,
            target,
            func_id: PrimitiveFnId(0),
            link: 0,
        }
    }

    fn load(dst: Reg) -> Instruction {
        Instruction::LoadImmediate {
            dst,
            val: TaggedValue::NULL,
        }
    }

    /// The registers of each row, for a readable failure.
    fn registers(liveness: &Liveness) -> Vec<Vec<Reg>> {
        let has = |row: &[u64], reg: Reg| row[usize::from(reg) / 64] >> (reg % 64) & 1 == 1;
        liveness
            .rows()
            .map(|row| {
                let last = 64 * row.len() as Reg;
                (0..last).filter(|&reg| has(row, reg)).collect()
            })
            .collect()
    }

    /// A register is live from its write to its last read, on the paths that
    /// read it, and a call's destination from the call on.
    #[test]
    fn a_register_is_live_until_its_last_read() {
        let code = [
            call(0, &[1], 2),                               // 0
            Instruction::JumpUnless { cond: 2, target: 4 }, // 1
            call(0, &[2], 2),                               // 2: r0, once more
            Instruction::Return { val: 2 },                 // 3
            load(2),                                        // 4: neither r0 nor r1
            Instruction::Return { val: 2 },                 // 5
        ];
        let expected: [&[Reg]; 7] = [&[0, 1], &[0, 2], &[0, 2], &[2], &[], &[2], &[]];
        assert_eq!(registers(&Liveness::of(&code, 3)), expected);
    }

    /// The pc after a tail call may be where another branch lands, which
    /// needs what its own code reads, and the tail call's frame does not.
    #[test]
    fn nothing_is_live_after_a_tail_call() {
        let code = |first: Instruction| {
            [
                Instruction::JumpUnless { cond: 0, target: 2 },
                first,
                Instruction::Return { val: 1 },
            ]
        };
        let args: Vec<Reg> = vec![2];
        let tail_calls = [
            Instruction::TailCall {
                func: 0,
                args: args.clone(),
            },
            Instruction::TailApply { func: 0, args },
            Instruction::TailCallWithValues {
                consumer: 0,
                producer_result: 2,
            },
        ];
        for tail_call in tail_calls {
            let rows = registers(&Liveness::of(&code(tail_call.clone()), 3));
            let expected: [&[Reg]; 4] = [&[0, 1, 2], &[0, 2], &[], &[]];
            assert_eq!(rows, expected, "{tail_call:?}");
        }
        // Another instruction's successor keeps what it needs.
        let rows = registers(&Liveness::of(&code(load(2)), 3));
        assert_eq!(rows, [&[0, 1][..], &[1], &[1], &[]]);
    }

    /// A fused test of one operand names a register it does not read.
    #[test]
    fn a_fused_test_reads_the_operands_its_test_has() {
        let code = |test| {
            [
                test_jump(test, 1, 0, 2, 3),
                Instruction::JumpUnless { cond: 2, target: 3 },
                load(3),
                Instruction::Return { val: 2 },
            ]
        };
        let entry = |test| registers(&Liveness::of(&code(test), 4))[0].clone();
        assert_eq!(entry(TestOp::NullP), [1]);
        assert_eq!(entry(TestOp::Eq), [0, 1]);
    }

    /// Against the definition, on random code whose jumps go forward: a
    /// register is live at a pc if a walk of the paths from there meets a
    /// read of it before a write. Registers on both sides of a word's edge.
    #[test]
    fn the_sweep_answers_what_a_search_of_the_paths_does() {
        fn live(code: &[Instruction], pc: usize, reg: Reg, seen: &mut [bool]) -> bool {
            let Some(instruction) = code.get(pc) else {
                return false;
            };
            if std::mem::replace(&mut seen[pc], true) {
                return false;
            }
            let mut read = false;
            for_each_read(instruction, |r| read |= r == reg);
            if read || destination(instruction) == Some(reg) {
                return read;
            }
            let mut later = false;
            for_each_successor(instruction, pc, |next| {
                later |= live(code, next, reg, seen);
            });
            later
        }

        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 16) as usize % n
        };
        const USED: [Reg; 6] = [0, 1, 2, 63, 64, 69];
        for _ in 0..500 {
            let len = 2 + below(24);
            let code: Vec<Instruction> = (0..len)
                .map(|pc| {
                    let mut reg = || USED[below(USED.len())];
                    let (a, b, dst) = (reg(), reg(), reg());
                    // `len` is the pc past the end.
                    let target = pc + 1 + below(len - pc);
                    match below(10) {
                        0 => Instruction::Jump { target },
                        1 => Instruction::JumpUnless { cond: a, target },
                        2 if pc + 2 <= len => test_jump(TestOp::Eq, a, b, dst, target),
                        3 if pc + 2 <= len => test_jump(TestOp::Not, a, b, dst, target),
                        4 => Instruction::TailCall {
                            func: a,
                            args: [b].into(),
                        },
                        5 => Instruction::Return { val: a },
                        6 => load(dst),
                        7 => Instruction::WriteCell { cell: a, src: b },
                        _ => call(a, &[b], dst),
                    }
                })
                .collect();
            let rows = registers(&Liveness::of(&code, REGS));
            for (pc, row) in rows.iter().enumerate() {
                let expected: Vec<Reg> = USED
                    .into_iter()
                    .filter(|_| pc == 0 || !is_tail_call(&code[pc - 1]))
                    .filter(|&reg| live(&code, pc, reg, &mut vec![false; len]))
                    .collect();
                assert_eq!(row, &expected, "pc {pc} of {code:#?}");
            }
        }
    }

    /// The positive controls of [`Liveness::assert_written`]: code that is
    /// right passes, and each way to be wrong is refused.
    #[test]
    fn a_register_no_path_wrote_is_refused() {
        let refused = |liveness: &Liveness, code: &[Instruction], arguments| {
            std::panic::catch_unwind(|| liveness.assert_written(code, arguments))
                .err()
                .map(|panic| *panic.downcast::<String>().expect("a formatted message"))
        };
        // r1 is written on one of the two paths to its read.
        let one_path = |second: Instruction| {
            [
                Instruction::JumpUnless { cond: 0, target: 3 },
                load(1),
                Instruction::Jump { target: 4 },
                second,
                call(1, &[], 2),
                Instruction::Return { val: 2 },
            ]
        };
        let good = one_path(load(1));
        let liveness = Liveness::of(&good, 3);
        assert_eq!(refused(&liveness, &good, 1), None);
        let message = refused(&liveness, &one_path(load(2)), 1).expect("refused");
        assert!(message.contains("reads r1"), "{message}");

        // An argument is written, and nothing else is at the entry.
        let message = refused(&liveness, &good, 0).expect("refused");
        assert!(message.contains("at a body's entry"), "{message}");

        // A map that names r1 after the call, where nothing has written it.
        let code = [call(0, &[], 2), Instruction::Return { val: 2 }];
        let liveness = |after: u64| Liveness::from_rows(1, vec![0b001, after, 0]);
        assert_eq!(refused(&liveness(0b100), &code, 1), None);
        let message = refused(&liveness(0b110), &code, 1).expect("refused");
        assert!(message.contains("the map at pc 1"), "{message}");
    }

    /// Every way for code to name what is not there is refused at its load
    /// (#1422), at the first index past the end, and the last one before it
    /// is not: the dispatch loop asks nothing more.
    #[test]
    fn an_operand_outside_its_code_is_refused() {
        // Of 4 registers, 2 constants, 2 free variables and 3 names.
        let refused = |arity: Arity, instructions: Vec<Instruction>| {
            let code = CodeBody {
                id: crate::types::CodeObjectId(0),
                name: None,
                instructions,
                num_regs: 4,
                arity,
                num_free: 2,
                source_map: vec![],
                register_roots: None,
                escaped: Default::default(),
                tier: Default::default(),
            };
            std::panic::catch_unwind(|| check_operands(&code, 2, 3))
                .err()
                .map(|panic| *panic.downcast::<String>().expect("a formatted message"))
        };
        let ret = Instruction::Return { val: 0 };
        let refuses = |instruction: Instruction, why: &str| {
            let code = vec![instruction.clone(), ret.clone(), ret.clone()];
            let message = refused(Arity::Fixed(0), code).unwrap_or_default();
            assert!(message.contains(why), "{instruction:?}: {message}");
        };
        let accepts = |instruction: Instruction| {
            let code = vec![instruction, ret.clone(), ret.clone()];
            assert_eq!(refused(Arity::Fixed(0), code), None);
        };

        let register = "a register its frame does not have";
        let (func_id, link) = (PrimitiveFnId(0), 0);
        let test = |b, dst, target| test_jump(TestOp::Eq, 3, b, dst, target);
        accepts(call(3, &[0, 3], 3));
        refuses(call(4, &[], 0), register);
        refuses(call(0, &[1, 4], 0), register);
        refuses(call(0, &[], Reg::MAX), register);
        refuses(Instruction::Move { dst: 4, src: 0 }, register);
        refuses(Instruction::Move { dst: 0, src: 4 }, register);
        refuses(Instruction::Return { val: 4 }, register);
        accepts(test(3, 3, 2));
        refuses(test(4, 0, 2), register);
        // A test of one operand has none in `b`.
        accepts(test_jump(TestOp::Not, 3, 4, 3, 2));
        let direct = Instruction::CallPrimitiveDirect {
            func_id,
            args: Box::new([0, 4]),
            dst: 0,
            entry: PrimitiveEntry::default(),
        };
        refuses(direct, register);

        let code = "goes backwards, or out of its code";
        accepts(Instruction::Jump { target: 2 });
        refuses(Instruction::Jump { target: 3 }, code);
        refuses(Instruction::Jump { target: 0 }, code);
        refuses(Instruction::JumpIf { cond: 0, target: 3 }, code);
        refuses(test(3, 3, 3), code);
        // Its true answer skips one, which has to be followed by another.
        let last = vec![test(3, 3, 1), ret.clone()];
        assert!(refused(Arity::Fixed(0), last).is_some_and(|m| m.contains(code)));
        let falls_out = vec![load(0)];
        assert!(refused(Arity::Fixed(0), falls_out).is_some_and(|m| m.contains(code)));

        let constant = "a constant its code does not have";
        accepts(Instruction::LoadConst { dst: 0, idx: 1 });
        refuses(Instruction::LoadConst { dst: 0, idx: 2 }, constant);
        let closure = |k| Instruction::MakeClosure {
            dst: 0,
            code: ClosureCode::constant(k),
            free_vars: vec![],
        };
        accepts(closure(1));
        refuses(closure(2), constant);

        accepts(Instruction::LoadClosure { dst: 0, slot: 1 });
        refuses(
            Instruction::LoadClosure { dst: 0, slot: 2 },
            "a free variable its closure does not have",
        );

        accepts(Instruction::LoadGlobal { dst: 0, link: 2 });
        let link_of = "a link its unit does not have";
        refuses(Instruction::LoadGlobal { dst: 0, link: 3 }, link_of);
        let add = |link| Instruction::Add {
            a: 0,
            b: 0,
            dst: 0,
            func_id,
            link,
        };
        accepts(add(link));
        refuses(add(3), link_of);

        // A callee's parameters, and its rest list, are registers of its.
        assert_eq!(refused(Arity::Fixed(4), vec![ret.clone()]), None);
        assert_eq!(refused(Arity::Variadic(3), vec![ret.clone()]), None);
        for arity in [Arity::Fixed(5), Arity::Variadic(4)] {
            assert!(refused(arity, vec![ret.clone()]).is_some());
        }
        assert!(refused(Arity::Fixed(0), vec![]).is_some(), "no code at all");
    }
}
