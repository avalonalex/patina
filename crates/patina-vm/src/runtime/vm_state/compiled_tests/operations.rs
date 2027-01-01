//! The operations that compiled code does itself (#1441): that they answer what
//! the interpreter's do, for which operands it stays in compiled code, and that
//! a program that redefines one is seen.

use super::*;
use crate::jit::marks;
use crate::types::instruction::{ControlForm, TestOp, as_literal_operand};
use patina_core::{GC_CHECK, LinkTable, NamespaceView};
use std::rc::Rc;

/// The primitives with an instruction of their own, and two other globals.
const NAMES: [&str; 26] = [
    "+",
    "-",
    "*",
    "cons",
    "car",
    "cdr",
    "cadr",
    "cdadr",
    "caaddr",
    "not",
    "null?",
    "pair?",
    "vector?",
    "symbol?",
    "eq?",
    "zero?",
    "<",
    ">",
    "<=",
    ">=",
    "=",
    "vector-ref",
    "vector-set!",
    "cddr",
    "a-global",
    "unbound",
];
const OPERATIONS: usize = NAMES.len() - 2;

/// A machine whose globals are those, or `None` where the tier does not run.
fn machine_with_primitives() -> Option<VmState> {
    let mut state = machine(Mode::Eager)?;
    state.install_primitives();
    let list = (state.heap.borrow()).alloc_pair(fixnum(8), TaggedValue::NULL);
    let globals = NamespaceView::of(state.global_env());
    globals.define(&state.heap, "a-global", list);
    Some(state)
}

/// The instruction that does the primitive `name` on registers `a`, `b` and
/// `c`, with its answer in `dst`.
fn operation(state: &VmState, name: &str, [a, b, c]: [Reg; 3], dst: Reg) -> Instruction {
    let link = NAMES.iter().position(|&n| n == name).unwrap() as LinkIdx;
    let index = (state.primitive_registry).resolve_index(&format!("scheme.base/{name}"));
    let index =
        index.or_else(|| (state.primitive_registry).resolve_index(&format!("scheme.cxr/{name}")));
    let func_id = PrimitiveFnId(index.unwrap() as u32);
    macro_rules! make {
        ($kind:ident $($field:ident: $value:expr),*) => {
            Instruction::$kind { $($field: $value,)* dst, func_id, link }
        };
    }
    let test = match name {
        "+" => return make!(Add a: a, b: b),
        "-" => return make!(Sub a: a, b: b),
        "*" => return make!(Mul a: a, b: b),
        "cons" => return make!(Cons a: a, b: b),
        "car" => return make!(Car src: a),
        "cdr" => return make!(Cdr src: a),
        "cadr" => return make!(Cxr src: a, path: 0b110),
        "cddr" => return make!(Cxr src: a, path: 0b100),
        "cdadr" => return make!(Cxr src: a, path: 0b1010),
        "caaddr" => return make!(Cxr src: a, path: 0b11100),
        "vector-ref" => return make!(VectorRef v: a, i: b),
        "vector-set!" => return make!(VectorSet v: a, i: b, val: c),
        "not" => TestOp::Not,
        "null?" => TestOp::NullP,
        "pair?" => TestOp::PairP,
        "vector?" => TestOp::VectorP,
        "symbol?" => TestOp::SymbolP,
        "eq?" => TestOp::Eq,
        "zero?" => TestOp::ZeroP,
        "<" => TestOp::Lt,
        ">" => TestOp::Gt,
        "<=" => TestOp::Le,
        ">=" => TestOp::Ge,
        "=" => TestOp::NumEq,
        other => panic!("no instruction for {other}"),
    };
    make!(Test test: test, a: a, b: b)
}

