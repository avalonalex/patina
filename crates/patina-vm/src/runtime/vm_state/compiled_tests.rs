//! Code that runs compiled (#1441), held to what the interpreter answers.

use super::tests::{code, load_in_globals};
use super::*;
use crate::jit::{Jit, Mode, Switches};
use crate::types::code_object::Arity;
use crate::types::frame_stack::FRAME_HEADER_BYTES;
use patina_core::ValueSlot;

mod calls;
mod helpers;
mod memory;
mod operations;
mod tools;

const FREE: u16 = 3;
const REGS: u16 = 6;

fn fixnum(n: i64) -> TaggedValue {
    TaggedValue::fixnum(n)
}

/// A machine whose tier is in `mode`, or `None` where the tier does not run.
fn machine(mode: Mode) -> Option<VmState> {
    let mut state = VmState::on_a_fresh_heap();
    state.jit = Jit::new(mode, 8 << 20);
    let runs =
        cfg!(any(target_arch = "aarch64", target_os = "linux")) && !patina_core::census::GC_CENSUS;
    assert_eq!(state.jit.is_some(), runs && mode != Mode::Off);
    state.jit.is_some().then_some(state)
}

/// The code of a procedure of no arguments, with `REGS` registers.
fn body(instructions: Vec<Instruction>, constants: Vec<TaggedValue>, free: u16) -> CodeObject {
    let mut object = code();
    object.body.num_regs = REGS;
    object.body.num_free = free;
    object.body.instructions = instructions;
    object.constants = constants;
    object
}

/// Load `object`, and make a closure of it over the fixnums from 100 up.
fn closure_of(state: &mut VmState, object: CodeObject) -> (TaggedValue, CodeRef) {
    let free: Vec<_> = (0..object.body.num_free)
        .map(|n| fixnum(100 + i64::from(n)))
        .collect();
    let (desc, _window) = load_in_globals(state, object, Vec::new()).into_parts();
    let closure = state.heap.borrow().alloc_vm_closure(desc, &free);
    (closure, state.code_ref(desc).unwrap())
}

/// Call `procedure` from a form of its own.
fn call(
    state: &mut VmState,
    procedure: TaggedValue,
    args: &[TaggedValue],
) -> Result<TaggedValue, VmError> {
    let mut form = code();
    form.constants = vec![procedure];
    form.constants.extend(args);
    let regs = form.constants.len() as Reg;
    form.body.num_regs = regs;
    form.body.instructions = (0..regs)
        .map(|dst| Instruction::LoadConst {
            dst,
            idx: dst.into(),
        })
        .collect();
    form.body.instructions.extend([
        Instruction::Call {
            dst: 0,
            func: 0,
            args: (1..regs).collect(),
        },
        Instruction::Return { val: 0 },
    ]);
    let unit = load_in_globals(state, form, Vec::new());
    #[expect(
        clippy::disallowed_methods,
        reason = "[test] a driver entry on a machine the test owns, whose answers it compares"
    )]
    execute(state, unit)
}

/// The same numbers from one seed each time.
struct Random(u64);

/// The first seed of the random tests, and how many times as many as in a pull
/// request to try: `PATINA_RANDOM=<n>x<times>` asks for others, for the nightly
/// lane.
fn seeds() -> (u64, u64) {
    let Ok(asked) = std::env::var("PATINA_RANDOM") else {
        return (0, 1);
    };
    let parts = asked.split_once('x').expect("PATINA_RANDOM=<n>x<times>");
    let number = |text: &str| text.parse::<u64>().expect("a number in PATINA_RANDOM");
    (number(parts.0) << 24, number(parts.1))
}

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1_442_695_041);
        (self.0 >> 33) as usize % n
    }

    /// A body of what the translator has, with an argument in every register.
    /// So some are first read where not every way comes by. It returns in the
    /// middle too, where compiled code leaves.
    fn body(&mut self, constants: &[TaggedValue]) -> CodeObject {
        let mut instructions = Vec::new();
        let len = 5 + self.below(40);
        while instructions.len() < len {
            let (dst, src) = (self.below(6) as Reg, self.below(6) as Reg);
            let target = instructions.len() + 1 + self.below(len - instructions.len());
            instructions.push(match self.below(16) {
                0 | 1 => Instruction::LoadImmediate {
                    dst,
                    val: TaggedValue::FALSE,
                },
                2..=4 => Instruction::LoadConst {
                    dst,
                    idx: self.below(constants.len()) as ConstIdx,
                },
                5..=7 => Instruction::Move { dst, src },
                8 | 9 => Instruction::LoadClosure {
                    dst,
                    slot: self.below(FREE.into()) as u16,
                },
                10 => Instruction::LoadSelf { dst },
                11 => Instruction::Jump { target },
                12 | 13 => Instruction::JumpIf { cond: src, target },
                14 => Instruction::JumpUnless { cond: src, target },
                _ => Instruction::Return { val: src },
            });
        }
        instructions.push(Instruction::Return {
            val: self.below(6) as Reg,
        });
        let mut object = body(instructions, constants.to_vec(), FREE);
        object.body.arity = Arity::Fixed(REGS);
        object
    }
}

