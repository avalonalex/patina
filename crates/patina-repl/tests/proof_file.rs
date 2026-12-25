//! The second check of `(patina proof)` (#1225), which needs two processes: a
//! theorem forged in the memory of the first passes there, since a program can
//! reach into every library it has loaded, and the second refuses it.
//!
//! And theorems that Lean itself proved (#1232), with the four numbers that the
//! shell gets for an answer.

mod common;

use common::{patina_command, repo_root, run_patina_env};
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

/// What Lean 4.38.0-rc2 printed for `Nat.add_comm` and for `funext`, with all that
/// they need. `scripts/proof/export.lean` made it; the terms are those of Lean's
/// own library, which is under the Apache License 2.0.
const ADD_COMM: &str = include_str!("fixtures/lean/Nat.add_comm.ndjson");
const FUNEXT: &str = include_str!("fixtures/lean/funext.ndjson");

/// The end of `scripts/proof/check_lean.scm` for a file of this text, and what it prints.
fn check_lean(text: &str, options: &[&str], names: &[&str]) -> (i32, String) {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("theorem.ndjson"), text).unwrap();
    let script = repo_root().join("scripts/proof/check_lean.scm");
    let arguments = [
        &["--isolated-libraries"],
        options,
        &[script.to_str().unwrap(), "theorem.ndjson"],
        names,
    ]
    .concat();
    let output = patina_command(dir.path(), &arguments, &[])
        .output()
        .unwrap();
    let said = String::from_utf8(output.stdout).unwrap();
    (output.status.code().unwrap(), said)
}

#[test]
fn theorems_that_lean_proved_are_accepted() {
    for backend in [&[][..], &["--tree-walker"]] {
        assert_eq!(
            check_lean(ADD_COMM, backend, &["Nat.add_comm"]).0,
            0,
            "{backend:?}"
        );
        let (code, said) = check_lean(FUNEXT, backend, &["funext"]);
        assert_eq!(code, 0, "{said}");
        assert!(
            said.contains("It depends on axioms:\n    Quot.sound "),
            "{said}"
        );
    }
    let (_, said) = check_lean(ADD_COMM, &[], &["Nat.add_comm"]);
    assert!(said.contains("It does not depend on any axioms."), "{said}");
}

/// One line is changed, in the statement, in the proof, in a number, and in what
/// Lean's kernel said of the numbers and of their recursor.
#[test]
fn and_with_one_line_changed_they_are_refused() {
    for (old, new) in [
        (
            r#"{"app":{"arg":669,"fn":829},"ie":830}"#,
            r#"{"app":{"arg":730,"fn":829},"ie":830}"#,
        ),
        (
            r#"{"app":{"arg":11,"fn":836},"ie":837}"#,
            r#"{"app":{"arg":4,"fn":836},"ie":837}"#,
        ),
        (r#""natVal":"1""#, r#""natVal":"2""#),
        (r#""nfields":1,"rhs":29"#, r#""nfields":1,"rhs":18"#),
        (
            r#""hasLargeElim":true,"hasProjections":false,"isImpredicative":false,"isK":false,"isRec":true"#,
            r#""hasLargeElim":true,"hasProjections":true,"isImpredicative":false,"isK":false,"isRec":true"#,
        ),
        (r#""type":832,"value":839"#, r#""type":832,"value":838"#),
    ] {
        assert!(ADD_COMM.contains(old), "{old}");
        let (code, said) = check_lean(&ADD_COMM.replacen(old, new, 1), &[], &[]);
        assert_eq!(code, 1, "{new}: {said}");
        assert!(said.starts_with("Rejected: "), "{said}");
    }
}

#[test]
fn what_nobody_knows_and_what_was_not_checked_have_numbers_of_their_own() {
    let newer = ADD_COMM.replacen("\"3.2.0\"", "\"3.3.0\"", 2);
    assert_eq!(
        check_lean(&newer, &[], &[]),
        (
            2,
            "Declined: another version of the format \"3.3.0\"\n".into()
        )
    );
    let dir = TempDir::new().unwrap();
    let script = repo_root().join("scripts/proof/check_lean.scm");
    for arguments in [&["missing.ndjson"][..], &[]] {
        let all = [
            &["--isolated-libraries", script.to_str().unwrap()],
            arguments,
        ]
        .concat();
        let output = patina_command(dir.path(), &all, &[]).output().unwrap();
        assert_eq!(output.status.code(), Some(3), "{arguments:?}");
    }
}