/// `operation`, with the fixnum `n` in the place of register `b`.
fn with_literal(operation: Instruction, n: i64) -> Instruction {
    use Instruction::*;
    let imm = fixnum(n);
    macro_rules! make {
        ($kind:ident $a:ident, $dst:ident, $func_id:ident, $link:ident, $($field:ident: $value:expr),*) => {
            $kind { a: $a, dst: $dst, func_id: $func_id, link: $link, $($field: $value),* }
        };
    }
    #[rustfmt::skip]
    let made = match operation {
        Add { a, dst, func_id, link, .. } => make!(AddImm a, dst, func_id, link, imm: imm),
        Sub { a, dst, func_id, link, .. } => make!(SubImm a, dst, func_id, link, imm: imm),
        Test { test, a, dst, func_id, link, .. } => {
            let (test, b) = (test.with_literal().unwrap(), as_literal_operand(imm).unwrap());
            make!(Test a, dst, func_id, link, test: test, b: b)
        }
        other => other,
    };
    made
}

/// `test` and the branch on it, in one.
fn fused(test: Instruction, target: usize) -> Instruction {
    #[rustfmt::skip]
    let Instruction::Test { test, a, b, dst, func_id, link } = test else {
        panic!("{test:?} is no test");
    };
    #[rustfmt::skip]
    let fused = Instruction::TestJumpUnless { test, a, b, dst, target, func_id, link };
    fused
}

/// A procedure of six arguments, whose globals are `NAMES`.
fn procedure(instructions: Vec<Instruction>, constants: Vec<TaggedValue>) -> CodeObject {
    let mut object = body(instructions, constants, FREE);
    object.body.arity = Arity::Fixed(REGS);
    let names = NAMES.map(Rc::from);
    object.links = Rc::new(LinkTable::new(Box::new(names)));
    object
}

const LARGEST: i64 = (1 << 60) - 1;

impl Random {
    /// A value of `flavour`, mostly: 0 for fixnums, 1 for flonums, 2 for pairs,
    /// 3 for vectors with places in them, and any of these for 4. Made anew each
    /// time.
    fn value(&mut self, heap: &Heap, flavour: usize) -> TaggedValue {
        let flavour = match self.below(8) {
            0 => self.below(5),
            1 if flavour == 3 => 0,
            n if flavour == 4 => [1, 1, 1, 2, 2, 3, 0, 0][n],
            _ => flavour,
        };
        match flavour {
            0 => {
                let far = [LARGEST, -LARGEST - 1, 1 << 53, (1 << 53) + 1, 1 << 30];
                match self.below(6) {
                    0 => fixnum(far[self.below(5)]),
                    _ => fixnum(self.below(9) as i64 - 3),
                }
            }
            1 => {
                let numbers = [
                    0.5,
                    -2.25,
                    3.0,
                    1.0,
                    -1.0,
                    0.1,
                    0.0,
                    -0.0,
                    0.0,
                    -0.0,
                    1e70,
                    1e-70,
                    1e300,
                    f64::INFINITY,
                    f64::NAN,
                    5e-324,
                ];
                let n = self.below(numbers.len() + 8);
                heap.alloc_real(numbers[n % numbers.len()])
            }
            2 => {
                let mut list = [TaggedValue::NULL, fixnum(5)][self.below(4) / 3];
                for _ in 0..1 + self.below(4) {
                    let car = match self.below(3) {
                        0 => heap.alloc_pair(fixnum(1), TaggedValue::TRUE),
                        _ => heap.alloc_real(1.5),
                    };
                    list = heap.alloc_pair(car, list);
                }
                list
            }
            3 => {
                let elements: Vec<_> = (0..self.below(5))
                    .map(|n| match n % 2 {
                        0 => heap.alloc_real(n as f64 + 0.25),
                        _ => fixnum(n as i64),
                    })
                    .collect();
                heap.alloc_vector(elements)
            }
            _ => {
                let others = [TaggedValue::NULL, TaggedValue::FALSE, TaggedValue::TRUE];
                *(others.get(self.below(4))).unwrap_or(&heap.intern_symbol("a-symbol"))
            }
        }
    }