/// Random bodies answer the same compiled and interpreted.
#[test]
fn compiled_code_answers_as_the_interpreter_does() {
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    let pair = (state.heap.borrow()).alloc_pair(fixnum(1), TaggedValue::NULL);
    let constants = [pair, fixnum(50), TaggedValue::FALSE, TaggedValue::TRUE];
    let (first, times) = seeds();
    for seed in first..first + 3_000 * times {
        if seed % 1_000 == 0 {
            // Its memory for code is not full by then.
            state = machine(Mode::Eager).unwrap();
        }
        let object = Random(seed).body(&constants);
        let text = format!("seed {seed}: {:?}", object.body.instructions);
        let (closure, code) = closure_of(&mut state, object);
        for odd in [0, 1] {
            let args: Vec<_> = (0..REGS)
                .map(|n| match n % 2 == odd {
                    true => TaggedValue::FALSE,
                    false => fixnum(n.into()),
                })
                .collect();
            let compiled = call(&mut state, closure, &args).unwrap();
            assert_ne!(code.tier.entry(), 0, "{text}");
            let jit = state.jit.take();
            let interpreted = call(&mut state, closure, &args).unwrap();
            assert_eq!(compiled, interpreted, "{text}");
            state.jit = jit;
        }
    }
}

/// Where compiled code leaves, and that the frame has every result by then.
#[test]
fn compiled_code_leaves_at_what_it_does_not_have() {
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    let mut object = body(
        vec![
            Instruction::LoadClosure { dst: 1, slot: 1 },
            Instruction::JumpUnless { cond: 0, target: 4 },
            Instruction::Move { dst: 2, src: 1 },
            Instruction::Return { val: 2 },
            Instruction::LoadSelf { dst: 3 },
            Instruction::Return { val: 3 },
        ],
        vec![],
        2,
    );
    object.body.arity = Arity::Fixed(1);
    let (closure, code) = closure_of(&mut state, object);
    (state.jit.as_mut().unwrap()).compile(&state.heap.borrow(), &state.primitive_registry, code);
    let header = FRAME_HEADER_BYTES / 8;
    // A check build marks what is no argument.
    let rest = [fixnum(7), TaggedValue::DEAD_SLOT][usize::from(patina_core::GC_CHECK)];
    for (given, pc, holds) in [
        (TaggedValue::TRUE, 3, [fixnum(101), fixnum(101), rest]),
        (TaggedValue::FALSE, 5, [fixnum(101), rest, closure]),
    ] {
        let frame: Vec<_> = (0..header + usize::from(REGS))
            .map(|_| ValueSlot::new(fixnum(7)))
            .collect();
        // It returns to the interpreter.
        frame[0].set(fixnum(0));
        frame[header].set(given);
        let jit = state.jit.as_ref().unwrap();
        // SAFETY: the body's code, and a frame with its registers, of which it
        // reads no more than the first and writes no other word.
        let left = unsafe {
            let entry = code.tier.entry();
            jit.enter(entry, state.mutator.words(), frame.as_ptr(), closure)
        };
        assert_eq!((left.pc, left.frame), (pc, frame.as_ptr()));
        let read = |reg: usize| frame[header + reg].get();
        assert_eq!([read(1), read(2), read(3)], holds);
        assert_eq!((read(0), read(4)), (given, rest));
        assert!(frame[1..header].iter().all(|word| word.get() == fixnum(7)));
    }
}

/// A body is compiled at its 2,000th entry, the next one two entries later for
/// each instruction of the first, and one that is too long at none. (An entry
/// that puts a body off counts twice, since the loop makes it again.)
#[test]
fn a_body_is_compiled_once_it_is_due() {
    let Some(mut state) = machine(Mode::On) else {
        return;
    };
    let ret = Instruction::Return { val: 0 };
    let one = Instruction::LoadImmediate {
        dst: 0,
        val: fixnum(1),
    };
    let mut of = |instructions: usize| {
        let mut code = vec![one.clone(); instructions - 1];
        code.push(ret.clone());
        closure_of(&mut state, body(code, vec![], 0))
    };
    let bodies = [
        (of(50), 2_000),
        (of(2), 2_099),
        (of(2), 2_102),
        (of(501), 0),
    ];
    for entry in 1..=2_110 {
        for &((closure, code), due) in &bodies {
            assert_eq!(call(&mut state, closure, &[]).unwrap(), fixnum(1));
            let compiled = due != 0 && entry >= due;
            assert_eq!(code.tier.entry() != 0, compiled, "{entry} of {due}");
        }
    }
}

