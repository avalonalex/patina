//! Fragments made by hand: what the entry function passes and answers, how one
//! goes on to another, and what a failure leaves.

use super::super::code_memory::{CodeMemory, PAGE};
use super::super::enter::{Entry, Left};
use super::*;
use cranelift_codegen::ir::condcodes::IntCC;
use patina_core::ValueSlot;
use patina_core::tagged_value::TaggedValue;

/// A compiler, unless the tier is not for this machine, as on an Intel Mac.
fn compiler() -> Option<Compiler> {
    let compiler = Compiler::new();
    assert_eq!(compiler.is_some(), SUPPORTED);
    compiler
}

/// Run the fragment at `code` with no machine: none here reads its words.
fn run(code: usize, frame: &[ValueSlot], word: TaggedValue) -> Left {
    let entry = Entry::get().expect("the tier runs where there is a compiler");
    // SAFETY: each test passes an address its own `CodeMemory` gave it, which
    // is still there, and a frame with the slots that its fragments use.
    unsafe { entry.enter(code, std::ptr::null(), frame.as_ptr(), word) }
}

/// A fragment that answers `exit` and the frame it was given.
fn exits(compiler: &mut Compiler, start: usize, exit: i64) -> Fragment {
    (compiler.function(start, Compiler::signature(), |b, params| {
        let exit = b.ins().iconst(I64, exit);
        b.ins().return_(&[exit, params[1]]);
    }))
    .expect("a fragment")
}

fn fixnum(n: i64) -> TaggedValue {
    TaggedValue::fixnum(n)
}

#[test]
fn a_fragment_answers_its_exit_and_its_frame() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let exit = (7 << 32) | 12;
    let code = exits(&mut compiler, 0, exit);
    let mut memory = CodeMemory::new(1).unwrap();
    let at = memory.add(vec![code]).unwrap();
    let frame = [ValueSlot::new(fixnum(1))];
    let left = run(at[0], &frame, fixnum(2));
    assert_eq!(left.pc, exit as usize);
    assert_eq!(left.frame, frame.as_ptr());
}

#[test]
fn a_fragment_reads_and_writes_the_frame_and_the_word() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let code = compiler.function(0, Compiler::signature(), |b, params| {
        let (frame, word) = (params[1], params[2]);
        let flags = MemFlagsData::trusted();
        let first = b.ins().load(I64, flags, frame, 0);
        b.ins().store(flags, first, frame, 8);
        b.ins().store(flags, word, frame, 0);
        let next = b.ins().iadd_imm_s(frame, 8);
        b.ins().return_(&[word, next]);
    });
    let mut memory = CodeMemory::new(1).unwrap();
    let at = memory.add(vec![code.unwrap()]).unwrap();
    let frame = [1, 2, 3].map(|n| ValueSlot::new(fixnum(n)));
    let left = run(at[0], &frame, fixnum(9));
    assert_eq!(frame.each_ref().map(ValueSlot::get), [9, 1, 3].map(fixnum));
    assert_eq!(left.pc, fixnum(9).raw() as usize);
    assert_eq!(left.frame, &frame[1] as *const ValueSlot);
}

/// Two fragments that jump to each other ten million times: were a jump to
/// leave anything on the native stack, no stack would hold it.
#[test]
fn fragments_go_on_to_each_other_by_jumps() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let mut one = |start: usize, other: usize| {
        compiler.function(start, Compiler::signature(), |b, params| {
            let (done, on) = (b.create_block(), b.create_block());
            let over = b.ins().icmp_imm_s(IntCC::Equal, params[2], 0);
            b.ins().brif(over, done, &[], on, &[]);
            b.switch_to_block(on);
            let left = b.ins().iadd_imm_s(params[2], -8);
            let signature = b.import_signature(Compiler::signature());
            let other = Compiler::address_of(b, signature, other);
            (b.ins()).return_call_indirect(signature, other, &[params[0], params[1], left]);
            b.switch_to_block(done);
            let exit = b.ins().iconst(I64, start as i64);
            b.ins().return_(&[exit, params[1]]);
        })
    };
    let fragments = vec![one(3, 8).unwrap(), one(8, 3).unwrap()];
    assert_eq!(fragments[0].addresses.len(), 1);
    assert_eq!(fragments[0].addresses[0].1, 8);
    let mut memory = CodeMemory::new(1).unwrap();
    let at = memory.add(fragments).unwrap();
    let frame = [ValueSlot::new(fixnum(0))];
    assert_eq!(run(at[0], &frame, fixnum(10_000_000)).pc, 3);
    assert_eq!(run(at[0], &frame, fixnum(9_999_999)).pc, 8);
}