    /// A body of operations, mostly on what `flavour` has, that ends with all
    /// its registers in a list.
    fn operations(&mut self, state: &VmState, flavour: usize) -> CodeObject {
        // No vectors: the two runs share the constants.
        let constants: Vec<_> = (0..4)
            .map(|_| self.value(&state.heap.borrow(), flavour % 3))
            .filter(|value| !value.is_vector())
            .collect();
        let numbers = [
            "+", "-", "*", "+", "-", "*", "<", ">", "<=", ">=", "=", "zero?", "eq?",
        ];
        let pairs = [
            "cons", "car", "cdr", "cadr", "cddr", "cdadr", "caaddr", "pair?", "null?",
        ];
        let mixed = ["car", "vector-ref", "+", "*", "-", "<", "+", "cadr"];
        let vectors = ["vector-ref", "vector-ref", "vector-set!", "vector?", "+"];
        let mut instructions = Vec::new();
        let len = 4 + self.below(16);
        while instructions.len() < len {
            let [a, b, c, dst] = [(); 4].map(|()| self.below(REGS.into()) as Reg);
            let target = instructions.len() + 1 + self.below(len - instructions.len());
            let name = match (flavour, self.below(8)) {
                (_, 0) => NAMES[self.below(OPERATIONS)],
                (0 | 1, _) => numbers[self.below(numbers.len())],
                (2, _) => pairs[self.below(pairs.len())],
                (4, _) => mixed[self.below(mixed.len())],
                _ => vectors[self.below(vectors.len())],
            };
            let mut operation = operation(state, name, [a, b, c], dst);
            if self.below(3) == 0 && ["+", "-", "<", ">", "<=", ">=", "="].contains(&name) {
                let far = matches!(name, "+" | "-") && self.below(8) == 0;
                let n = if far {
                    LARGEST
                } else {
                    self.below(5) as i64 - 2
                };
                operation = with_literal(operation, n);
            }
            let next = match (self.below(16), operation) {
                (0, _) => Instruction::Move { dst, src: a },
                (1, _) => Instruction::LoadConst {
                    dst,
                    idx: self.below(constants.len()) as ConstIdx,
                },
                (2, _) => Instruction::LoadImmediate {
                    dst,
                    val: fixnum(1),
                },
                (3, _) => Instruction::LoadGlobal {
                    dst,
                    link: (OPERATIONS + self.below(9) / 8) as LinkIdx,
                },
                (4, _) => Instruction::JumpIf { cond: a, target },
                (_, test @ Instruction::Test { .. }) if self.below(3) != 0 => {
                    // With the `JumpUnless` that it always has after it.
                    let target = target + 1;
                    instructions.push(fused(test, target));
                    Instruction::JumpUnless { cond: dst, target }
                }
                (_, operation) => operation,
            };
            instructions.push(next);
        }
        // Where the last jumps may land, one past the end of the others too.
        instructions.push(Instruction::Nop);
        for reg in 1..REGS {
            instructions.push(operation(state, "cons", [reg, 0, 0], 0));
        }
        instructions.push(Instruction::Return { val: 0 });
        procedure(instructions, constants)
    }
}

