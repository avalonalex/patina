//! An error that nothing handles ends its form, and the after thunk of every
//! `dynamic-wind` open in it runs before the next form does (#776): so a
//! `parameterize` is undone, and a redirected port put back. The rules are
//! `patina_runtime::abandoned_form`'s.
//!
//! These run the binary, since what is at stake is the form after the error, and
//! only a session or `-k` runs one. `control_flow_matrix.rs` has no row for it:
//! each of its rows is one form that answers a value. Every case runs on both
//! backends.
//!
//! # The oracle
//!
//! Measured 2026-12-29 against chibi 0.12, Gauche 0.9.15 and Chez 10.4.1, as
//! sessions on standard input (`chibi-scheme`, `gosh -i`, `chez -q`), since each
//! ends a script at its first such error; and the first, third and fourth rows as
//! scripts too.
//!
//! | Case | chibi | Gauche | Chez |
//! |---|---|---|---|
//! | the after thunks run, innermost first, each under its own parameters | runs none | ✓ | ✓ |
//! | a parameter and a redirected port are put back | ✓ | ✓ | ✓ |
//! | an after thunk raises: the ones outside it still run | runs none | ✓ | ✓ |
//! | …and both errors are reported | the first | the last | ✓ |
//! | an after thunk escapes into its form: the form goes on from there | runs none | ✓ | ✓ |
//! | `exit` in an after thunk: the rest run, with its status | runs none | ✓ | ✓ |
//!
//! Gauche and Chez forget the first error where a thunk escapes or exits. Patina
//! reports it all the same, and its status is never a success then.

mod common;

use common::{BOTH_BACKENDS, run_with_deadline_status};