/// Code is added to the page that holds what runs already, and past it, and all
/// of it runs afterwards. Memory that is full refuses, and keeps what it has.
#[test]
fn memory_takes_code_until_it_is_full() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let mut memory = CodeMemory::new(1).unwrap();
    let frame = [ValueSlot::new(fixnum(0))];
    let mut places = Vec::new();
    loop {
        let n = places.len();
        let mut fragment = exits(&mut compiler, 0, n as i64);
        // Large, so that a few hundred fill it.
        fragment.bytes.resize(100, 0);
        let used = memory.used();
        let Some(at) = memory.add(vec![fragment]) else {
            assert_eq!(memory.used(), used);
            break;
        };
        assert!(memory.used() >= used + 100 && at[0] % 8 == 0);
        places.push(at[0]);
        assert_eq!(run(places[0], &frame, fixnum(0)).pc, 0);
        assert_eq!(run(at[0], &frame, fixnum(0)).pc, n);
    }
    assert!((PAGE / 128..=PAGE / 100).contains(&places.len()));
    for (n, &at) in places.iter().enumerate() {
        assert_eq!(run(at, &frame, fixnum(0)).pc, n);
    }
}

/// The system refuses pages after it has changed the one that holds what runs
/// already: that still runs, and code that fits in its page is still taken.
#[test]
fn a_refusal_half_way_leaves_what_is_there_running() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let mut memory = CodeMemory::new(2 * PAGE).unwrap();
    memory.refuse_past_the_first_page();
    let frame = [ValueSlot::new(fixnum(0))];
    let first = memory.add(vec![exits(&mut compiler, 0, 1)]).unwrap()[0];
    let used = memory.used();
    let mut large = exits(&mut compiler, 0, 2);
    large.bytes.resize(PAGE, 0);
    assert!(memory.add(vec![large]).is_none());
    assert_eq!(memory.used(), used);
    assert_eq!(run(first, &frame, fixnum(0)).pc, 1);
    let next = memory.add(vec![exits(&mut compiler, 0, 3)]).unwrap()[0];
    assert_eq!(run(next, &frame, fixnum(0)).pc, 3);
    assert_eq!(run(first, &frame, fixnum(0)).pc, 1);
}

/// A fragment that names one which is not there is not added.
#[test]
fn an_address_of_no_fragment_is_refused() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let mut fragment = exits(&mut compiler, 0, 0);
    fragment.addresses.push((0, 5));
    let mut memory = CodeMemory::new(1).unwrap();
    assert!(memory.add(vec![fragment]).is_none());
    assert_eq!(memory.used(), 0);
}

/// Cranelift fails by an error and by a panic, and a builder that is given up
/// halfway keeps its blocks: neither reaches the next function.
#[test]
fn a_failure_leaves_a_compiler_that_works() {
    let Some(mut compiler) = compiler() else {
        return;
    };
    let panicked = compiler.function(0, Compiler::signature(), |b, _| {
        b.create_block();
        panic!("given up");
    });
    assert_eq!(panicked.unwrap_err(), "a panic: given up");
    if cfg!(debug_assertions) {
        // One result where the signature has two, which the verifier finds.
        let wrong = compiler.function(0, Compiler::signature(), |b, params| {
            b.ins().return_(&params[..1]);
        });
        assert!(wrong.unwrap_err().contains("Verifier"));
    }
    let code = exits(&mut compiler, 0, 4);
    let mut memory = CodeMemory::new(1).unwrap();
    let at = memory.add(vec![code]).unwrap();
    let frame = [ValueSlot::new(fixnum(0))];
    assert_eq!(run(at[0], &frame, fixnum(0)).pc, 4);
}

/// Code is made for no heap that would need more of it: a write barrier, a
/// stop at a return, or another poll.
#[test]
fn a_heap_of_other_attributes_has_no_compiled_code() {
    let machine = crate::runtime::vm_state::VmState::on_a_fresh_heap();
    let today = machine.heap().borrow().gc_attrs();
    assert!(suits(&today));
    let limit_off = patina_core::Mutator::REG_LIMIT_OFFSET;
    let others = [
        GcAttrs {
            barrier: BarrierKind::Card {
                table_off: 0,
                shift: 9,
            },
            ..today
        },
        GcAttrs {
            initializing_stores_need_barrier: true,
            ..today
        },
        GcAttrs {
            watermark: WatermarkKind::ReturnBarrier {
                trampoline: 0,
                link_flag_bit: 1,
                stride: 8,
            },
            ..today
        },
        GcAttrs {
            poll: PollKind::Tick {
                ticks_off: 0,
                limit_off,
            },
            ..today
        },
    ];
    for other in others {
        assert!(!suits(&other), "{other:?}");
    }
}