/// Random bodies answer the same compiled and interpreted, an error among the
/// answers, and leave the same in the vectors they were given.
#[test]
fn compiled_operations_answer_as_the_interpreters_do() {
    let Some(mut state) = machine_with_primitives() else {
        return;
    };
    let (mut answers, mut errors) = (0, 0);
    let (first, times) = seeds();
    for seed in first..first + 6_000 * times {
        if seed % 1_000 == 0 {
            // Its memory for code is not full by then.
            state = machine_with_primitives().unwrap();
        }
        let flavour = seed as usize % 5;
        let object = Random(seed).operations(&state, flavour);
        let text = format!("seed {seed}: {:?}", object.body.instructions);
        let (closure, code) = closure_of(&mut state, object);
        let mut jit = state.jit.take();
        for round in 1..3 {
            let [compiled, interpreted] = [true, false].map(|compiled| {
                let mut random = Random(seed ^ round << 32);
                let args: Vec<_> = (0..REGS)
                    .map(|_| random.value(&state.heap.borrow(), flavour))
                    .collect();
                if compiled {
                    state.jit = jit.take();
                }
                let answer = call(&mut state, closure, &args);
                if compiled {
                    jit = state.jit.take();
                }
                match answer {
                    Ok(value) => Ok(shown(&state, value)),
                    Err(error) => Err(error.to_string()),
                }
            });
            assert_eq!(compiled, interpreted, "{text}");
            match compiled {
                Ok(_) => answers += 1,
                Err(_) => errors += 1,
            }
        }
        assert_ne!(code.tier.entry(), 0, "{text}");
        state.jit = jit;
    }
    // Neither is rare enough to have been missed.
    assert!(answers > 1_000 && errors > 1_000, "{answers}, {errors}");
}

fn shown(state: &VmState, value: TaggedValue) -> String {
    patina_core::format_tagged(value, &state.heap.borrow())
}

/// Run the compiled `code` on `args`, in the registers from 0 up, in a frame of
/// the test's own: the pc it leaves at, and register 5.
pub(super) fn enter(state: &VmState, code: CodeRef, args: &[TaggedValue]) -> (usize, TaggedValue) {
    let header = FRAME_HEADER_BYTES / 8;
    let frame: Vec<_> = (0..header + usize::from(REGS))
        .map(|at| ValueSlot::new(at.checked_sub(header).map_or(fixnum(7), |reg| args[reg])))
        .collect();
    // It returns to the interpreter, and a helper finds the machine.
    frame[0].set(fixnum(0));
    state
        .mutator
        .words()
        .set_machine((&raw const *state).cast());
    let jit = state.jit.as_ref().unwrap();
    assert_ne!(code.tier.entry(), 0);
    // SAFETY: the body's code, with a frame that has all its registers, and it
    // writes no other word. It reads no closure.
    let left = unsafe {
        let entry = code.tier.entry();
        jit.enter(entry, state.mutator.words(), frame.as_ptr(), fixnum(0))
    };
    (left.pc, frame[header + 5].get())
}

/// `operation` alone, on registers 0 to 2, compiled.
pub(super) fn compile_one(state: &mut VmState, operation: Instruction) -> CodeRef {
    let instructions = vec![operation, Instruction::Return { val: 5 }];
    let (_, code) = closure_of(state, procedure(instructions, vec![]));
    (state.jit.as_mut().unwrap()).compile(&state.heap.borrow(), &state.primitive_registry, code);
    code
}

