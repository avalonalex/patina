//! End-to-end tests for the `patina` binary's script-running surface
//! (Track L, L0): shebang lines, program-relative library resolution, and
//! the project-local `./.patina/lib/` dependency directory.
//!
//! The search-path tests spawn the real binary because the behaviour lives in
//! the CLI layer (`main.rs`) and in cwd-relative default search paths —
//! neither is reachable through the library API without changing process
//! state test-wide. The shebang test is a one-spawn acceptance smoke: the
//! mechanism is in the shared lexer and unit-tested there.

mod common;

use common::{
    BOTH_BACKENDS, expect_failure_on_both_backends, run_both_backends, run_patina, run_patina_env,
};
use std::fs;
use tempfile::TempDir;

/// #417 used to abort before touching a small file: the read limit became
/// the allocation size. Keep the large request in a child process so a
/// regression fails this test rather than aborting the entire Rust suite.
#[test]
#[cfg(target_pointer_width = "64")]
fn oversized_read_bytevector_reads_only_the_available_bytes() {
    let temp = TempDir::new().unwrap();
    let bytes: Vec<u8> = (0..10000).map(|i| (i % 250) as u8).collect();
    fs::write(temp.path().join("tenk.bin"), bytes).unwrap();
    fs::write(temp.path().join("empty.bin"), []).unwrap();
    fs::write(
        temp.path().join("read.scm"),
        include_str!("fixtures/oversized-read-bytevector.scm"),
    )
    .unwrap();
    for backend in BOTH_BACKENDS {
        let mut args = backend.to_vec();
        args.extend_from_slice(&["--isolated-libraries", "read.scm"]);
        let (stdout, stderr, status) = common::run_with_deadline_status(temp.path(), &args, None);
        assert!(status.success(), "{backend:?}: {status}\n{stderr}");
        assert_eq!(
            stdout.trim(),
            "(#u8() (10000 0 249) #t #u8())\n(#u8() empty #t #u8())",
            "{backend:?}: {stderr}"
        );
    }
}

#[test]
fn shebang_script_runs() {
    let temp = TempDir::new().unwrap();
    let script = temp.path().join("hello.scm");
    fs::write(
        &script,
        "#!/usr/bin/env patina\n(import (scheme base) (scheme write))\n(display (+ 40 2))\n(newline)\n",
    )
    .unwrap();

    // Shebang stripping is lexer-level and backend-independent; one spawn.
    let (stdout, stderr, ok) = run_patina(temp.path(), &[script.to_str().unwrap()]);
    assert!(ok, "shebang script failed\nstderr: {}", stderr);
    assert_eq!(stdout.trim(), "42");
}

#[test]
fn library_beside_script_resolves() {
    let temp = TempDir::new().unwrap();

    // A checked-out package: mylib.sld sits beside the program that uses it,
    // with no install step and no ./lib/ directory.
    fs::write(
        temp.path().join("mylib.sld"),
        r#"
        (define-library (mylib)
          (import (scheme base))
          (export answer)
          (begin (define answer 42)))
    "#,
    )
    .unwrap();
    let script = temp.path().join("prog.scm");
    fs::write(
        &script,
        "(import (scheme base) (scheme write) (mylib))\n(display answer)\n(newline)\n",
    )
    .unwrap();

    // Run from a *different* cwd so resolution must come from the script's
    // own directory, not from ./.
    let other_cwd = TempDir::new().unwrap();
    run_both_backends(other_cwd.path(), &[script.to_str().unwrap()], "42");
}

#[test]
fn project_local_patina_lib_resolves() {
    let temp = TempDir::new().unwrap();

    // A dependency dropped under ./.patina/lib/, the project-local directory
    // the future fetcher will populate.
    let dep_dir = temp.path().join(".patina").join("lib");
    fs::create_dir_all(&dep_dir).unwrap();
    fs::write(
        dep_dir.join("dep.sld"),
        r#"
        (define-library (dep)
          (import (scheme base))
          (export dep-value)
          (begin (define dep-value 7)))
    "#,
    )
    .unwrap();

    let script = temp.path().join("main.scm");
    fs::write(
        &script,
        "(import (scheme base) (scheme write) (dep))\n(display (* 6 dep-value))\n(newline)\n",
    )
    .unwrap();

    // cwd is the project directory; the script's own directory is excluded as
    // the resolution route by placing the dependency only under .patina/lib.
    run_both_backends(temp.path(), &["main.scm"], "42");
}

