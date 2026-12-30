//! End-to-end tests for script arguments, options, and library search paths.

mod common;

use common::{
    expect_failure_on_both_backends, repo_root, run_both_backends, run_patina, run_patina_env,
};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const PRINT_COMMAND_LINE: &str = "(import (scheme base) (scheme write) (scheme process-context))
                                 (write (command-line)) (newline)";

/// The filename ends interpreter option parsing, including for options the
/// interpreter itself recognizes. Chibi and Gauche preserve this same list.
#[test]
fn script_arguments_are_preserved_and_are_not_interpreter_options() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("args.scm"), PRINT_COMMAND_LINE).unwrap();
    run_both_backends(
        dir.path(),
        &[
            "--isolated-libraries",
            "-A",
            ".",
            "args.scm",
            "hello",
            "",
            "two words",
            "λ",
            "\"quoted\"",
            "back\\slash",
            "--help",
            "--version",
            "--tree-walker",
            "--allow-r6rs",
            "--isolated-libraries",
            "--trace",
            "--dump",
            "-i",
            "-k",
            "-I",
            "-A",
            "-p",
            "(exit 99)",
            "--diagnostics-file",
            "must-not-exist",
            "--",
        ],
        r#"("args.scm" "hello" "" "two words" "λ" "\"quoted\"" "back\\slash" "--help" "--version" "--tree-walker" "--allow-r6rs" "--isolated-libraries" "--trace" "--dump" "-i" "-k" "-I" "-A" "-p" "(exit 99)" "--diagnostics-file" "must-not-exist" "--")"#,
    );
    assert!(!dir.path().join("must-not-exist").exists());
}

#[test]
fn separator_allows_a_script_filename_starting_with_a_dash() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("-args.scm"), PRINT_COMMAND_LINE).unwrap();
    run_both_backends(
        dir.path(),
        &["--", "-args.scm", "--", "-p", "hello"],
        r#"("-args.scm" "--" "-p" "hello")"#,
    );
}