/// For which operands each operation is done in compiled code, and for which
/// the interpreter does it.
#[test]
fn an_operation_leaves_for_what_it_does_not_have() {
    let Some(mut state) = machine_with_primitives() else {
        return;
    };
    let heap = state.heap.clone();
    let real = |f: f64| heap.borrow().alloc_real(f);
    let pair = |a, b| heap.borrow().alloc_pair(a, b);
    let vector = heap.borrow().alloc_vector([1, 2, 3].map(fixnum));
    let list = pair(
        fixnum(1),
        pair(pair(fixnum(2), fixnum(3)), TaggedValue::NULL),
    );
    let (one, two, null) = (fixnum(1), fixnum(2), TaggedValue::NULL);
    let (largest, least) = (fixnum(LARGEST), fixnum(-LARGEST - 1));
    // The operation, the literal of its right operand if it has one, its
    // operands, and its answer where compiled code has one.
    type Row<'a> = (&'a str, Option<i64>, &'a [TaggedValue], Option<&'a str>);
    let rows: &[Row] = &[
        ("+", None, &[one, two], Some("3")),
        ("+", None, &[largest, one], None),
        ("+", None, &[real(0.5), real(0.25)], Some("0.75")),
        ("+", None, &[real(0.5), one], None),
        ("+", None, &[one, real(0.5)], None),
        ("+", None, &[real(0.5), real(-0.5)], Some("0.0")),
        ("+", None, &[real(-0.0), real(-0.0)], Some("-0.0")),
        ("+", None, &[real(1e300), real(0.5)], None),
        ("+", None, &[null, one], None),
        ("+", Some(2), &[one], Some("3")),
        ("+", Some(LARGEST), &[one], None),
        ("+", Some(2), &[real(0.5)], Some("2.5")),
        (
            "+",
            Some(1 << 53),
            &[real(1.0)],
            Some("9.007199254740992e+15"),
        ),
        ("+", Some((1 << 53) + 1), &[real(1.0)], None),
        ("+", Some(1), &[null], None),
        ("-", None, &[one, two], Some("-1")),
        ("-", None, &[least, one], None),
        ("-", None, &[real(0.0), real(0.0)], Some("0.0")),
        ("-", Some(1), &[least], None),
        ("-", Some(1), &[real(0.5)], Some("-0.5")),
        ("*", None, &[fixnum(-3), two], Some("-6")),
        ("*", None, &[fixnum(1 << 30), fixnum(1 << 30)], None),
        ("*", None, &[least, fixnum(-1)], None),
        ("*", None, &[real(-1.5), real(0.0)], Some("-0.0")),
        ("*", None, &[real(1e60), real(1e60)], None),
        ("*", None, &[real(1e-60), real(1e-60)], None),
        ("zero?", None, &[real(-0.0)], Some("#t")),
        ("zero?", None, &[fixnum(0)], Some("#t")),
        ("zero?", None, &[real(f64::NAN)], None),
        ("<", None, &[fixnum(-1), one], Some("#t")),
        ("<", None, &[real(-0.0), real(0.0)], Some("#f")),
        ("<", None, &[one, real(1.5)], None),
        ("<", Some(2), &[real(1.5)], Some("#t")),
        (">", None, &[real(2.5), real(1.5)], Some("#t")),
        ("<=", None, &[one, one], Some("#t")),
        (">=", None, &[one, two], Some("#f")),
        ("=", None, &[real(0.0), real(-0.0)], Some("#t")),
        ("=", Some(1), &[one], Some("#t")),
        ("not", None, &[TaggedValue::FALSE], Some("#t")),
        ("null?", None, &[null], Some("#t")),
        ("pair?", None, &[list], Some("#t")),
        ("vector?", None, &[list], Some("#f")),
        ("symbol?", None, &[one], Some("#f")),
        ("eq?", None, &[list, list], Some("#t")),
        ("car", None, &[list], Some("1")),
        ("car", None, &[null], None),
        ("cdr", None, &[list], Some("((2 . 3))")),
        ("cdadr", None, &[list], Some("3")),
        ("cddr", None, &[list], Some("()")),
        ("caaddr", None, &[list], None),
        ("cons", None, &[one, two], Some("(1 . 2)")),
        ("vector-ref", None, &[vector, two], Some("3")),
        ("vector-ref", None, &[vector, fixnum(3)], None),
        ("vector-ref", None, &[vector, fixnum(-1)], None),
        ("vector-ref", None, &[vector, real(1.0)], None),
        ("vector-ref", None, &[list, one], None),
        ("vector-set!", None, &[vector, fixnum(3), one], None),
        ("vector-set!", None, &[vector, fixnum(0), list], Some("")),
    ];
    // What a cons takes its bytes from, which a new machine has none of.
    pair(one, one);
    for &(name, literal, operands, answer) in rows {
        let text = format!("{name} {literal:?} {operands:?}");
        let mut operation = operation(&state, name, [0, 1, 2], 5);
        if let Some(n) = literal {
            operation = with_literal(operation, n);
        }
        let code = compile_one(&mut state, operation);
        let mut args = [fixnum(7); REGS as usize];
        args[..operands.len()].copy_from_slice(operands);
        let (left, result) = enter(&state, code, &args);
        assert_eq!(left, usize::from(answer.is_some()), "{text}");
        match answer {
            Some("") => assert_eq!(result, TaggedValue::UNSPECIFIED, "{text}"),
            Some(answer) => assert_eq!(shown(&state, result), answer, "{text}"),
            None => assert_eq!(result, fixnum(7), "{text}"),
        }
    }
    assert_eq!(shown(&state, vector), "#((1 (2 . 3)) 2 3)");
    for (name, answer) in [("a-global", Some("(8)")), ("unbound", None)] {
        let link = NAMES.iter().position(|&n| n == name).unwrap() as LinkIdx;
        let code = compile_one(&mut state, Instruction::LoadGlobal { dst: 5, link });
        let (left, result) = enter(&state, code, &[fixnum(7); REGS as usize]);
        assert_eq!(left, usize::from(answer.is_some()), "{name}");
        assert_eq!(shown(&state, result), answer.unwrap_or("7"), "{name}");
    }
}

