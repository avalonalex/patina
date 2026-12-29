//! `PATINA_GC_ZEAL=entry` collects at every outermost safe point, allocation
//! or not, on both backends (#625), and so does `PATINA_GC_ZEAL=major`, with
//! the verifier on (Q-Z1 (b) on #1053).
//!
//! Zeal's threshold is 0, so the collection that lowers the pending flag
//! raises it again, and the next safe point collects too. A mode that had
//! decayed into one paced by what a program allocates would still collect a
//! great deal on any ordinary program; the control here is a loop that
//! allocates nothing, which only a mode that counts safe points collects in.
//! Stress is one since 5e.4 (#1057), when it left counting allocations for
//! counting polls: the loop holds it to its interval.
//!
//! The zeal lane (`scripts/run_gc_zeal.sh`) checks that each of its runs
//! collected, which a decayed mode, or a binary that ignored the variable,
//! would pass. So it runs this loop on its own binary before it starts, with
//! no GC variable as the control in place of stress 1; keep `SPIN` and the
//! script's probe the same program.

mod common;

use common::{BOTH_BACKENDS, patina_command};
use tempfile::TempDir;

/// Iterations of a loop that allocates nothing: fixnum arithmetic and a self
/// tail call. Each iteration passes at least one safe point: on the VM the
/// tail call's entry (#700), on the tree-walker each of its several steps.
const ITERATIONS: u64 = 1000;

