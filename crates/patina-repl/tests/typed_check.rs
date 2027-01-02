//! `scripts/typed/check.scm`, the checker of `(patina typed)` for files
//! (#1310): its exit status, and what it says to real code that is not
//! written for it. What it says to each kind of file is in
//! `crates/patina-tests/tests/scheme/typed/files.scm`, on every backend, and
//! what it says to all code in `lib/` and `examples/` that has types, and to
//! wrong versions of it, is in `scripts/typed/libraries.txt`.

mod common;

use common::{BOTH_BACKENDS, output_of_copied_binary, patina_command, repo_root, run_patina};
use std::fs;
use std::path::Path;
use std::process::Command;

/// The exit status and what is written, both streams together.
fn check(cwd: &Path, backend: &[&str], files: &[&str]) -> (Option<i32>, String) {
    let script = repo_root().join("scripts/typed/check.scm");
    let mut args = backend.to_vec();
    args.push(script.to_str().unwrap());
    args.extend_from_slice(files);
    let output = patina_command(cwd, &args, &[])
        .output()
        .expect("failed to spawn patina binary");
    let said = [output.stdout, output.stderr].concat();
    (
        output.status.code(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

/// 0 if everything is accepted, 1 if something is refused, 2 without a file.
/// The libraries that a program imports stand beside it, or in a folder that
/// `-I` names.
#[test]
fn the_exit_status_says_whether_everything_was_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let file = dir.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    write(
        "area.sld",
        "(define-library (area) (export twice) (import (scheme base))\n\
         (begin (define (twice x) (* 2 x))))\n",
    );
    write("area.types", "(: twice (-> Number Number))\n");
    write(
        "more/shapes/box.sld",
        "(define-library (shapes box) (export box) (import (scheme base) (patina typed notation))\n\
         (include \"size.scm\")\n  (begin (: box Integer) (define box size)))\n",
    );
    write(
        "more/shapes/size.scm",
        "(: size Integer)\n(define size 5)\n",
    );
    write(
        "good.scm",
        "(import (scheme base) (area) (shapes box))\n(+ box (twice box))\n",
    );
    write(
        "bad.scm",
        "(import (scheme base) (area))\n(display \"nobody runs this\")\n(twice \"three\")\n",
    );
    for backend in BOTH_BACKENDS {
        let run = |files: &[&str]| check(dir.path(), backend, files);
        let accepted = "area.sld (area): accepted; 1 procedure with a type line\n\
                        more/shapes/box.sld (shapes box): accepted\n\
                        good.scm: accepted\n";
        assert_eq!(
            run(&["-I", "more", "good.scm"]),
            (Some(0), accepted.to_string())
        );
        let (status, said) = run(&["-I", "more", "bad.scm", "good.scm"]);
        assert_eq!(status, Some(1), "{said}");
        assert!(
            said.contains("bad.scm:3:1: in (twice \"three\")\n   \"three\" has to be Number\n")
        );
        assert!(said.ends_with("good.scm: accepted\n"), "{said}");
        assert_eq!(run(&["gone.scm"]).0, Some(1));
        assert_eq!(run(&[]).0, Some(2));
    }
}

/// `bin/patina` with `lib/` beside `bin/` is all that is installed: the
/// library is there without a flag, from any folder.
#[test]
fn an_installed_patina_has_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let (patina, work) = (dir.path().join("bin/patina"), dir.path().join("work"));
    fs::create_dir(dir.path().join("bin")).unwrap();
    fs::create_dir(&work).unwrap();
    let built = env!("CARGO_BIN_EXE_patina");
    // Not a symbolic link, as that would lead back into this checkout.
    if fs::hard_link(built, &patina).is_err() {
        fs::copy(built, &patina).unwrap();
    }
    std::os::unix::fs::symlink(repo_root().join("lib"), dir.path().join("lib")).unwrap();
    let program = "(import (scheme base) (scheme write) (patina typed))\n\
                   (typed (: twice (-> Integer Integer)) (define (twice x) (* 2 x)))\n\
                   (display (twice 21))\n(typed (use twice) (twice \"21\"))\n";
    fs::write(work.join("main.scm"), program).unwrap();
    let output = output_of_copied_binary(
        Command::new(&patina)
            .arg("main.scm")
            .current_dir(&work)
            .env_clear(),
    );
    let (said, errors) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(!output.status.success(), "{said}{errors}");
    assert_eq!(said, "42", "{errors}");
    let complaint = "in (twice \"21\")\n   \"21\" has to be Integer\n";
    assert!(errors.starts_with(complaint), "{errors}");
}

/// Code that knows nothing of types, as it is, with type lines in files of
/// their own.
#[test]
fn real_code_is_accepted_with_a_file_of_types() {
    let root = repo_root();
    let files = [
        "examples/typed/sorts.sld",
        "examples/sudoku.scm",
        "examples/typed/sudoku.types",
        // It imports (srfi 115), which asks for (srfi 130), in two files.
        "lib/scheme/regex.sld",
    ];
    let (status, said) = check(&root, &[], &files);
    let verdicts: Vec<_> = said.lines().filter(|l| l.contains(": accepted")).collect();
    assert_eq!(status, Some(0), "{said}");
    for (verdict, expected) in verdicts.iter().zip([
        "(sorts): accepted; 13 procedures with type lines",
        "examples/sudoku.scm: accepted; 4 procedures with type lines; 16 without",
        "lib/scheme/regex.sld (scheme regex): accepted; 21 exported names that nobody has checked",
    ]) {
        assert!(verdict.ends_with(expected), "{said}");
    }
    assert_eq!(verdicts.len(), 3, "{said}");
    // What was only believed is there, with its place.
    assert!(said.contains("sudoku.types:12:1: (believe digit-value (-> Char Digit))"));
    assert_eq!(said.matches("(believe ").count(), 4, "{said}");
}

/// A macro that writes a typed form defines `hidden` in it, which is no name
/// of the program's, and the program has typed a `hidden` of its own. The form
/// asks what its names mean before it defines any of them, and is checked with
/// those it defines (#1640). Gauche 0.9.15 answers the same. The tree-walker
/// refuses the form, since a name that is not defined yet is the program's
/// there (#1646).
#[test]
fn a_typed_form_of_a_macros_has_its_own_definitions() {
    let dir = tempfile::tempdir().unwrap();
    let program = "(import (scheme base) (scheme write) (patina typed))
(typed (: hidden String) (define hidden \"text\")
       (: size (-> Integer)) (define (size) (string-length hidden)))
(define-syntax two
  (syntax-rules ()
    ((_ n)
     (typed (: hidden Integer) (define hidden 1)
            (: n Integer) (define n (+ hidden hidden))))))
(two x)
(write (list x (size) hidden))";
    fs::write(dir.path().join("program.scm"), program).unwrap();
    let (stdout, stderr, _) = run_patina(dir.path(), &["program.scm"]);
    assert_eq!((&*stdout, &*stderr), ("(2 4 \"text\")", ""));
}