/// A program that gives a primitive's name another value is seen by the code
/// that has the primitive in line, for good, and by no other code. So for the
/// two control forms.
#[test]
fn compiled_code_sees_a_primitive_redefined() {
    let Some(mut state) = machine_with_primitives() else {
        return;
    };
    let codes = NAMES[..OPERATIONS].iter().map(|name| {
        let one = operation(&state, name, [0, 1, 2], 5);
        compile_one(&mut state, one)
    });
    let codes: Vec<_> = codes.collect();
    let mut seen = 0;
    for (link, (name, code)) in NAMES.iter().zip(codes).enumerate() {
        let mark = marks::of_body(&code);
        assert_eq!(mark.count_ones(), 1, "{name}");
        // `c…r` have one between them.
        assert!(seen & mark == 0 || ["cdadr", "caaddr", "cddr"].contains(name));
        let before = state.mutator.words().redefined();
        // A form sets the name, and sets it back.
        let old = (state.global_env().get(&state.heap, name)).expect("a primitive");
        for value in [fixnum(1), old] {
            let link = link as LinkIdx;
            let set = vec![
                Instruction::LoadConst { dst: 0, idx: 0 },
                Instruction::StoreGlobal { link, src: 0 },
                Instruction::Return { val: 0 },
            ];
            let mut form = procedure(set, vec![value]);
            (form.body.arity, form.body.num_free) = (Arity::Fixed(0), 0);
            let unit = load_in_globals(&mut state, form, Vec::new());
            #[expect(
                clippy::disallowed_methods,
                reason = "[test] a driver entry on a machine the test owns, whose marks it reads"
            )]
            execute(&mut state, unit).unwrap();
            assert_eq!(state.mutator.words().redefined(), before | mark, "{name}");
        }
        let (left, result) = enter(&state, code, &[fixnum(0); REGS as usize]);
        assert_eq!((left, result), (0, fixnum(0)), "{name}");
        // And one that would be made now is not.
        let one = operation(&state, name, [0, 1, 2], 5);
        assert_eq!(compile_one(&mut state, one).tier.entry(), 0, "{name}");
        seen |= mark;
    }
    for form in [ControlForm::CallWithValues, ControlForm::DynamicWind] {
        let before = state.mutator.words().redefined();
        let code = compile_one(
            &mut state,
            Instruction::JumpUnlessShadowed { form, target: 1 },
        );
        let args = [fixnum(0); REGS as usize];
        assert_eq!(enter(&state, code, &args).0, 1);
        state.mark_shadowed_control(form);
        assert_ne!(state.mutator.words().redefined(), before);
        assert_eq!(enter(&state, code, &args).0, 0);
    }
}

