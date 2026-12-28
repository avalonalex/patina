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
        "(sorts): accepted; 7 procedures with type lines; 2 without",
        "(vector-edit): accepted; 3 procedures with type lines",
        "(patina bitvector): accepted; 6 procedures with type lines; 2 without",
        "examples/sudoku.scm: accepted; 4 procedures with type lines; 16 without",
        "lib/scheme/regex.sld (scheme regex): accepted; 21 exported names that nobody has checked",
    ]) {
        assert!(verdict.ends_with(expected), "{said}");
    }
    assert_eq!(verdicts.len(), 6, "{said}");
    // What was only believed is there, with its place.
    assert!(said.contains("sudoku.types:12:1: (believe digit-value (-> Char Digit))"));
    assert_eq!(said.matches("(believe ").count(), 12, "{said}");
}

/// The same code with one mistake in it, `mutants.txt`: each is refused, and
/// the reason is the mistake. The few that are accepted say why.
#[test]
fn wrong_versions_of_real_code_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let list = fs::read_to_string(fixtures().join("mutants.txt")).unwrap();
    let entries: Vec<_> = list.split("\nin ").skip(1).collect();
    assert_eq!(entries.len(), 59);
    let wrong: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(n, entry)| wrong_version(&dir.path().join(format!("{n:02}")), entry))
        .collect();
    // Every process loads the checker, and a real program takes a while.
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 6));
    std::thread::scope(|scope| {
        for start in 0..threads {
            let mine: Vec<_> = wrong.iter().skip(start).step_by(threads).collect();
            let dir = dir.path();
            scope.spawn(move || check_wrong_versions(dir, &mine));
        }
    });
}

struct WrongVersion {
    /// The library or the program, and its types if they need to be named.
    files: Vec<String>,
    /// `accepted: why`, or a part of the complaint.
    expected: String,
}

/// A copy in `folder` of what the entry names, with its types and its change.
fn wrong_version(folder: &Path, entry: &str) -> WrongVersion {
    let part = |mark: char| {
        let lines = entry.lines().skip(1).filter_map(|l| l.strip_prefix(mark));
        let lines: Vec<_> = lines.map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
        lines.join("\n")
    };
    let (library, name) = entry.lines().next().unwrap().split_once(' ').unwrap();
    fs::create_dir(folder).unwrap();
    let copy = |from: PathBuf| {
        let to = folder.join(from.file_name().unwrap());
        fs::copy(&from, &to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
        to.to_str().unwrap().to_string()
    };
    let root = repo_root();
    let types = copy(fixtures().join(format!("{library}.types")));
    let files = match library {
        "sudoku" => vec![copy(root.join(name)), types],
        "bitvector" => {
            copy(root.join(name));
            vec![copy(root.join("lib/patina/bitvector.sld")), types]
        }
        _ => {
            // It includes files of `lib/`, one of them the changed one.
            let own = copy(fixtures().join(format!("{library}.sld")));
            let mut text = fs::read_to_string(&own).unwrap();
            if let Some(file) = name.strip_prefix("lib/") {
                let old = format!("../../../../../lib/{file}");
                assert!(text.contains(&old), "{own} does not include {name}");
                text = text.replace(&old, &copy(root.join(name)));
            }
            let lib = root.join("lib");
            let text = text.replace("../../../../../lib", lib.to_str().unwrap());
            fs::write(&own, text).unwrap();
            vec![own]
        }
    };
    let changed = folder.join(Path::new(name).file_name().unwrap());
    let text = fs::read_to_string(&changed).unwrap();
    assert!(text.contains(&part('-')), "{name} has no {:?}", part('-'));
    fs::write(&changed, text.replacen(&part('-'), &part('+'), 1)).unwrap();
    WrongVersion {
        files,
        expected: part('='),
    }
}

fn check_wrong_versions(dir: &Path, wrong: &[&WrongVersion]) {
    let files: Vec<_> = wrong
        .iter()
        .flat_map(|w| &w.files)
        .map(|f| f.as_str())
        .collect();
    let (_, said) = check(dir, &[], &files);
    let mut rest = said.as_str();
    for WrongVersion { files, expected } in wrong {
        let file = files[0].as_str();
        // Up to its verdict, which comes last.
        let verdict = rest
            .lines()
            .find(|l| {
                l.starts_with(file) && (l.contains(": refused, ") || l.contains(": accepted"))
            })
            .unwrap_or_else(|| panic!("no verdict for {file}: {said}"));
        let end = rest.find(verdict).unwrap() + verdict.len();
        let (this, later) = rest.split_at(end);
        if expected.starts_with("accepted: ") {
            assert!(verdict.contains(": accepted"), "{this}");
        } else {
            assert!(verdict.contains(": refused, "), "{this}");
            assert!(this.contains(expected.as_str()), "not {expected}: {this}");
        }
        rest = later;
    }
}