/// A body whose frame runs no closure, and reads one, has the interpreter's
/// error; and a closure of more free variables than it holds in place has them.
#[test]
fn a_closure_that_is_not_as_most_are_is_the_interpreters() {
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    let object = body(
        vec![
            Instruction::LoadSelf { dst: 0 },
            Instruction::Return { val: 0 },
        ],
        vec![],
        0,
    );
    let unit = load_in_globals(&mut state, object, Vec::new());
    #[expect(
        clippy::disallowed_methods,
        reason = "[test] a driver entry on a machine the test owns, which reads only the error"
    )]
    let error = execute(&mut state, unit).unwrap_err();
    assert!(error.to_string().contains("LoadSelf in non-closure frame"));

    let many = 1_100;
    let object = body(
        vec![
            Instruction::LoadClosure {
                dst: 0,
                slot: many - 1,
            },
            Instruction::Return { val: 0 },
        ],
        vec![],
        many,
    );
    let (closure, code) = closure_of(&mut state, object);
    let answer = call(&mut state, closure, &[]).unwrap();
    assert_eq!(answer, fixnum(99 + i64::from(many)));
    assert_ne!(code.tier.entry(), 0);
}

/// A read of a register that nothing wrote panics in a check build, as the
/// interpreter's does (#625).
#[test]
#[cfg_attr(not(debug_assertions), ignore = "a plain build has no fill")]
#[should_panic(expected = "read of a retired register")]
fn a_read_of_a_retired_register_panics() {
    let Some(mut state) = machine(Mode::Eager) else {
        panic!("read of a retired register, where the tier does not run");
    };
    let object = body(
        vec![
            Instruction::Move { dst: 0, src: 4 },
            Instruction::Return { val: 0 },
        ],
        vec![],
        0,
    );
    let (closure, _) = closure_of(&mut state, object);
    let _ = call(&mut state, closure, &[]);
}

/// So does one by a helper.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "a plain build has no fill")]
#[should_panic(expected = "read of a retired register r4 by compiled code")]
fn a_helpers_read_of_a_retired_register_panics() {
    let Some(mut state) = machine(Mode::Eager) else {
        panic!("read of a retired register r4 by compiled code, where the tier does not run");
    };
    let list = state.heap.borrow().alloc_pair(fixnum(1), TaggedValue::NULL);
    let object = body(
        vec![
            Instruction::LoadSelf { dst: 0 },
            Instruction::LoadConst { dst: 1, idx: 0 },
            Instruction::TailApply {
                func: 0,
                args: vec![4, 1],
            },
        ],
        vec![list],
        0,
    );
    let (closure, _) = closure_of(&mut state, object);
    let _ = call(&mut state, closure, &[]);
}

/// A body falls due where little is left of the native stack, which Cranelift
/// needs up to 96 KiB of for the longest one. It gets a segment of its own.
#[test]
fn a_body_is_compiled_where_the_native_stack_is_nearly_used_up() {
    /// Call `f` some 200 KiB below where a walk of code would change stacks,
    /// at 256 KiB from the end.
    #[inline(never)]
    fn far_down(left: usize, f: &mut dyn FnMut()) {
        let used = std::hint::black_box([0u8; 1024]);
        match left {
            0 => f(),
            _ if patina_core::walk::has_stack_room() => far_down(left, f),
            _ => far_down(left - 1, f),
        }
        std::hint::black_box(&used);
    }
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    let mut instructions = vec![Instruction::Move { dst: 1, src: 0 }; 499];
    instructions.push(Instruction::Return { val: 1 });
    let (_, code) = closure_of(&mut state, body(instructions, vec![], 0));
    // `has_stack_room` knows the stack's end once this has read it.
    patina_core::walk::ensure_sufficient_stack(|| ());
    assert!(patina_core::walk::has_stack_room());
    far_down(190, &mut || {
        (state.jit.as_mut().unwrap()).compile(
            &state.heap.borrow(),
            &state.primitive_registry,
            code,
        );
    });
    assert_ne!(code.tier.entry(), 0);
}