#[test]
fn script_without_arguments_sees_only_its_filename() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("args.scm"), PRINT_COMMAND_LINE).unwrap();
    run_both_backends(dir.path(), &["args.scm"], r#"("args.scm")"#);
    // Trace and keep-going are interpreter options only before the filename.
    run_both_backends(dir.path(), &["-k", "args.scm"], r#"("args.scm")"#);
    let (stdout, stderr, ok) = run_patina(dir.path(), &["--trace", "args.scm"]);
    assert!(ok, "{stderr}");
    assert_eq!(stdout.trim(), r#"("args.scm")"#);
}

#[test]
fn modes_without_a_script_do_not_expose_interpreter_options() {
    let dir = TempDir::new().unwrap();
    run_both_backends(
        dir.path(),
        &[
            "-p",
            "(import (scheme process-context)) (command-line)",
            "--",
        ],
        r#"("patina")"#,
    );
    for backend in common::BOTH_BACKENDS {
        for mode in ["--", "-i"] {
            let mut args = backend.to_vec();
            args.push(mode);
            let (stdout, stderr, ok) =
                common::run_with_deadline(dir.path(), &args, Some(PRINT_COMMAND_LINE));
            assert!(ok, "{args:?}: {stderr}");
            // The interactive lane also prints its banner and prompts.
            assert!(stdout.contains(r#"("patina")"#), "{args:?}: {stdout}");
        }
    }
}

/// Write a `(dup)` library exporting `v` bound to the given symbol.
fn write_dup_lib(dir: &Path, value: &str) {
    fs::write(
        dir.join("dup.sld"),
        format!(
            r#"
            (define-library (dup)
              (import (scheme base))
              (export v)
              (begin (define v '{})))
        "#,
            value
        ),
    )
    .unwrap();
}

/// Write a script that imports `(dup)` and displays `v`.
fn write_dup_script(dir: &Path) -> String {
    let script = dir.join("prog.scm");
    fs::write(
        &script,
        "(import (scheme base) (scheme write) (dup))\n(display v)\n(newline)\n",
    )
    .unwrap();
    script.to_str().unwrap().to_string()
}

#[test]
fn version_flag_prints_version() {
    // --version touches no files; any cwd serves.
    let (stdout, stderr, ok) = run_patina(&std::env::temp_dir(), &["--version"]);
    assert!(ok, "stderr: {}", stderr);
    // A build with the stale-reference checks (every debug build) says so.
    let checks = if patina_core::GC_CHECK {
        " (gc-check)"
    } else {
        ""
    };
    assert_eq!(
        stdout.trim(),
        format!("patina {}{checks}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn eval_print_expression() {
    let temp = TempDir::new().unwrap();
    run_both_backends(temp.path(), &["-p", "(+ 1 2)"], "3");
}

#[test]
fn eval_print_features_lists_r7rs() {
    // The L3 harness's capability probe: `patina -p "(features)"`.
    let temp = TempDir::new().unwrap();
    let (stdout, stderr, ok) = run_patina(temp.path(), &["-p", "(features)"]);
    assert!(ok, "stderr: {}", stderr);
    assert!(stdout.contains("r7rs"), "features output: {}", stdout);
    assert!(stdout.contains("patina"), "features output: {}", stdout);
}

#[test]
fn eval_print_multiple_in_order() {
    let temp = TempDir::new().unwrap();
    let (stdout, stderr, ok) = run_patina(temp.path(), &["-p", "1", "-p", "2"]);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "1\n2");
}

#[test]
fn append_path_resolves_library() {
    // The library, the script, and the cwd are three different directories,
    // so only -A can be the resolution route.
    let lib_dir = TempDir::new().unwrap();
    write_dup_lib(lib_dir.path(), "from-append");
    let script_dir = TempDir::new().unwrap();
    let script = write_dup_script(script_dir.path());
    let cwd = TempDir::new().unwrap();

    run_both_backends(
        cwd.path(),
        &["-A", lib_dir.path().to_str().unwrap(), &script],
        "from-append",
    );
}

#[test]
fn prepend_beats_append() {
    let first = TempDir::new().unwrap();
    write_dup_lib(first.path(), "first");
    let second = TempDir::new().unwrap();
    write_dup_lib(second.path(), "second");
    let script_dir = TempDir::new().unwrap();
    let script = write_dup_script(script_dir.path());
    let cwd = TempDir::new().unwrap();

    run_both_backends(
        cwd.path(),
        &[
            "-A",
            second.path().to_str().unwrap(),
            "-I",
            first.path().to_str().unwrap(),
            &script,
        ],
        "first",
    );
}

#[test]
fn prepend_beats_cwd_lib() {
    // ./lib is the first default; -I must still come before it.
    let cwd = TempDir::new().unwrap();
    let cwd_lib = cwd.path().join("lib");
    fs::create_dir(&cwd_lib).unwrap();
    write_dup_lib(&cwd_lib, "from-cwd");
    let prepended = TempDir::new().unwrap();
    write_dup_lib(prepended.path(), "from-prepend");
    let script_dir = TempDir::new().unwrap();
    let script = write_dup_script(script_dir.path());

    run_both_backends(
        cwd.path(),
        &["-I", prepended.path().to_str().unwrap(), &script],
        "from-prepend",
    );
}

/// A working directory with three folders that each hold a `(dup)` saying
/// which one it is: `lib` and `.patina/lib`, which are on the search path by
/// default, in that order, and `other`, which is not. Answers it and a script.
fn cwd_with_default_folders() -> (TempDir, String) {
    let cwd = TempDir::new().unwrap();
    for (folder, value) in [
        ("lib", "from-lib"),
        (".patina/lib", "from-deps"),
        ("other", "from-other"),
    ] {
        fs::create_dir_all(cwd.path().join(folder)).unwrap();
        write_dup_lib(&cwd.path().join(folder), value);
    }
    let script = write_dup_script(cwd.path());
    (cwd, script)
}

/// `-I` puts a folder first that is on the search path already (#1358).
#[test]
fn prepend_moves_a_default_folder_to_the_front() {
    let (cwd, script) = cwd_with_default_folders();
    run_both_backends(cwd.path(), &[&script], "from-lib");
    run_both_backends(cwd.path(), &["-I", ".patina/lib", &script], "from-deps");
    run_both_backends(cwd.path(), &["-I", "lib", &script], "from-lib");

    // The folders of PATINA_LIBRARY_PATH come before `./lib`, and `-I` before
    // them.
    let other = cwd.path().join("other");
    let envs = [("PATINA_LIBRARY_PATH", other.to_str().unwrap())];
    for backend in common::BOTH_BACKENDS {
        for (flags, expected) in [
            (&[][..], "from-other"),
            (&["-I", "lib"], "from-lib"),
            (&["-A", "lib"], "from-other"),
        ] {
            let mut args = backend.to_vec();
            args.extend_from_slice(flags);
            args.push(&script);
            let (stdout, stderr, ok) = run_patina_env(cwd.path(), &args, &envs);
            assert!(ok, "{args:?}: {stderr}");
            assert_eq!(stdout.trim(), expected, "{args:?}");
        }
    }
}

/// Of several `-I` the first is searched first, whichever of them is a
/// default and however often one is given (#1358).
#[test]
fn prepended_folders_are_searched_in_the_order_given() {
    let (cwd, script) = cwd_with_default_folders();
    for (folders, expected) in [
        (&["lib", "other"][..], "from-lib"),
        (&["other", "lib"], "from-other"),
        (&[".patina/lib", "lib"], "from-deps"),
        (&["lib", "lib"], "from-lib"),
        (&["other", "other"], "from-other"),
        (&["other", "lib", "other"], "from-other"),
    ] {
        let mut args: Vec<&str> = folders.iter().flat_map(|dir| ["-I", dir]).collect();
        args.push(&script);
        run_both_backends(cwd.path(), &args, expected);
    }
}

#[test]
fn patina_library_path_env_resolves() {
    // Resolution must come through the environment variable: the library,
    // script, and cwd are all separate directories.
    let lib_dir = TempDir::new().unwrap();
    write_dup_lib(lib_dir.path(), "from-env");
    let script_dir = TempDir::new().unwrap();
    let script = write_dup_script(script_dir.path());
    let cwd = TempDir::new().unwrap();

    let (stdout, stderr, ok) = run_patina_env(
        cwd.path(),
        &[&script],
        &[("PATINA_LIBRARY_PATH", lib_dir.path().to_str().unwrap())],
    );
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "from-env");
}

#[test]
fn missing_flag_value_errors() {
    let temp = TempDir::new().unwrap();
    for flag in ["-A", "-I", "-p", "--diagnostics-file"] {
        expect_failure_on_both_backends(temp.path(), &[flag], |stderr| {
            assert!(stderr.contains(&format!("{flag} requires")), "{stderr}");
        });
    }
}

#[test]
fn eval_print_rejects_script_file() {
    let temp = TempDir::new().unwrap();
    let script = temp.path().join("prog.scm");
    fs::write(&script, "(display 1)\n").unwrap();

    let (_, stderr, ok) = run_patina(temp.path(), &["-p", "1", script.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("cannot be combined"), "stderr: {}", stderr);
}

/// Both SRFI 141 and its Tangerine name ship with Patina (#576).
#[test]
fn division_libraries_are_bundled() {
    let dir = TempDir::new().unwrap();
    run_both_backends(
        dir.path(),
        &[
            "--isolated-libraries",
            "-p",
            "(import (scheme base) (scheme division) (prefix (srfi 141) s:))
             (list (cond-expand ((and (library (scheme division))
                                      (library (srfi 141))) #t) (else #f))
                   (call-with-values (lambda () (round/ 5 2)) list)
                   (call-with-values (lambda () (s:balanced/ 5 2)) list)
                   (ceiling-quotient 13 4))",
        ],
        "(#t (2 1) (3 -1) 4)",
    );
}

/// Tangerine's bytevector name resolves without an external root (#575).
#[test]
fn bytevector_library_is_bundled() {
    let dir = TempDir::new().unwrap();
    run_both_backends(
        dir.path(),
        &[
            "--isolated-libraries",
            "-p",
            "(import (scheme base) (prefix (scheme bytevector) bv:))
             (define source (bytevector 10 20 30 40))
             (define target (make-bytevector 4 0))
             (bv:bytevector-copy! source 1 target 0 2)
             (list (cond-expand ((library (scheme bytevector)) #t) (else #f))
                   source target)",
        ],
        "(#t #u8(10 20 30 40) #u8(20 30 0 0))",
    );
}

/// Patina's directory API is available without an external library root (#205).
#[test]
fn public_filesystem_is_bundled() {
    let dir = TempDir::new().unwrap();
    run_both_backends(
        dir.path(),
        &[
            "--isolated-libraries",
            "-p",
            "(import (scheme base) (patina filesystem))
             (list (cond-expand ((library (patina filesystem)) #t) (else #f))
                   (map procedure? (list directory-files create-directory delete-directory
                                         current-directory change-directory
                                         file-directory? file-regular?))
                   (directory-files \".\"))",
        ],
        "(#t (#t #t #t #t #t #t #t) (\".\" \"..\"))",
    );
    expect_failure_on_both_backends(
        dir.path(),
        &[
            "--isolated-libraries",
            "-p",
            "(import (only (scheme file) directory-files))",
        ],
        |stderr| assert!(stderr.contains("directory-files"), "{stderr}"),
    );
}

/// `test-lib/` is supplied, not shipped — and this is the pair of assertions
/// that makes the difference real rather than stated.
///
/// The first half is the user-visible consequence of #196: a plain script run
/// cannot import `(chibi filesystem)`, because it is no longer under `lib/`,
/// which is a default search path. The second half is what every test lane
/// does instead. Both are needed: without the failing half, moving the file
/// back under `lib/` would break nothing here.
#[test]
fn supplied_libraries_need_an_explicit_root() {
    let test_lib = repo_root().join("test-lib");
    assert!(test_lib.is_dir(), "{} is missing", test_lib.display());

    // The cwd is a scratch directory, so `./lib` cannot resolve anything; what
    // finds `lib/` is the walk up from the binary to the workspace root, and
    // that walk is exactly what must not reach `test-lib`.
    let dir = TempDir::new().unwrap();
    let script = dir.path().join("prog.scm");
    fs::write(
        &script,
        "(import (scheme base) (scheme write) (chibi filesystem))\n(display (procedure? directory-files))\n",
    )
    .unwrap();
    let script = script.to_str().unwrap();

    expect_failure_on_both_backends(dir.path(), &[script], |stderr| {
        assert!(
            stderr.contains("(chibi filesystem)"),
            "expected the unresolved library to be named, got: {}",
            stderr
        );
    });

    run_both_backends(
        dir.path(),
        &["-A", test_lib.to_str().unwrap(), script],
        "#t",
    );
}

/// Exercise the documented external-project recipe on real temporary files.
/// CI copies the maintained source locally; acquisition of the pinned checkout
/// is a separate, manual step and must not introduce a network dependency here.
#[test]
fn external_filesystem_example_uses_only_supplied_adaptation() {
    let dependency = TempDir::new().unwrap();
    let chibi = dependency.path().join("chibi");
    fs::create_dir(&chibi).unwrap();
    for file in ["filesystem.sld", "PROVENANCE.md"] {
        fs::copy(
            repo_root().join("test-lib/chibi").join(file),
            chibi.join(file),
        )
        .unwrap();
    }

    for backend in [&[][..], &["--tree-walker"][..]] {
        let project = TempDir::new().unwrap();
        fs::copy(
            repo_root().join("examples/chibi-filesystem.scm"),
            project.path().join("main.scm"),
        )
        .unwrap();
        let poison = project.path().join("lib/chibi");
        fs::create_dir_all(&poison).unwrap();
        fs::write(
            poison.join("filesystem.sld"),
            "(define-library (chibi filesystem) (export))",
        )
        .unwrap();
        let ambient = project.path().join("lib");
        let envs = [
            ("PATINA_LIBRARY_PATH", ambient.to_str().unwrap()),
            ("PATINA_HOME", project.path().to_str().unwrap()),
        ];
        let mut args = backend.to_vec();
        args.extend(["--isolated-libraries", "main.scm"]);
        let (_, stderr, ok) = run_patina_env(project.path(), &args, &envs);
        assert!(!ok, "adaptation resolved without its explicit root");
        assert!(stderr.contains("(chibi filesystem)"), "{stderr}");

        args.splice(0..0, ["-A", dependency.path().to_str().unwrap()]);
        let (stdout, stderr, ok) = run_patina_env(project.path(), &args, &envs);
        assert!(ok, "{stderr}");
        assert_eq!(stdout.trim(), "(filesystem-ok ffi-unavailable)");
        assert!(stderr.is_empty(), "{stderr}");
        let work = project.path().join("filesystem-demo-work");
        assert!(!work.exists(), "example failed to remove its working tree");

        // A rerun must refuse an existing directory instead of deleting it.
        fs::create_dir(&work).unwrap();
        fs::write(work.join("keep.txt"), "keep this file").unwrap();
        let (stdout, stderr, ok) = run_patina_env(project.path(), &args, &envs);
        assert!(!ok, "{stdout}");
        assert!(stderr.contains("demo directory already exists"), "{stderr}");
        assert_eq!(
            fs::read_to_string(work.join("keep.txt")).unwrap(),
            "keep this file"
        );
    }
}

/// Every implicit source can satisfy an import normally, but none may fill
/// a missing dependency in an isolated run. Exercise each independently so
/// an earlier path cannot hide a leak from a later one.
#[test]
fn isolated_libraries_exclude_all_implicit_roots() {
    for source in ["env", "home", "lib", "project", "script"] {
        let cwd = TempDir::new().unwrap();
        let script_dir = TempDir::new().unwrap();
        let external = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        let library = match source {
            "env" => external.path().to_path_buf(),
            "home" => home.path().join("lib"),
            "lib" => cwd.path().join("lib"),
            "project" => cwd.path().join(".patina/lib"),
            "script" => script_dir.path().to_path_buf(),
            _ => unreachable!(),
        };
        fs::create_dir_all(&library).unwrap();
        write_dup_lib(&library, "ambient");
        let script = write_dup_script(script_dir.path());
        let envs = [
            ("PATINA_LIBRARY_PATH", external.path().to_str().unwrap()),
            ("PATINA_HOME", home.path().to_str().unwrap()),
        ];
        for backend in [&[][..], &["--tree-walker"][..]] {
            let mut args = backend.to_vec();
            args.push(&script);
            let (stdout, stderr, ok) = run_patina_env(cwd.path(), &args, &envs);
            assert!(ok, "normal {source}: {stderr}");
            assert_eq!(stdout.trim(), "ambient");

            args.insert(0, "--isolated-libraries");
            let (_, stderr, ok) = run_patina_env(cwd.path(), &args, &envs);
            assert!(!ok, "isolated run leaked {source}");
            assert!(stderr.contains("(dup)"), "{source}: {stderr}");

            // The caller can still explicitly opt into precisely this root.
            args.splice(0..0, ["-A", library.to_str().unwrap()]);
            let (stdout, stderr, ok) = run_patina_env(cwd.path(), &args, &envs);
            assert!(ok, "explicit {source}: {stderr}");
            assert_eq!(stdout.trim(), "ambient");
        }
    }
}

#[test]
fn isolated_libraries_keep_explicit_order_and_apply_to_eval_print() {
    let cwd = TempDir::new().unwrap();
    let first = TempDir::new().unwrap();
    let second = TempDir::new().unwrap();
    write_dup_lib(first.path(), "first");
    write_dup_lib(second.path(), "second");
    let args = [
        "--isolated-libraries",
        "-A",
        second.path().to_str().unwrap(),
        "-I",
        first.path().to_str().unwrap(),
        "-p",
        "(import (scheme base) (dup)) v",
    ];
    run_both_backends(cwd.path(), &args, "first");
}

#[test]
fn library_requirements_respect_isolated_and_explicit_paths() {
    let cwd = TempDir::new().unwrap();
    let library = cwd.path().join("lib");
    fs::create_dir(&library).unwrap();
    write_dup_lib(&library, "present");
    let script = cwd.path().join("availability.scm");
    fs::write(
        &script,
        "(import (scheme base) (scheme write))
         (write (cond-expand ((library (dup)) #t) (else #f)))",
    )
    .unwrap();
    let script = script.to_str().unwrap();
    run_both_backends(cwd.path(), &[script], "#t");
    run_both_backends(cwd.path(), &["--isolated-libraries", script], "#f");
    for flag in ["-I", "-A"] {
        run_both_backends(
            cwd.path(),
            &[
                "--isolated-libraries",
                flag,
                library.to_str().unwrap(),
                script,
            ],
            "#t",
        );
    }
}

#[test]
fn isolated_environment_setting_takes_effect_before_bootstrap() {
    let cwd = TempDir::new().unwrap();
    let poisoned = cwd.path().join("poison");
    fs::create_dir_all(poisoned.join("scheme")).unwrap();
    // A valid library with the wrong exports would break bootstrap if any
    // user path were consulted before isolation takes effect.
    fs::write(
        poisoned.join("scheme/base.sld"),
        "(define-library (scheme base) (export))",
    )
    .unwrap();
    for backend in [&[][..], &["--tree-walker"][..]] {
        let mut args = backend.to_vec();
        args.extend(["-p", "(import (scheme base)) (+ 20 22)"]);
        let (stdout, stderr, ok) = run_patina_env(
            cwd.path(),
            &args,
            &[
                ("PATINA_LIBRARY_PATH", poisoned.to_str().unwrap()),
                ("PATINA_ISOLATED_LIBRARIES", "1"),
            ],
        );
        assert!(ok, "{stderr}");
        assert_eq!(stdout.trim(), "42");
    }
}

/// The VM compiles what runs often unless it is told not to (D8 of
/// `PRD/JIT_PRD.md`), and a value of `PATINA_JIT` it does not know is an error
/// of the command, not a panic.
#[test]
#[cfg(all(
    feature = "jit",
    any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_os = "linux")
    )
))]
fn the_vm_compiles_what_runs_often_unless_told_not_to() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("hot.scm"),
        "(import (scheme base) (scheme write) (patina debug))
         (define (fib n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))
         (write (fib 20))
         (let ((stats (jit-stats)))
           (write (list (cdr (assq 'tier stats))
                        (cond ((assq 'bodies-compiled stats) => (lambda (p) (> (cdr p) 0)))
                              (else #f)))))",
    )
    .unwrap();
    let run = |args: &[&str], value: &str| {
        let args = [args, &["hot.scm"]].concat();
        run_patina_env(dir.path(), &args, &[("PATINA_JIT", value)])
    };
    // An empty variable is no setting.
    assert_eq!(run(&[], "").0, "6765(on #t)");
    assert_eq!(run(&[], "off").0, "6765(off #f)");
    assert_eq!(run(&["--tree-walker"], "").0, "6765(absent #f)");
    let (stdout, stderr, ran) = run(&[], "yes");
    assert_eq!((stdout.as_str(), ran), ("", false));
    assert_eq!(
        stderr,
        "Error: PATINA_JIT=yes: the values are on, off and eager\n"
    );
}