/// Write the collections the loop ran through, measured by `gc-stats` before
/// and after it.
const SPIN: &str = "(import (scheme base) (scheme write) (patina debug))
(define (spin n) (if (> n 0) (spin (- n 1))))
(define (collections) (cdr (assq 'collections (gc-stats))))
(define before (collections))
(spin 1000)
(define after (collections))
(write (- after before))
(newline)
";

/// The collections the loop ran through under `mode`.
fn collections_during_the_loop(backend: &[&str], mode: (&str, &str)) -> u64 {
    collections_written_by(backend, mode, SPIN)
}

/// The count that `program` writes, run under `mode` on the backend that
/// `backend` selects. Every GC variable is cleared first, since zeal wins
/// over stress and stress over `PATINA_GC=0`.
fn collections_written_by(backend: &[&str], mode: (&str, &str), program: &str) -> u64 {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("program.scm"), program).unwrap();
    let mut args = backend.to_vec();
    args.push("program.scm");
    let output = patina_command(dir.path(), &args, &[])
        .env_remove("PATINA_GC")
        .env_remove("PATINA_GC_STRESS")
        .env_remove("PATINA_GC_ZEAL")
        .env(mode.0, mode.1)
        .output()
        .expect("spawn patina");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "patina {args:?} under {}={} failed\nstdout: {stdout}\nstderr: {}",
        mode.0,
        mode.1,
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("not a count: {stdout:?}"))
}

#[test]
fn zeal_collects_in_a_loop_that_allocates_nothing() {
    for backend in BOTH_BACKENDS {
        let zeal = collections_during_the_loop(backend, ("PATINA_GC_ZEAL", "entry"));
        assert!(
            zeal >= ITERATIONS,
            "{backend:?}: {zeal} collections under zeal across {ITERATIONS} iterations"
        );
        // `major` is `entry`'s trigger with the verifier on, which reads the
        // stale-reference checks: a debug build's binary has them.
        if cfg!(debug_assertions) {
            let major = collections_during_the_loop(backend, ("PATINA_GC_ZEAL", "major"));
            assert!(
                major >= ITERATIONS,
                "{backend:?}: {major} collections under zeal-major across {ITERATIONS} iterations"
            );
        }
        // The loop really allocates nothing: the default trigger, which
        // counts bytes, never collects in it.
        let default = collections_during_the_loop(backend, ("PATINA_GC", "1"));
        assert_eq!(default, 0, "{backend:?}: the loop allocates");
    }
}

/// `PATINA_GC_STRESS=n` collects at every `n`th poll (5e.4, #1057): at 1
/// where zeal does, and at 7 a seventh as often, in a loop that allocates
/// nothing.
#[test]
fn stress_collects_at_every_nth_poll() {
    for backend in BOTH_BACKENDS {
        let zeal = collections_during_the_loop(backend, ("PATINA_GC_ZEAL", "entry"));
        let every = collections_during_the_loop(backend, ("PATINA_GC_STRESS", "1"));
        assert_eq!(every, zeal, "{backend:?}: at an interval of 1");
        let seventh = collections_during_the_loop(backend, ("PATINA_GC_STRESS", "7"));
        assert!(
            seventh.abs_diff(zeal / 7) <= 1,
            "{backend:?}: {seventh} collections at 7, {zeal} at 1"
        );
    }
}

/// At an interval of 1 stress collects at every point zeal does, a poll
/// outside every loop included: where a library's load ends at the top level
/// (point B, #677).
#[test]
fn stress_at_one_collects_where_zeal_does_as_libraries_load() {
    const IMPORTS: &str = "(import (scheme base) (scheme write) (patina debug))
(define before (cdr (assq 'collections (gc-stats))))
(import (scheme list))
(import (scheme char))
(write (- (cdr (assq 'collections (gc-stats))) before))
";
    for backend in BOTH_BACKENDS {
        let zeal = collections_written_by(backend, ("PATINA_GC_ZEAL", "entry"), IMPORTS);
        let stress = collections_written_by(backend, ("PATINA_GC_STRESS", "1"), IMPORTS);
        assert!(zeal > 0, "{backend:?}: nothing collected in the loads");
        assert_eq!(stress, zeal, "{backend:?}");
    }
}

/// A zeal mode today's collector does not have is refused, rather than run
/// as a torture lane that tortures nothing.
#[test]
fn an_unknown_zeal_mode_is_refused() {
    let dir = TempDir::new().unwrap();
    for backend in BOTH_BACKENDS {
        let mut args = backend.to_vec();
        args.extend(["-p", "(+ 1 2)"]);
        let output = patina_command(dir.path(), &args, &[("PATINA_GC_ZEAL", "minor")])
            .output()
            .expect("spawn patina");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{backend:?} accepted zeal=minor");
        assert!(
            stderr.contains("PATINA_GC_ZEAL=minor")
                && stderr.contains("`entry`")
                && stderr.contains("`major`"),
            "{backend:?}: {stderr}"
        );
    }
}

/// The verifier's variables (5a.9 on #1053) take `1` and `0`; any other
/// value is refused, as an unknown zeal mode is, and so is either one in a
/// build without the stale-reference checks, which the verifier reads. A
/// debug build's binary has them, and runs a program under either clean.
#[test]
fn the_verifier_variables_take_one_and_zero() {
    let dir = TempDir::new().unwrap();
    for backend in BOTH_BACKENDS {
        let mut args = backend.to_vec();
        args.extend(["-p", "(+ 1 2)"]);
        for var in ["PATINA_GC_VERIFY", "PATINA_GC_VERIFY_ROOTS"] {
            for value in ["yes", "true", "2"] {
                let output = patina_command(dir.path(), &args, &[(var, value)])
                    .output()
                    .expect("spawn patina");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(
                    !output.status.success(),
                    "{backend:?} accepted {var}={value}"
                );
                assert!(
                    stderr.contains(&format!("{var}={value}:")),
                    "{backend:?}: {stderr}"
                );
            }
            // Stress collects while the libraries load, so the verifier
            // walks the heap many times over.
            for value in ["1", "0"] {
                let output = patina_command(
                    dir.path(),
                    &args,
                    &[(var, value), ("PATINA_GC_STRESS", "16")],
                )
                .output()
                .expect("spawn patina");
                let stderr = String::from_utf8_lossy(&output.stderr);
                if cfg!(debug_assertions) || value == "0" {
                    assert!(
                        output.status.success(),
                        "{backend:?} {var}={value}: {stderr}"
                    );
                    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "3");
                } else {
                    assert!(
                        stderr.contains("stale-reference checks"),
                        "{backend:?} {var}={value}: {stderr}"
                    );
                }
            }
        }
    }
}

/// So is a `PATINA_GC` value that names no mode, alone or beside a mode that
/// wins over it (#1053): a lane that asks for a mode this build does not
/// have must not run as a collecting one. `0`, `null`, `1` and the empty
/// string are the values it takes; `null` beside zeal or stress is refused
/// too, since the two ask for opposites.
#[test]
fn an_unknown_gc_value_is_refused() {
    let dir = TempDir::new().unwrap();
    for backend in BOTH_BACKENDS {
        let mut args = backend.to_vec();
        args.extend(["-p", "(+ 1 2)"]);
        let run = |env: &[(&str, &str)]| {
            let mut command = patina_command(dir.path(), &args, &[]);
            for var in ["PATINA_GC", "PATINA_GC_STRESS", "PATINA_GC_ZEAL"] {
                command.env_remove(var);
            }
            command.envs(env.iter().copied());
            let output = command.output().expect("spawn patina");
            (
                output.status.success(),
                String::from_utf8_lossy(&output.stdout).trim().to_string(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )
        };
        for value in ["bogus", "off", "00", " 0", "Null", "nul"] {
            for beside in [
                &[][..],
                &[("PATINA_GC_STRESS", "1")],
                &[("PATINA_GC_ZEAL", "entry")],
            ] {
                let mut env = vec![("PATINA_GC", value)];
                env.extend_from_slice(beside);
                let (ok, _, stderr) = run(&env);
                assert!(!ok, "{backend:?} accepted {env:?}");
                assert!(
                    stderr.contains(&format!("PATINA_GC={value}:")) && stderr.contains("`0`"),
                    "{backend:?} under {env:?}: {stderr}"
                );
            }
        }
        for beside in [("PATINA_GC_STRESS", "1"), ("PATINA_GC_ZEAL", "entry")] {
            let (ok, _, stderr) = run(&[("PATINA_GC", "null"), beside]);
            assert!(!ok, "{backend:?} accepted null with {beside:?}");
            assert!(
                stderr.contains(&format!("PATINA_GC=null with {}={}", beside.0, beside.1)),
                "{backend:?} under null with {beside:?}: {stderr}"
            );
        }
        for value in ["0", "null", "1", ""] {
            let (ok, stdout, stderr) = run(&[("PATINA_GC", value)]);
            assert!(ok, "{backend:?} refused PATINA_GC={value:?}: {stderr}");
            assert_eq!(stdout, "3", "{backend:?} under PATINA_GC={value:?}");
        }
    }
}

/// Allocate about 16 MiB, past the adaptive default's 8 MiB floor, keeping
/// none of it; then ask for a collection at the top level, and once more in a
/// library that an `import` loads for `eval`, on a nested loop, which posts its
/// collection for the outermost loop's next safe point.
/// Writes the collections the whole program ran.
const CHURN: &str = "(import (scheme base) (scheme write) (scheme file) (scheme eval)
        (scheme repl) (patina debug))
(call-with-output-file \"asks.sld\"
  (lambda (port)
    (write '(define-library (asks)
              (import (scheme base) (patina debug))
              (export)
              (begin (gc)))
           port)))
(define (churn n) (when (> n 0) (make-vector 100 n) (churn (- n 1))))
(churn 20000)
(gc)
(eval '(import (asks)) (interaction-environment))
(write (cdr (assq 'collections (gc-stats))))
(newline)
";

/// The collections the program ran under `mode`.
fn churn_under(backend: &[&str], mode: &[(&str, &str)]) -> String {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("churn.scm"), CHURN).unwrap();
    let mut args = backend.to_vec();
    args.push("churn.scm");
    let mut command = patina_command(dir.path(), &args, &[]);
    for var in ["PATINA_GC", "PATINA_GC_STRESS", "PATINA_GC_ZEAL"] {
        command.env_remove(var);
    }
    let output = command
        .envs(mode.iter().copied())
        .output()
        .expect("spawn patina");
    assert!(
        output.status.success(),
        "{backend:?} under {mode:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// `PATINA_GC=null` never collects (`PRD/GC_PRD.md` §16, 5a.9 on #1053):
/// not on the adaptive threshold, which the churn crosses, not at `(gc)`,
/// and not at the safe point a nested loop's `(gc)` posted for. The same
/// program collects under the default, and at both `(gc)`s under
/// `PATINA_GC=0`, so the counts are not vacuous.
#[test]
fn null_never_collects_not_even_at_gc() {
    for backend in BOTH_BACKENDS {
        assert_eq!(
            churn_under(backend, &[("PATINA_GC", "null")]),
            "0",
            "{backend:?}"
        );
        // `PATINA_GC=0` collects only at the two `(gc)`s.
        assert_eq!(
            churn_under(backend, &[("PATINA_GC", "0")]),
            "2",
            "{backend:?}"
        );
        // The default collects on the way, and at `(gc)`.
        let default = churn_under(backend, &[]);
        let count: u64 = default
            .parse()
            .unwrap_or_else(|_| panic!("{backend:?}: {default}"));
        assert!(count >= 3, "{backend:?}: {default}");
    }
}
