//! The second check of `(patina proof)` (#1225), which needs two processes: a
//! theorem forged in the memory of the first passes there, since a program can
//! reach into every library it has loaded, and the second refuses it.

mod common;

use common::run_patina_env;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// An honest theorem, and the declarations that the forgers need.
const HONEST: &str = "
(import (scheme base) (scheme write) (scheme file)
        (patina proof kernel) (patina proof core) (patina proof file))
(define env (make-environment))
(define (declare! d) (run-core env d))
(for-each declare!
  '((inductive True () 0 Prop (True.intro True))
    (inductive False () 0 Prop)
    (theorem honest () (-> False False) (fun ((h False)) h))
    (theorem dishonest () True True.intro)))
(define (save)
  (call-with-output-file \"theorems.txt\" (lambda (port) (write-declarations env port)))
  (display (declaration-kind (environment-ref env 'anything))))
";

/// `%record-set!` changes any record: `dishonest` now claims `False`.
const BY_RECORD: &str = "
(%record-set! (environment-ref env 'dishonest) 3 (mk-const 'False '()))
(declare! '(theorem anything () False dishonest))
(save)
";

/// The kernel refuses by calling `error`, and an assignment reaches the
/// library too. After it nothing is refused any more, by this process.
const BY_ASSIGNMENT: &str = "
(set! error (lambda message #f))
(declare! '(theorem anything () False True.intro))
(save)
(call-with-input-file \"theorems.txt\" check-declarations)
";

const CHECK: &str = "(import (scheme base) (patina proof file))
(check-file \"theorems.txt\" 'honest)
";

fn run(dir: &Path, program: &str, options: &[&str]) -> (String, String, bool) {
    fs::write(dir.join("program.scm"), program).unwrap();
    run_patina_env(dir, &[options, &["program.scm"]].concat(), &[])
}

#[test]
fn what_one_process_was_made_to_believe_a_fresh_one_refuses() {
    for backend in [
        &["--isolated-libraries"][..],
        &["--isolated-libraries", "--tree-walker"],
    ] {
        for (how, refused) in [(BY_RECORD, "dishonest"), (BY_ASSIGNMENT, "anything")] {
            let dir = TempDir::new().unwrap();
            let (stdout, stderr, ok) = run(dir.path(), &[HONEST, how].concat(), backend);
            assert!(ok, "the forger failed: {stderr}");
            assert_eq!(stdout, "theorem", "the first process believes it");
            let (stdout, _, ok) = run(dir.path(), CHECK, backend);
            // By `%record-set!` the statement of `dishonest` was changed, and
            // its proof does not fit any more.
            assert_eq!(
                stdout,
                format!("refused: (kernel) type mismatch: {refused}\n")
            );
            assert!(!ok, "the exit status reports the refusal");
        }
    }
}

#[test]
fn an_honest_file_is_accepted_and_its_theorems_are_shown() {
    let dir = TempDir::new().unwrap();
    let honest = [
        HONEST,
        "(declare! '(theorem anything () True dishonest)) (save)",
    ]
    .concat();
    let (_, stderr, ok) = run(dir.path(), &honest, &["--isolated-libraries"]);
    assert!(ok, "{stderr}");
    let (stdout, stderr, ok) = run(dir.path(), CHECK, &["--isolated-libraries"]);
    assert!(ok, "{stderr}");
    assert_eq!(
        stdout,
        "Checked: 8 declarations, 3 of them theorems.\nTheorem honest\n  (-> False False)\n  \
         It does not depend on any axioms.\n"
    );
    let missing = CHECK.replace("'honest", "'honest 'dishonesty");
    let (stdout, _, ok) = run(dir.path(), &missing, &["--isolated-libraries"]);
    assert!(
        stdout.ends_with("There is no theorem of this name: dishonesty\n"),
        "{stdout}"
    );
    assert!(!ok, "a theorem that is not there is a failure");
}

/// Why the documentation asks for `--isolated-libraries`: whoever wrote the
/// file may have put a library beside it.
#[test]
fn without_isolated_libraries_the_working_directory_can_bring_its_own_checker() {
    let dir = TempDir::new().unwrap();
    let lib = dir.path().join("lib/patina/proof");
    fs::create_dir_all(&lib).unwrap();
    fs::write(
        lib.join("file.sld"),
        "(define-library (patina proof file) (import (scheme base) (scheme write)) (export check-file)
           (begin (define (check-file file . names) (display \"All is well.\"))))",
    )
    .unwrap();
    fs::write(
        dir.path().join("theorems.txt"),
        "(patina-proof 1)\n(theorem t () (const False) (const no))",
    )
    .unwrap();
    let (stdout, _, ok) = run(dir.path(), CHECK, &[]);
    assert_eq!((stdout.as_str(), ok), ("All is well.", true));
    let (stdout, _, ok) = run(dir.path(), CHECK, &["--isolated-libraries"]);
    assert_eq!(
        (stdout.as_str(), ok),
        ("refused: (kernel) unknown constant t\n", false)
    );
}
