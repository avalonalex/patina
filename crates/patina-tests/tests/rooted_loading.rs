//! A library's load collects, on both backends (#677).
//!
//! No library load collected while it ran: `ParsedLibrary` held its unrun
//! body under a holder's guard, the environment being built was reachable
//! from no root until the library was registered, and the VM's globals swap
//! held the environment it set aside the same way. Now the registry's
//! loading stack roots each load's environment and the body forms it has not
//! yet run, and the VM's load leaves the machine's globals the program's
//! environment, which the machine traces (#823). A load the backend runs at
//! its top level, outermost, collects
//! inside its body forms (point D) and where a library's load ends (point B),
//! which also lets a run of `define-library` forms collect (#614's program
//! 2). A load under a guard, such as one a running program asks for, still
//! defers.
//!
//! A program's bare `import` was such a load: every library it pulled in
//! loaded inside the expansion's guard, 276 MiB for #658's 25 libraries
//! before a collection could run. The backends now load it themselves, from
//! their top level (`patina_frontend::top_level_import_sets`), so it
//! collects like the rest; an `import` met inside a form still loads under
//! the guard (point C).

mod common;
use common::{tree_walker_interpreter, vm_interpreter};
use patina_interpreter::{Backend, Interpreter};

fn collections<B: Backend>(interp: &Interpreter<B>) -> u64 {
    interp.gc_stats().collections
}

/// Collections while `program` is evaluated.
fn collected_during<B: Backend>(interp: &Interpreter<B>, program: &str) -> u64 {
    let before = collections(interp);
    interp.eval_program_owned(program).unwrap();
    collections(interp) - before
}

/// #614's program 2, without the body: a run of `define-library` forms and
/// nothing else, so no code runs that could poll, and only point B can
/// collect. On `main` the first collection waited for the first ordinary
/// form after the run.
#[test]
fn a_run_of_define_library_forms_collects() {
    let program = "(define-library (rooted steady) (import (scheme base)))\n".repeat(400);
    let vm = collected_during(&vm_interpreter(), &program);
    let tree_walker = collected_during(&tree_walker_interpreter(), &program);
    assert!(
        vm > 0 && tree_walker > 0,
        "collections during the run: VM {vm}, tree-walker {tree_walker}"
    );
}