/// A macro over a name is seen by the code that reads or assigns the name, and
/// by the code that has in line the primitive it held, once the machine has
/// been told (#1624): each leaves for the interpreter, which reports it.
#[test]
fn compiled_code_sees_a_keyword() {
    let Some(mut state) = machine_with_primitives() else {
        return;
    };
    let keyword = (state.heap.borrow()).core_syntax(patina_core::ALL_CORE_FORMS[0]);
    let define = |state: &mut VmState, name: &str| {
        let env = Rc::clone(state.global_env());
        env.define(&state.heap, name, keyword);
        state.mark_hidden_primitives();
    };
    let args = [fixnum(0); REGS as usize];
    let link = NAMES.iter().position(|&n| n == "a-global").unwrap() as LinkIdx;
    let load = compile_one(&mut state, Instruction::LoadGlobal { dst: 5, link });
    let store = compile_one(&mut state, Instruction::StoreGlobal { link, src: 0 });
    let before = state.mutator.words().redefined();
    state
        .global_env()
        .define(&state.heap, "a-global", fixnum(1));
    assert_eq!(
        (enter(&state, load, &args).0, enter(&state, store, &args).0),
        (1, 1)
    );
    define(&mut state, "a-global");
    assert_eq!(
        (enter(&state, load, &args).0, enter(&state, store, &args).0),
        (0, 0)
    );
    assert_eq!(
        state.mutator.words().redefined(),
        before,
        "it held no primitive"
    );
    let codes = NAMES[..OPERATIONS].iter().map(|name| {
        let one = operation(&state, name, [0, 1, 2], 5);
        compile_one(&mut state, one)
    });
    for (name, code) in NAMES.iter().zip(codes.collect::<Vec<_>>()) {
        define(&mut state, name);
        let mark = marks::of_body(&code);
        assert_eq!(state.mutator.words().redefined() & mark, mark, "{name}");
        assert_eq!(enter(&state, code, &args), (0, fixnum(0)), "{name}");
    }
}

/// Code that has an object which has been freed leaves for the interpreter,
/// whose accessor panics at it, in a build that can tell.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "a plain build has no stamps")]
fn a_freed_object_is_the_interpreters() {
    let Some(mut state) = machine_with_primitives() else {
        return;
    };
    let one = fixnum(1);
    let pair = state.heap.borrow().alloc_pair(one, one);
    // SAFETY: a word is any bits. This one is the pair's with the stamp of one
    // that was in its place before, and only compiled code is given it.
    let stale = unsafe { std::mem::transmute::<u64, TaggedValue>(pair.raw() ^ 1 << 48) };
    let car = operation(&state, "car", [0, 1, 2], 5);
    let code = compile_one(&mut state, car);
    let mut args = [fixnum(7); REGS as usize];
    for (word, leaves_at) in [(pair, 1), (stale, 0)] {
        args[0] = word;
        assert_eq!(enter(&state, code, &args).0, leaves_at);
    }
}

/// Compiled code makes pairs until the buffer that it takes them from is full,
/// and then leaves for the interpreter, which gets another.
#[test]
#[cfg_attr(debug_assertions, ignore = "a helper makes a check build's pairs")]
fn a_full_buffer_is_the_interpreters() {
    let Some(mut state) = machine_with_primitives() else {
        return;
    };
    let cons = operation(&state, "cons", [0, 1, 2], 5);
    let code = compile_one(&mut state, cons);
    let args = [fixnum(1); REGS as usize];
    for _ in 0..3 {
        state.heap.borrow().alloc_pair(args[0], args[0]);
        let made = (0..10_000).take_while(|_| enter(&state, code, &args).0 == 1);
        // A buffer is of one block at the most, of 32 KiB.
        let made = made.count();
        assert!(made <= 2_048 || GC_CHECK, "{made}");
    }
}
