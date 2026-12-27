//! `scripts/typed/check.scm`, the checker of `(patina typed)` for files
//! (#1310): its exit status, and what it says to real code that is not
//! written for it. What it says to each kind of file is in
//! `crates/patina-tests/tests/scheme/typed/files.scm`, on every backend.

mod common;

use common::{BOTH_BACKENDS, patina_command, repo_root};
use std::fs;
use std::path::{Path, PathBuf};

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

fn fixtures() -> PathBuf {
    repo_root().join("crates/patina-repl/tests/fixtures/typed")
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

/// Code of others, as it is in `lib/` and `examples/`, with type lines in
/// files of their own.
#[test]
fn real_code_is_accepted_with_a_file_of_types() {
    let root = repo_root();
    let fixture = |name: &str| fixtures().join(name).to_str().unwrap().to_string();
    let files = [
        fixture("lists.sld"),
        fixture("sorts.sld"),
        fixture("vector-edit.sld"),
        "lib/patina/bitvector.sld".to_string(),
        fixture("bitvector.types"),
        "examples/sudoku.scm".to_string(),
        fixture("sudoku.types"),
        // It imports (srfi 115), which asks for (srfi 130), in two files.
        "lib/scheme/regex.sld".to_string(),
    ];
    let (status, said) = check(&root, &[], &files.each_ref().map(|f| f.as_str()));
    let verdicts: Vec<_> = said.lines().filter(|l| l.contains(": accepted")).collect();
    assert_eq!(status, Some(0), "{said}");
    for (verdict, expected) in verdicts.iter().zip([
        "(lists): accepted; 14 procedures with type lines; 1 without",
        "(sorts): accepted; 10 procedures with type lines; 2 without",
        "(vector-edit): accepted; 3 procedures with type lines",
        "(patina bitvector): accepted; 6 procedures with type lines; 3 without",
        "examples/sudoku.scm: accepted; 3 procedures with type lines; 18 without",
        "lib/scheme/regex.sld (scheme regex): accepted; 21 exported names that nobody has checked",
    ]) {
        assert!(verdict.ends_with(expected), "{said}");
    }
    assert_eq!(verdicts.len(), 6, "{said}");
    // What was only believed is there, with its place.
    assert!(said.contains("sudoku.types:11:1: (believe digit-value (-> Char Digit))"));
    assert_eq!(said.matches("(believe ").count(), 7, "{said}");
}

/// The same code with one mistake in it, `mutants.txt`: each is refused, and
/// the reason is the mistake.
#[test]
fn wrong_versions_of_real_code_are_refused() {
    let root = repo_root();
    let dir = tempfile::tempdir().unwrap();
    let list = fs::read_to_string(fixtures().join("mutants.txt")).unwrap();
    let mut files = Vec::new();
    let mut reasons = Vec::new();
    for (n, entry) in list.split("\nin ").skip(1).enumerate() {
        let part = |mark: char| {
            let lines = entry.lines().skip(1).filter_map(|l| l.strip_prefix(mark));
            let lines: Vec<_> = lines.map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
            lines.join("\n")
        };
        let name = entry.lines().next().unwrap();
        let folder = dir.path().join(format!("{n:02}"));
        fs::create_dir(&folder).unwrap();
        let copy = |from: PathBuf| {
            let to = folder.join(from.file_name().unwrap());
            fs::copy(&from, &to).unwrap();
            to
        };
        // The program and its types, with the changed file in the place of
        // the one in the repository.
        let (file, changed) = if name == "examples/sudoku.scm" {
            copy(fixtures().join("sudoku.types"));
            let program = copy(root.join(name));
            (program.clone(), program)
        } else {
            let types = copy(fixtures().join("lists.types"));
            let changed = match name {
                "lists.types" => types,
                _ => copy(root.join(name)),
            };
            let library = copy(fixtures().join("lists.sld"));
            let text = fs::read_to_string(&library).unwrap();
            let body = root.join("lib/r6rs/lists.body.scm");
            let body = if name == "lists.types" {
                &body
            } else {
                &changed
            };
            let old = "../../../../../lib/r6rs/lists.body.scm";
            assert!(text.contains(old));
            fs::write(&library, text.replace(old, body.to_str().unwrap())).unwrap();
            (library, changed)
        };
        let text = fs::read_to_string(&changed).unwrap();
        assert!(text.contains(&part('-')), "{name} has no {:?}", part('-'));
        fs::write(&changed, text.replacen(&part('-'), &part('+'), 1)).unwrap();
        files.push(file.to_str().unwrap().to_string());
        reasons.push(part('='));
    }
    assert_eq!(files.len(), 15);
    let args: Vec<_> = files.iter().map(|f| f.as_str()).collect();
    let (status, said) = check(dir.path(), &[], &args);
    assert_eq!(status, Some(1), "{said}");
    let mut rest = said.as_str();
    for (file, reason) in files.iter().zip(&reasons) {
        // Up to its verdict, which comes last.
        let verdict = rest
            .lines()
            .find(|l| l.contains(": refused, ") || l.contains(": accepted"))
            .unwrap_or_else(|| panic!("no verdict for {file}: {said}"));
        let end = rest.find(verdict).unwrap() + verdict.len();
        let (this, later) = rest.split_at(end);
        assert!(verdict.starts_with(file.as_str()), "{verdict}");
        assert!(verdict.contains(": refused, "), "{this}");
        assert!(this.contains(reason.as_str()), "not {reason}: {this}");
        rest = later;
    }
}