/// A library whose load fails is not left marked as loading: loading it again
/// reports the same failure, not a cycle through itself (#436). A `guard`
/// makes the second attempt reachable in one program, as fixing a typo and
/// importing again does at a REPL.
#[test]
fn a_library_that_failed_to_load_fails_the_same_way_again() {
    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("m");
    fs::create_dir(&lib_dir).unwrap();
    fs::write(
        lib_dir.join("broken.sld"),
        "(define-library (m broken)\n  (export x)\n  (import (scheme base))\n  (begin (define x (car 5))))\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("e.scm"),
        r#"(import (scheme base) (scheme write) (scheme eval))
(define (try)
  (guard (e (#t (if (error-object? e) (error-object-message e) e)))
    (environment '(m broken))
    'loaded))
(write (try)) (newline)
(write (try)) (newline)
"#,
    )
    .unwrap();

    for extra in BOTH_BACKENDS {
        let mut args = extra.to_vec();
        args.extend_from_slice(&["-A", ".", "e.scm"]);
        let (stdout, stderr, ok) = run_patina(temp.path(), &args);
        assert!(ok, "patina {args:?} failed\nstderr: {stderr}");
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 2, "patina {args:?}: {stdout}");
        assert!(lines[0].contains("car"), "patina {args:?}: {stdout}");
        assert_eq!(
            lines[0], lines[1],
            "patina {args:?}: the second attempt differs"
        );
    }
}

/// A library that cannot be found is reported with the directories that
/// were searched, the thing to fix (#436).
#[test]
fn a_missing_library_names_the_directories_searched() {
    let temp = TempDir::new().unwrap();
    let extra = temp.path().join("extra-libs");
    fs::create_dir(&extra).unwrap();
    fs::write(
        temp.path().join("main.scm"),
        "(import (scheme base) (no such lib))\n",
    )
    .unwrap();
    let extra_arg = extra.to_str().unwrap();
    expect_failure_on_both_backends(temp.path(), &["-A", extra_arg, "main.scm"], |stderr| {
        assert!(
            stderr.contains("Library (no such lib) not found; searched ")
                && stderr.contains(extra_arg),
            "stderr: {stderr}"
        );
    });
}

/// A binary that cannot find its own library says so before running
/// anything, with the directories searched and what to set — not an
/// unbound `display`, nor its `import` of `(scheme base)` reported as a cycle
/// through itself (#436).
#[test]
fn a_binary_without_its_library_says_so_up_front() {
    let temp = TempDir::new().unwrap();
    let bin_dir = temp.path().join("bin");
    fs::create_dir(&bin_dir).unwrap();
    let binary = bin_dir.join("patina");
    fs::copy(env!("CARGO_BIN_EXE_patina"), &binary).unwrap();
    fs::write(temp.path().join("q.scm"), "(display 1)\n").unwrap();
    fs::write(
        temp.path().join("p.scm"),
        "(import (scheme base) (scheme write))\n(display 1)\n",
    )
    .unwrap();

    for extra in BOTH_BACKENDS {
        for script in ["q.scm", "p.scm"] {
            let mut command = std::process::Command::new(&binary);
            command
                .args(extra.iter().copied().chain([script]))
                .env_remove("PATINA_LIBRARY_PATH")
                .env_remove("PATINA_HOME")
                .env_remove("PATINA_ISOLATED_LIBRARIES")
                .env("HOME", temp.path())
                .current_dir(temp.path());
            // #549: a sibling test's fork can briefly retain the copy's
            // writable descriptor, so Linux refuses exec with ETXTBSY until
            // that child execs. Retry only this launch error, for at most one
            // second; an actual child exit (including failure) is never retried.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            let output = loop {
                match command.output() {
                    Err(error)
                        if error.kind() == std::io::ErrorKind::ExecutableFileBusy
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    result => break result.expect("failed to launch copied patina binary"),
                }
            };
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success(),
                "{extra:?} {script}: ran\n{stdout}"
            );
            assert!(stdout.is_empty(), "{extra:?} {script}: ran\n{stdout}");
            assert!(
                stderr.contains("cannot load the base library")
                    && stderr.contains("Library (scheme base) not found; searched ")
                    && stderr.contains("PATINA_LIBRARY_PATH"),
                "{extra:?} {script}: {stderr}"
            );
        }
    }
}

/// A program's `only` import naming an identifier the library does not
/// export is an error on both backends, as chibi and Gauche report it; the
/// tree-walker kept what matched and ran on (#485).
#[test]
fn an_only_import_of_an_identifier_not_exported_is_an_error() {
    let temp = TempDir::new().unwrap();
    fs::write(
        temp.path().join("main.scm"),
        "(import (scheme base) (scheme write))\n(import (only (scheme char) nope))\n(write 'after)\n",
    )
    .unwrap();
    expect_failure_on_both_backends(temp.path(), &["main.scm"], |stderr| {
        assert!(
            stderr.contains("Identifier 'nope' not found in import set"),
            "stderr: {stderr}"
        );
    });
}

/// A `rename` of an identifier the set does not provide is an error on both
/// backends, in a program's imports and in a library's, as Gauche and Chez
/// report it and as Patina's `environment` already did (#489). The VM
/// accepted both and the tree-walker the first.
#[test]
fn a_rename_of_an_identifier_not_provided_is_an_error() {
    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("t");
    fs::create_dir(&lib_dir).unwrap();
    fs::write(
        lib_dir.join("renames.sld"),
        "(define-library (t renames) (import (scheme base) (rename (scheme char) (nope yes)))\n  (export v) (begin (define v 'ok)))\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("program.scm"),
        "(import (scheme base) (rename (scheme char) (nope yes)))\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("library.scm"),
        "(import (scheme base) (t renames))\n",
    )
    .unwrap();
    for script in ["program.scm", "library.scm"] {
        expect_failure_on_both_backends(temp.path(), &["-A", ".", script], |stderr| {
            assert!(
                stderr.contains("Identifier 'nope' not found for rename"),
                "{script}: {stderr}"
            );
        });
    }
}

/// A library cannot export the spelling relinking gives a template
/// identifier (#846, #837). Expanding `(probe a)`'s `peek` in `(probe b)`'s
/// body relinks `(probe a)`'s private `secret`: the identifier is given a
/// spelling of its own in the expansion, which is bound nowhere, so a
/// library that spells it in its exports exports a name it does not
/// define, and the load is refused as it is for any such name, on both
/// backends. chibi and Gauche leave such a name undefined.
///
/// The spelling is read from the scope trace of a run, whose `RELINK`
/// record gives it, and never computed; a quoting macro does not tell it,
/// since the identifier is `secret` where it is data (#887). `(probe b)`
/// is then rewritten to export that name, which a run of the same program
/// spells the same way. The test also tries `secret.0` to `secret.15`,
/// the spellings an alias had until #837's second PR, when the expansion
/// installed one in `(probe b)`'s namespace and exporting it was refused
/// with an error of its own: each is "not defined" now, and none is
/// refused as an alias.
#[test]
fn a_library_cannot_export_a_relinked_spelling() {
    let temp = TempDir::new().unwrap();
    let lib = temp.path().join("lib/probe");
    fs::create_dir_all(&lib).unwrap();
    fs::write(
        lib.join("a.sld"),
        "(define-library (probe a)
  (import (scheme base))
  (export peek)
  (begin
    (define secret 0)
    (define-syntax peek (syntax-rules () ((_) secret)))))",
    )
    .unwrap();
    fs::write(
        temp.path().join("probe.scm"),
        "(import (scheme base) (scheme write) (probe b)) (write s)",
    )
    .unwrap();
    let b_exporting = |export: &str| {
        fs::write(
            lib.join("b.sld"),
            format!(
                "(define-library (probe b)
  (import (scheme base) (probe a))
  (export {export})
  (begin (define b-saw (peek))))"
            ),
        )
        .unwrap();
    };
    for backend in BOTH_BACKENDS {
        let mut args = backend.to_vec();
        args.extend(["-I", "lib", "probe.scm"]);
        b_exporting("(rename b-saw s)");
        let trace = temp.path().join(format!("trace{}", backend.len()));
        let traced = [("PATINA_SCOPE_TRACE", trace.to_str().unwrap())];
        let (stdout, stderr, ok) = run_patina_env(temp.path(), &args, &traced);
        assert!(ok && stdout == "0", "{backend:?}: {stdout}{stderr}");
        let trace = fs::read_to_string(&trace).unwrap();
        let record = trace
            .lines()
            .find(|line| line.starts_with("RELINK ") && line.contains(" name=\"secret\" "))
            .unwrap_or_else(|| panic!("{backend:?}: nothing relinked `secret`"));
        let spelling = record
            .split(" spelling=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("the record's spelling")
            .to_string();
        assert!(
            spelling.starts_with("secret") && spelling != "secret",
            "{backend:?}: the spelling relinking gave `secret`: {record}"
        );
        let candidates = std::iter::once(spelling).chain((0..16).map(|n| format!("secret.{n}")));
        for name in candidates {
            b_exporting(&format!("(rename {name} s)"));
            let (stdout, stderr, ok) = run_patina(temp.path(), &args);
            assert!(
                !ok,
                "{backend:?}: (probe b) exporting {name} loaded: {stdout}"
            );
            assert!(
                stderr.contains("not defined") && !stderr.contains("macro-expansion alias"),
                "{backend:?}: {name} was refused for another reason: {stderr}"
            );
        }
    }
}

/// A program that allocates alike hashes alike in every run, wherever the
/// system places the heap (5c.7, #1055): the identity hash is of an object's
/// place in the heap's data, not of its address.
#[test]
fn a_program_run_twice_hashes_its_objects_alike() {
    let dir = tempfile::tempdir().unwrap();
    let program = "(import (scheme base) (scheme lazy) (scheme write) (srfi 69))
(define kept
  (list (list 1) (list 1) (vector 1 2) (make-vector 2000 0) 'name car
        (lambda (x) x) (delay 1) (make-parameter 1) 1.5))
(write (map hash-by-identity kept))
(newline)";
    fs::write(dir.path().join("hashes.scm"), program).unwrap();
    for backend in [&["hashes.scm"][..], &["--tree-walker", "hashes.scm"]] {
        let run = || {
            let (stdout, stderr, ok) = run_patina(dir.path(), backend);
            assert!(ok, "{backend:?}: {stderr}");
            stdout
        };
        let first = run();
        let hashes: std::collections::HashSet<&str> =
            first.trim().trim_matches(['(', ')']).split(' ').collect();
        assert_eq!(hashes.len(), 10, "one each: {first}");
        for _ in 0..3 {
            assert_eq!(run(), first, "{backend:?}");
        }
    }
}
