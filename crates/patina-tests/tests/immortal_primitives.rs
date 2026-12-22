//! A running program makes no more immortal objects (GC stage 5c.5, #1055).
//!
//! A primitive procedure is immortal: no collection frees one, so the
//! immortal space holds only what the binary, its hosts and the libraries
//! bound (`PRD/GC_PRD.md` §7, M1). Three things a program does used to make a
//! fresh primitive each time, which the sweep gave back while primitives
//! were in the object arena: a form with a quasiquote, whose constructors
//! the compiler supplies; an abort to a prompt with no handler; and the two
//! environment procedures of R5RS, each call's namespace defining both
//! names. Each now shares one a name (`Heap::shared_primitive`), so a program
//! that repeats them forever holds no more than one that did each once.

mod common;

use common::{tree_walker_interpreter, vm_interpreter};
use patina_interpreter::{Backend, Interpreter};

const PRELUDE: &str = "(import (scheme base) (scheme eval) (scheme r5rs) (patina debug)
        (only (scheme base) call-with-continuation-prompt
              abort-current-continuation make-continuation-prompt-tag))
     (define env (environment '(scheme base)))
     (define tag (make-continuation-prompt-tag 'p))";

/// Each of the three, by a name for the report.
const REPEATED: &[(&str, &str)] = &[
    (
        "a quasiquote",
        "(eval '(let ((x 1) (l '(2 3))) `(a ,x ,@l #(,x ,@l) (b . ,x))) env)",
    ),
    (
        "an abort with no handler",
        "(call-with-continuation-prompt
           (lambda () (abort-current-continuation tag (lambda () 1)))
           tag)",
    ),
    ("null-environment", "(null-environment 5)"),
    ("scheme-report-environment", "(scheme-report-environment 5)"),
];

fn immortals<B: Backend>(interp: &Interpreter<B>) -> (usize, usize) {
    interp.backend().heap().borrow().immortal_counts()
}

fn repeats_make_no_more<B: Backend>(interp: Interpreter<B>) {
    interp.eval_program_owned(PRELUDE).unwrap();
    let start = immortals(&interp);
    assert!(start.0 > 100, "the libraries' primitives: {start:?}");
    let mut grew = Vec::new();
    for (what, form) in REPEATED {
        let run = |times: usize| {
            let program = format!("(do ((i 0 (+ i 1))) ((= i {times})) {form})\n{form}\n(gc)");
            interp.eval_program_owned(&program).unwrap();
        };
        // The first use may make its one, and load a library of its own.
        run(1);
        let once = immortals(&interp);
        run(50);
        let then = immortals(&interp);
        if then != once {
            grew.push(format!("{what}: {once:?} to {then:?}"));
        }
    }
    assert!(grew.is_empty(), "immortal objects grew: {grew:#?}");
}

#[test]
fn a_running_vm_program_makes_no_more_immortal_objects() {
    repeats_make_no_more(vm_interpreter());
}

#[test]
fn a_running_tree_walker_program_makes_no_more_immortal_objects() {
    repeats_make_no_more(tree_walker_interpreter());
}