/// A library whose body collects partway through: `early` is bound in the
/// library's environment before the collection, and `later` is a body form
/// not yet run when it happens. Each is rooted by the load's registry entry
/// alone.
const COLLECTING_LIBRARY: &str = "(define-library (rooted collecting)
  (export early later)
  (import (scheme base) (patina debug))
  (begin
    (define early (list 'early (vector 1 2 3) \"early\"))
    (gc)
    (define later '(later #(4 5 6) \"later\"))))";

/// Collections during the library's load, then `early`, `later` and a global
/// the program bound before it, read back. The global environment is the
/// machine's `globals` while the body runs, on the VM as after it (#823).
fn collecting_body<B: Backend>(interp: Interpreter<B>) -> (u64, String) {
    interp
        .eval_program_owned("(define kept-global (list 'global (vector 7) \"global\"))")
        .unwrap();
    let during = collected_during(&interp, COLLECTING_LIBRARY);
    let value = interp
        .eval_program_owned("(import (rooted collecting)) (list early later kept-global)")
        .unwrap();
    (during, interp.display_tagged(&value))
}

#[test]
fn a_library_body_collects_while_it_loads() {
    let expected = "((early #(1 2 3) \"early\") (later #(4 5 6) \"later\") \
                    (global #(7) \"global\"))";
    let answers = [
        collecting_body(vm_interpreter()),
        collecting_body(tree_walker_interpreter()),
    ];
    assert!(
        answers.iter().all(|(during, _)| *during > 0),
        "collections during the load (VM, tree-walker): {answers:?}"
    );
    for value in answers.map(|(_, value)| value) {
        assert_eq!(value, expected);
    }
}

/// A library file whose body collects, imported by an inline library:
/// loading the importer loads the dependency first, and the dependency's
/// `(gc)` runs while the importer's environment holds only some of its
/// imports and none of its body has run.
const DEPENDENCY: &str = "(define-library (rooted dependency)
  (export made)
  (import (scheme base) (patina debug))
  (begin
    (define made (list 'made (vector 8 9)))
    (gc)))";

const IMPORTER: &str = "(define-library (rooted importer)
  (export both)
  (import (scheme base) (rooted dependency))
  (begin
    (define mine (list 'mine \"importer\"))
    (define both (list made mine))))";

fn collecting_dependency<B: Backend + SearchPath>(interp: Interpreter<B>) -> (u64, String) {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("rooted")).unwrap();
    std::fs::write(dir.path().join("rooted/dependency.sld"), DEPENDENCY).unwrap();
    interp.backend().add_search_path(dir.path().to_path_buf());
    let during = collected_during(&interp, IMPORTER);
    let value = interp
        .eval_program_owned("(import (rooted importer)) both")
        .unwrap();
    (during, interp.display_tagged(&value))
}

/// Both backends name the method alike, but not through `Backend`.
trait SearchPath {
    fn add_search_path(&self, path: std::path::PathBuf);
}

impl SearchPath for patina_vm::VmBackend {
    fn add_search_path(&self, path: std::path::PathBuf) {
        self.add_library_search_path(path);
    }
}

impl SearchPath for patina_interpreter::TreeWalker {
    fn add_search_path(&self, path: std::path::PathBuf) {
        self.add_library_search_path(path);
    }
}

#[test]
fn a_library_collects_while_its_dependency_loads() {
    let expected = "((made #(8 9)) (mine \"importer\"))";
    let answers = [
        collecting_dependency(vm_interpreter()),
        collecting_dependency(tree_walker_interpreter()),
    ];
    assert!(
        answers.iter().all(|(during, _)| *during > 0),
        "collections during the load (VM, tree-walker): {answers:?}"
    );
    for value in answers.map(|(_, value)| value) {
        assert_eq!(value, expected);
    }
}

/// A library file whose body collects, at a `(gc)`, and reports whether that
/// collection ran or was posted for later.
const OBSERVING_LIBRARY: &str = "(define-library (rooted observing)
  (export observed kept)
  (import (scheme base) (patina debug))
  (begin
    (define (stat name) (cdr (assq name (gc-stats))))
    (define kept (list 'kept (vector 1 2) \"kept\"))
    (define c (stat 'collections))
    (define d (stat 'deferred-collections))
    (gc)
    (define observed (list (< c (stat 'collections))
                           (- (stat 'deferred-collections) d)))))";

/// What the library observed of its `(gc)`, and `kept`, once `program` has
/// imported it.
fn observed_after<B: Backend + SearchPath>(interp: Interpreter<B>, program: &str) -> String {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("rooted")).unwrap();
    std::fs::write(dir.path().join("rooted/observing.sld"), OBSERVING_LIBRARY).unwrap();
    interp.backend().add_search_path(dir.path().to_path_buf());
    interp.eval_program_owned(program).unwrap();
    let value = interp.eval_program_owned("(list observed kept)").unwrap();
    interp.display_tagged(&value)
}

/// A bare `import` loads its library from the backend's top level, so the
/// library's `(gc)` collects at its call (#658). On `main` before #677 it was
/// posted and counted, `(#f 1)`.
#[test]
fn a_bare_import_loads_where_it_collects() {
    let program = "(import (rooted observing))";
    let expected = "((#t 0) (kept #(1 2) \"kept\"))";
    let answers = [
        observed_after(vm_interpreter(), program),
        observed_after(tree_walker_interpreter(), program),
    ];
    assert_eq!(answers, [expected, expected], "(VM, tree-walker)");
}

/// An `import` met inside a form, here a `begin`'s, still loads under the
/// expansion's guard (point C): the `(gc)` is posted and counted.
#[test]
fn an_import_inside_a_form_still_defers() {
    let program = "(begin (import (rooted observing)))";
    let expected = "((#f 1) (kept #(1 2) \"kept\"))";
    let answers = [
        observed_after(vm_interpreter(), program),
        observed_after(tree_walker_interpreter(), program),
    ];
    assert_eq!(answers, [expected, expected], "(VM, tree-walker)");
}

/// A library whose body loads `(rooted observing)` through `environment`,
/// for the tests of a load nested in another load.
const WRAPPING_LIBRARY: &str = "(define-library (rooted wrapping)
  (export inner)
  (import (scheme base) (scheme eval))
  (begin (define inner (environment '(rooted observing)))))";

/// What `(rooted observing)` observed of its `(gc)`, and `kept`, read through
/// the environment `program` leaves in `e`.
fn observed_through<B: Backend + SearchPath>(interp: Interpreter<B>, program: &str) -> String {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("rooted")).unwrap();
    std::fs::write(dir.path().join("rooted/observing.sld"), OBSERVING_LIBRARY).unwrap();
    std::fs::write(dir.path().join("rooted/wrapping.sld"), WRAPPING_LIBRARY).unwrap();
    interp.backend().add_search_path(dir.path().to_path_buf());
    interp.eval_program_owned(program).unwrap();
    let value = interp
        .eval_program_owned("(import (scheme eval)) (list (eval 'observed e) (eval 'kept e))")
        .unwrap();
    interp.display_tagged(&value)
}

/// The answers of the VM and the tree-walker to `program`.
fn observed_on_both(program: &str) -> [String; 2] {
    [
        observed_through(vm_interpreter(), program),
        observed_through(tree_walker_interpreter(), program),
    ]
}

/// The load an `environment` call starts on the VM runs in its load stub's
/// frame, whose `LoadLibraryAtCall` lends the dispatching loop's driver to
/// it (Q3 on #782, 4e.8b, #948): the library's `(gc)` collects at its call.
/// The tree-walker's load at a call stays deferred for good (the owner's
/// ruling of 2026-12-01 on #977's Q3): posted and counted.
#[test]
fn an_environment_load_collects_on_the_vm() {
    let program =
        "(import (scheme base) (scheme eval)) (define e (environment '(rooted observing)))";
    assert_eq!(
        observed_on_both(program),
        [
            "((#t 0) (kept #(1 2) \"kept\"))",
            "((#f 1) (kept #(1 2) \"kept\"))"
        ],
        "(VM, tree-walker)"
    );
}

/// The positive twin: an `environment` call in the body of a library a lent
/// load is running lends the driver again, and its load collects too.
#[test]
fn an_environment_load_inside_a_lent_load_collects_on_the_vm() {
    let program = "(import (scheme base) (scheme eval)) \
                   (define e (eval 'inner (environment '(rooted wrapping))))";
    assert_eq!(
        observed_on_both(program),
        [
            "((#t 0) (kept #(1 2) \"kept\"))",
            "((#f 1) (kept #(1 2) \"kept\"))"
        ],
        "(VM, tree-walker)"
    );
}

/// The negative twins: every other way a running program loads a library
/// stays deferred on both backends (#948). An `import` that `eval` runs
/// loads beneath the expansion's `NoGcScope::cross`; an `environment` call
/// from a comparator a Rust primitive calls back runs on a nested loop with
/// no driver, beneath the primitive's context, which has none to lend; and
/// one in the body of a library an `import` met inside a form loads (point
/// C) runs beneath the cross.
#[test]
fn every_other_load_a_program_asks_for_still_defers() {
    let deferred = "((#f 1) (kept #(1 2) \"kept\"))";
    for program in [
        "(import (scheme base) (scheme eval) (scheme repl)) (define e (interaction-environment)) \
         (eval '(import (rooted observing)) e)",
        "(import (scheme base) (scheme eval) (only (patina internal lists) member)) \
         (define e #f) \
         (member 1 (list 1) (lambda (x y) (set! e (environment '(rooted observing))) (= x y)))",
        "(import (scheme base) (scheme eval)) (begin (import (rooted wrapping))) (define e inner)",
    ] {
        assert_eq!(
            observed_on_both(program),
            [deferred, deferred],
            "(VM, tree-walker): {program}"
        );
    }
}

/// The form is recognized by what its head is bound to, never by its
/// spelling: a program's own `import`, a macro or a procedure, is expanded or
/// called as it was.
#[test]
fn a_programs_own_import_is_not_hoisted() {
    for (program, expected) in [
        (
            "(define-syntax import (syntax-rules () ((_ x ...) '(macro x ...)))) \
             (import (srfi 1))",
            "(macro (srfi 1))",
        ),
        (
            "(define (import . sets) (cons 'procedure sets)) (import 'a 'b)",
            "(procedure a b)",
        ),
    ] {
        for interp_answer in [
            answer(vm_interpreter(), program),
            answer(tree_walker_interpreter(), program),
        ] {
            assert_eq!(interp_answer, expected, "{program}");
        }
    }
}

fn answer<B: Backend>(interp: Interpreter<B>, program: &str) -> String {
    let value = interp.eval_program_owned(program).unwrap();
    interp.display_tagged(&value)
}