const PRELUDE: &str = "(import (scheme base) (scheme file) (scheme write) (scheme process-context))
(define p (make-parameter 'old))
(define (say . xs) (for-each display xs) (newline))\n";

/// What a run printed and how it ended.
#[derive(Debug)]
struct Ran {
    stdout: String,
    stderr: String,
    code: i32,
}

impl Ran {
    /// The program's own lines: a session's have its prompt in front of them, and
    /// its answers go to standard output with them.
    fn lines(&self) -> Vec<&str> {
        let lines = self.stdout.lines();
        let lines = lines.map(|line| line.rsplit("> ").next().unwrap_or(line));
        lines.filter(|line| line.starts_with("- ")).collect()
    }

    /// How many lines report `error`, not counting the source an error quotes.
    fn reports(&self, error: &str) -> usize {
        let lines = self.stdout.lines().chain(self.stderr.lines());
        lines
            .filter(|line| line.contains(error) && !line.contains(" | "))
            .count()
    }
}

/// Run `program` after the prelude in every way that carries on after an error:
/// a file and standard input under `-k`, and a session.
fn carrying_on(backend: &[&str], program: &str) -> Vec<(&'static str, Ran)> {
    let dir = tempfile::tempdir().unwrap();
    let program = format!("{PRELUDE}{program}");
    std::fs::write(dir.path().join("p.scm"), &program).unwrap();
    [
        ("-k file", vec!["-k", "p.scm"], None),
        ("-k stdin", vec!["-k"], Some(program.as_str())),
        ("-i", vec!["-i"], Some(program.as_str())),
    ]
    .into_iter()
    .map(|(way, flags, input)| (way, run(dir.path(), backend, &flags, input)))
    .collect()
}

fn run(dir: &std::path::Path, backend: &[&str], flags: &[&str], input: Option<&str>) -> Ran {
    let args = [backend, flags].concat();
    let (stdout, stderr, status) = run_with_deadline_status(dir, &args, input);
    let code = status
        .code()
        .unwrap_or_else(|| panic!("killed by a signal: {status}\n{stderr}"));
    Ran {
        stdout,
        stderr,
        code,
    }
}

/// `program` prints `expected`, whichever way it carries on, and reports each of
/// `errors`.
fn check(program: &str, expected: &[&str], errors: &[&str]) {
    for backend in BOTH_BACKENDS {
        for (way, ran) in carrying_on(backend, program) {
            assert_eq!(ran.lines(), expected, "{backend:?} {way}: {ran:?}");
            for error in errors {
                assert_eq!(
                    ran.reports(error),
                    1,
                    "{backend:?} {way}: `{error}` once in {ran:?}"
                );
            }
        }
    }
}

/// Gauche and Chez. A parameter alone, chibi too.
#[test]
fn the_after_thunks_run_before_the_next_form() {
    check(
        "(dynamic-wind
           (lambda () #f)
           (lambda ()
             (parameterize ((p 'new))
               (dynamic-wind
                 (lambda () #f)
                 (lambda () (error \"boom\"))
                 (lambda () (say \"- inner \" (p))))))
           (lambda () (say \"- outer \" (p))))
         (say \"- next \" (p))\n",
        &["- inner new", "- outer old", "- next old"],
        &["boom"],
    );
}

/// chibi, Gauche and Chez. Until #776 what later forms wrote went to the string
/// port, for good.
#[test]
fn a_redirected_port_is_put_back() {
    check(
        "(define s (open-output-string))
         (parameterize ((p 'new) (current-output-port s)) (display \"inside\") (car 5))
         (say \"- \" (p) \" \" (get-output-string s))\n",
        &["- old inside"],
        &["car expects a pair"],
    );
}

/// `with-output-to-file` closes its port in an after thunk. Gauche; Chez puts the
/// port back and leaves the file open.
#[test]
fn a_file_an_error_leaves_is_closed() {
    check(
        "(define saved #f)
         (with-output-to-file \"out.txt\"
           (lambda () (set! saved (current-output-port)) (display \"inside\") (car 5)))
         (say \"- after \" (output-port-open? saved) \" \"
              (call-with-input-file \"out.txt\" read-line))\n",
        &["- after #f inside"],
        &["car expects a pair"],
    );
}

/// Every error is reported, Chez's answer; the outer thunk runs in Gauche too.
#[test]
fn an_after_thunk_that_raises_stops_no_other() {
    check(
        "(dynamic-wind
           (lambda () #f)
           (lambda ()
             (dynamic-wind
               (lambda () #f)
               (lambda () (dynamic-wind (lambda () #f)
                                        (lambda () (error \"in the body\"))
                                        (lambda () (error \"in the first\"))))
               (lambda () (error \"in the second\"))))
           (lambda () (say \"- outer\")))
         (say \"- next\")\n",
        &["- outer", "- next"],
        &["in the body", "in the first", "in the second"],
    );
}

/// An after thunk runs under the handlers of its own `dynamic-wind` call, as on
/// any way out (R7RS 6.10): one that raises can be caught there, and the form
/// goes on from the `guard`. The error that abandoned it is reported still.
#[test]
fn an_after_thunk_can_be_caught_and_can_escape() {
    check(
        "(define caught #f)
         (define (body)
           (dynamic-wind (lambda () #f)
                         (lambda () (set! caught #t) (error \"boom\"))
                         (lambda () (raise 'inner))))
         (say \"- \" (guard (e ((eq? e 'inner) (list 'caught e))) (body)))
         (dynamic-wind
           (lambda () #f)
           (lambda ()
             (call-with-current-continuation
               (lambda (k)
                 (dynamic-wind (lambda () #f)
                               (lambda () (error \"escaped from\"))
                               (lambda () (k 1)))))
             (say \"- rest\"))
           (lambda () (say \"- outer\")))
         (say \"- next\")\n",
        &["- (caught inner)", "- rest", "- outer", "- next"],
        &["escaped from"],
    );
}

/// `exit` in an after thunk leaves the extents still open and ends the process
/// with its status, once the error has been reported, and never with a success.
/// Gauche and Chez end it so too, and do not report the error.
#[test]
fn an_exit_in_an_after_thunk_ends_the_process_after_the_report() {
    for (exit, code) in [("(exit 5)", 5), ("(exit)", 1), ("(map exit '(6))", 6)] {
        let program = format!(
            "(dynamic-wind
               (lambda () #f)
               (lambda () (dynamic-wind (lambda () #f) (lambda () (error \"boom\")) (lambda () {exit})))
               (lambda () (say \"- outer\")))
             (say \"- next\")\n"
        );
        check(&program, &["- outer"], &["boom"]);
        for backend in BOTH_BACKENDS {
            for (way, ran) in carrying_on(backend, &program) {
                assert_eq!(ran.code, code, "{backend:?} {way} {exit}: {ran:?}");
            }
        }
    }
}

/// A script that stops at its first error runs them too, before it ends. Gauche
/// and Chez.
#[test]
fn a_script_that_stops_runs_them_first() {
    let dir = tempfile::tempdir().unwrap();
    let program = "(dynamic-wind (lambda () #f) (lambda () (error \"boom\"))
                                 (lambda () (say \"- after\") (error \"bang\")))
                   (say \"- next\")\n";
    std::fs::write(dir.path().join("p.scm"), format!("{PRELUDE}{program}")).unwrap();
    for backend in BOTH_BACKENDS {
        let ran = run(dir.path(), backend, &["p.scm"], None);
        assert_eq!(ran.lines(), ["- after"], "{backend:?}: {ran:?}");
        assert_eq!(ran.code, 1, "{backend:?}: {ran:?}");
        let boom = ran.stderr.find("boom").expect("the first error");
        let bang = ran.stderr.find("bang").expect("the second error");
        assert!(boom < bang, "{backend:?}: in order: {ran:?}");
    }
}
