//! The idle collection (5e.6, #1057; `docs/GC_DESIGN.md` §6): one at a wait,
//! which gives a dropped peak's memory back, at a read of standard input that
//! has nothing to read, at a session's prompt and where the program says that
//! it waits (`(notify-idle)`). A read's wait is real only on real
//! standard input, so these run the binary, and write a read's input only
//! once `PATINA_GC_LOG` shows its collection.

mod common;

use common::{BOTH_BACKENDS, DEADLINE, patina_command};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// Every wait collects, whatever the heap: a poll count that no run reaches,
/// so that no other collection comes.
const EVERY_WAIT: (&str, &str) = ("PATINA_GC_STRESS", "1000000000");

/// The idle collections `log` names, and the others but `(gc)`'s.
fn collections(log: &Path) -> (usize, usize) {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    // The last line may be half written.
    let whole = text.rfind('\n').map_or("", |end| &text[..end]);
    let reasons = whole.lines().skip(1).map(|l| l.split(',').nth(3));
    let (mut idle, mut others) = (0, 0);
    for reason in reasons {
        match reason {
            Some("idle") => idle += 1,
            Some("call") => (),
            _ => others += 1,
        }
    }
    (idle, others)
}

/// Held while a pipe is made or a child started: a child started between a
/// pipe's making and its being marked close-on-exec inherits its writing end
/// (macOS has no `pipe2`), and then closing ours does not end the input.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A pipe that holds `input` and has no writer.
fn full_pipe(input: &[u8]) -> Stdio {
    let (reader, mut writer) = {
        let _alone = alone();
        std::io::pipe().unwrap()
    };
    writer.write_all(input).unwrap();
    Stdio::from(reader)
}

/// The binary running `args` in `dir` with the GC's variables cleared but
/// for `env`, its log at `gc.csv`, and its input a pipe.
fn start(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Child {
    start_reading(dir, args, env, Stdio::piped())
}

/// [`start`], with another input.
fn start_reading(dir: &Path, args: &[&str], env: &[(&str, &str)], stdin: Stdio) -> Child {
    let mut command = patina_command(dir, args, &[]);
    for var in ["PATINA_GC", "PATINA_GC_STRESS", "PATINA_GC_ZEAL"] {
        command.env_remove(var);
    }
    if cfg!(debug_assertions) {
        // The verifier walks the heap around each collection, and needs a
        // check build.
        command.env("PATINA_GC_VERIFY", "1");
    }
    command
        .envs(env.iter().copied())
        .env("PATINA_GC_LOG", dir.join("gc.csv"))
        .stdin(stdin)
        .stdout(Stdio::piped());
    let _alone = alone();
    command.spawn().expect("failed to spawn patina binary")
}

/// What `child` wrote, its input closed: it has the deadline to end.
fn finish(mut child: Child) -> String {
    drop(child.stdin.take());
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > DEADLINE {
            child.kill().ok();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut out = String::new();
    child.stdout.unwrap().read_to_string(&mut out).unwrap();
    out
}

/// Wait until `log` shows `n` idle collections: whether it did in time.
fn idle_reaches(log: &Path, n: usize) -> bool {
    let started = Instant::now();
    while collections(log).0 < n {
        if started.elapsed() > DEADLINE {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

/// `program` running in a folder of its own on `backend`.
fn run(backend: &[&str], program: &str, env: &[(&str, &str)]) -> (TempDir, Child) {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("program.scm"), program).unwrap();
    let mut args = backend.to_vec();
    args.push("program.scm");
    let child = start(dir.path(), &args, env);
    (dir, child)
}

/// Every read of standard input, however it is called, has its idle
/// collection when it has to wait, once, and then answers as it would have:
/// from its arguments, which the collection kept.
#[test]
fn each_read_that_waits_collects_once() {
    // Each read, its input, and what it answers.
    let reads = [
        ("(read-char)", "a", "#\\a"),
        ("(list (peek-char) (read-char))", "b", "(#\\b #\\b)"),
        ("(read-line)", "line\n", "\"line\""),
        ("(read-line (current-input-port) 3)", "cut", "\"cut\""),
        ("(read-string 4)", "four", "\"four\""),
        ("(read)", "(a \"b\")", "(a \"b\")"),
        ("(read-u8)", "A", "65"),
        ("(list (peek-u8) (read-u8))", "B", "(66 66)"),
        ("(read-bytevector 3)", "\u{1}\u{2}\u{3}", "#u8(1 2 3)"),
        (
            "(let ((into (bytevector 0 0 0 0 0)))
               (list (read-bytevector! into (current-input-port) 1 4) into))",
            "\u{7}\u{8}\u{9}",
            "(3 #u8(0 7 8 9 0))",
        ),
        ("(let ((read (lambda () (read-char)))) (read))", "t", "#\\t"),
        ("(let ((r read-string)) (r 2))", "xy", "\"xy\""),
        (
            "(tail-of read-string 3 (current-input-port))",
            "xyz",
            "\"xyz\"",
        ),
        ("(map (lambda (r) (r)) (list read-char))", "m", "(#\\m)"),
        (
            "(eval '(read-char) (environment '(scheme base)))",
            "e",
            "#\\e",
        ),
        ("(guard (e (#t (read-error? e))) (read))", ")", "#t"),
        ("(dynamic-wind list read-char list)", "w", "#\\w"),
    ];
    let mut program = String::from(
        "(import (scheme base) (scheme eval) (scheme read) (scheme write))
         (define (tail-of read . args) (apply read args))\n",
    );
    for (read, _, _) in reads {
        program += &format!("(write (let ((answer {read})) answer))\n(newline)\n");
    }
    let expected: String = reads.map(|(_, _, answer)| format!("{answer}\n")).concat();
    for backend in BOTH_BACKENDS {
        let (dir, mut child) = run(backend, &program, &[EVERY_WAIT]);
        let log = dir.path().join("gc.csv");
        for (n, (read, input, _)) in reads.iter().enumerate() {
            if !idle_reaches(&log, n + 1) {
                panic!("{backend:?}: {read} did not collect: {}", finish(child));
            }
            let pipe = child.stdin.as_mut().unwrap();
            pipe.write_all(input.as_bytes()).unwrap();
        }
        assert_eq!(finish(child), expected, "{backend:?}");
        assert_eq!(collections(&log), (reads.len(), 0), "{backend:?}");
    }
}

/// A read with input waiting, or at the end of input, does not wait; nor
/// does one of a string port, or one of no bytes. Neither collects.
#[test]
fn a_read_that_does_not_wait_collects_nothing() {
    let program = "(import (scheme base) (scheme read) (scheme write))
        (define line (read-line))
        (define all (list (read-char) (read) (read-u8) (read-string 0) (read-bytevector 2)
                          (read-char (open-input-string \"s\")) (read-line) (read-char)))
        (write (list line all))";
    let expected = "(\"first\" (#\\a (b) 10 \"\" #u8(99 100) #\\s \"\" #<eof>))";
    for backend in BOTH_BACKENDS {
        // The whole input is there before the program can ask for it, in a
        // pipe closed behind it and in a file.
        let input = b"first\na(b)\ncd\n";
        let dir = TempDir::new().unwrap();
        let path = |name| dir.path().join(name);
        std::fs::write(path("program.scm"), program).unwrap();
        std::fs::write(path("input"), input).unwrap();
        let file = std::fs::File::open(path("input")).unwrap();
        let args: Vec<&str> = backend.iter().copied().chain(["program.scm"]).collect();
        for (what, stdin) in [("a pipe", full_pipe(input)), ("a file", file.into())] {
            let child = start_reading(dir.path(), &args, &[EVERY_WAIT], stdin);
            assert_eq!(finish(child), expected, "{backend:?}: {what}");
            assert_eq!(collections(&path("gc.csv")), (0, 0), "{backend:?}: {what}");
        }
    }
}

/// A read finds what has arrived though nothing more has: a character put
/// together from two writes, and what else is in Rust's buffer. Nor does a
/// read of a closed port wait, which is an error.
#[test]
fn a_read_of_what_has_arrived_collects_nothing() {
    let program = "(import (scheme base) (scheme read) (scheme write))
        (define (rest n) (if (= n 0) '() (let ((c (read-char))) (cons c (rest (- n 1))))))
        (define halves (let ((c (peek-char))) (list c (read-char))))
        (define all (list (read-u8) (peek-u8) (rest 2) (read) (rest 3)))
        (close-port (current-input-port))
        (write (list halves all (guard (e (#t 'closed)) (read-char))))";
    let expected = "((#\\λ #\\λ) (97 98 (#\\b #\\c) (d) (#\\space #\\e #\\newline)) closed)";
    for backend in BOTH_BACKENDS {
        let (dir, mut child) = run(backend, program, &[EVERY_WAIT]);
        let log = dir.path().join("gc.csv");
        assert!(idle_reaches(&log, 1), "{backend:?}: the peek waits");
        let mut pipe = child.stdin.take().unwrap();
        pipe.write_all(b"\xce").unwrap();
        // Long enough for the peek to take the half that has come.
        std::thread::sleep(Duration::from_millis(100));
        pipe.write_all(b"\xbb").unwrap();
        assert!(
            idle_reaches(&log, 2),
            "{backend:?}: the first byte's read waits"
        );
        // Long enough for a read that waited too soon to show.
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(collections(&log), (2, 0), "{backend:?}: at the first byte");
        pipe.write_all(b"abc(d) e\n").unwrap();
        // The pipe is open until the program has ended.
        assert_eq!(finish(child), expected, "{backend:?}");
        assert_eq!(collections(&log), (2, 0), "{backend:?}");
        drop(pipe);
    }
}

/// A loop that reads a datum from each line waits at every line: the
/// newline that the last one left is nothing for `read`, though it is for
/// `read-char`, and a datum on the same line is there.
#[test]
fn each_datum_of_a_line_of_its_own_is_waited_for() {
    let program = "(import (scheme base) (scheme read) (scheme write))
        (let loop ((all '()))
          (let ((datum (read)))
            (if (eof-object? datum)
                (write all)
                (loop (cons (if (eq? datum 'char) (read-char) datum) all)))))";
    let lines = ["(a 1)\n", "\"b\" c \t\r\n", "char\n", "d\n"];
    for backend in BOTH_BACKENDS {
        let (dir, mut child) = run(backend, program, &[EVERY_WAIT]);
        let log = dir.path().join("gc.csv");
        for (n, line) in lines.iter().enumerate() {
            assert!(idle_reaches(&log, n + 1), "{backend:?}: before {line:?}");
            let pipe = child.stdin.as_mut().unwrap();
            pipe.write_all(line.as_bytes()).unwrap();
        }
        assert!(idle_reaches(&log, 5), "{backend:?}: before the end");
        assert_eq!(finish(child), "(d #\\newline c \"b\" (a 1))", "{backend:?}");
        assert_eq!(collections(&log), (5, 0), "{backend:?}");
    }
}

/// `(notify-idle)` has one at each call, however it is called, and answers
/// once: also under `PATINA_DETERMINISTIC=1`, since it depends on nothing
/// outside the program. Where collection is deferred it has none, as a read
/// has none: in a library that an `import` loads for `eval`.
#[test]
fn a_program_that_says_it_waits_collects_first() {
    let program = "(import (scheme base) (scheme write) (scheme file) (scheme eval)
                (scheme repl) (patina debug))
        (call-with-output-file \"waits.sld\"
          (lambda (port)
            (write '(define-library (waits)
                      (import (scheme base) (patina debug))
                      (export)
                      (begin (notify-idle)))
                   port)))
        (define nothing (if #f #f))
        (define before '())
        (define (tail) (notify-idle))
        (define (collected)
          (let ((n (cdr (assq 'collections (gc-stats)))))
            (set! before (cons n before))))
        (collected)
        (write (list (eq? nothing (notify-idle)) (eq? nothing (tail))
                     (eq? nothing (apply notify-idle '()))
                     (map (lambda (f) (eq? nothing (f))) (list notify-idle))))
        (collected)
        (eval '(import (waits)) (interaction-environment))
        (collected)
        (write (reverse before))";
    for backend in BOTH_BACKENDS {
        for value in ["", "1"] {
            let env = [EVERY_WAIT, ("PATINA_DETERMINISTIC", value)];
            let (dir, child) = run(backend, program, &env);
            let expected = "(#t #t #t (#t))(0 4 4)";
            assert_eq!(finish(child), expected, "{backend:?} {value:?}");
            let log = dir.path().join("gc.csv");
            assert_eq!(collections(&log), (4, 0), "{backend:?} {value:?}");
        }
    }
}

/// A program that comes on standard input itself is read a line at a time,
/// and a read of the rest of its line does not wait. The program's reader is
/// no wait either, though the next line is long in coming.
#[test]
fn a_read_of_the_program_s_own_line_collects_nothing() {
    for backend in BOTH_BACKENDS {
        let dir = TempDir::new().unwrap();
        let mut child = start(dir.path(), backend, &[EVERY_WAIT]);
        let pipe = child.stdin.as_mut().unwrap();
        pipe.write_all(b"(import (scheme base) (scheme write))\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        pipe.write_all(b"(define c (read-char))x(write (list c (read-line)))y\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(collections(&dir.path().join("gc.csv")), (0, 0));
        assert_eq!(finish(child), "(#\\x \"y\")", "{backend:?}");
    }
}

/// Where collection is deferred, in a library that an `import` loads for
/// `eval`, a wait neither collects nor posts a collection for later, and the
/// read answers.
#[test]
fn a_wait_where_collection_is_deferred_collects_nothing() {
    let program = "(import (scheme base) (scheme write) (scheme file) (scheme eval) (scheme repl))
        (call-with-output-file \"reads.sld\"
          (lambda (port)
            (write '(define-library (reads)
                      (import (scheme base))
                      (export two)
                      (begin (define first (read-char))
                             (define two (list first (read-char)))))
                   port)))
        (eval '(import (reads)) (interaction-environment))
        (write (eval 'two (interaction-environment)))
        (write (read-char))";
    for backend in BOTH_BACKENDS {
        let (dir, mut child) = run(backend, program, &[EVERY_WAIT]);
        let log = dir.path().join("gc.csv");
        // No sign says that the first read waits: the pause makes it likely.
        std::thread::sleep(Duration::from_millis(300));
        let pipe = child.stdin.as_mut().unwrap();
        pipe.write_all(b"ac").unwrap();
        assert!(idle_reaches(&log, 1), "{backend:?}: the last read waits");
        assert_eq!(collections(&log), (1, 0), "{backend:?}");
        child.stdin.as_mut().unwrap().write_all(b"z").unwrap();
        assert_eq!(finish(child), "(#\\a #\\c)#\\z", "{backend:?}");
    }
}

/// Under `PATINA_DETERMINISTIC=1` a read collects for no wait, since whether
/// it waits depends on its writer; a value that is not one ends the process.
#[test]
fn a_deterministic_run_collects_at_no_read() {
    let program = "(import (scheme base) (scheme write)) (write (read-char))";
    for backend in BOTH_BACKENDS {
        for (value, idle) in [("1", 0), ("0", 1), ("", 1)] {
            let env = [EVERY_WAIT, ("PATINA_DETERMINISTIC", value)];
            let (dir, mut child) = run(backend, program, &env);
            let log = dir.path().join("gc.csv");
            if idle == 0 {
                std::thread::sleep(Duration::from_millis(300));
            } else {
                assert!(idle_reaches(&log, 1), "{backend:?}: {value:?}");
            }
            child.stdin.as_mut().unwrap().write_all(b"q").unwrap();
            assert_eq!(finish(child), "#\\q", "{backend:?}: {value:?}");
            assert_eq!(collections(&log), (idle, 0), "{backend:?}: {value:?}");
        }
        let env = [EVERY_WAIT, ("PATINA_DETERMINISTIC", "yes")];
        assert_eq!(finish(run(backend, program, &env).1), "", "{backend:?}");
    }
}

/// A peak that the program drops goes back at its next wait, of its own
/// accord: the collection a read has, and the one a session has before its
/// prompt. A check build keeps what a major freed for two more
/// (`docs/GC_DESIGN.md` §3), so what goes is asked of a release build only.
#[test]
fn a_dropped_peak_goes_back_at_a_wait() {
    // 96 MB in one vector, and a read of what the heap holds.
    const DROP: &str = "(define (peak) (vector-length (make-vector 12000000 0)))
        (define (held) (cdr (assq 'committed-bytes (gc-stats))))
        (define before (begin (peak) (held)))\n";
    const LIBRARIES: &str = "(import (scheme base) (scheme write) (patina debug))\n";
    const REPORT: &str = "(write (list 'held (> before 90000000) (< (held) 30000000)))";
    // How many collections the two calls have: the second comes too soon.
    const SAID: &str = "(define (ran) (cdr (assq 'collections (gc-stats))))
        (define at (ran))
        (notify-idle)
        (define first (ran))
        (notify-idle)
        (write (list (- first at) (- (ran) first)))\n";
    let expected = |out: &str, backend: &[&str]| {
        let gone = if cfg!(debug_assertions) { "#f" } else { "#t" };
        let expected = format!("(held #t {gone})");
        assert!(out.contains(&expected), "{backend:?}: {out}");
    };
    for backend in BOTH_BACKENDS {
        let program = format!("{LIBRARIES}{DROP}(read-char)\n{REPORT}");
        let (dir, mut child) = run(backend, &program, &[]);
        let log = dir.path().join("gc.csv");
        assert!(idle_reaches(&log, 1), "{backend:?}: at a read");
        child.stdin.as_mut().unwrap().write_all(b"q").unwrap();
        expected(&finish(child), backend);
        assert_eq!(collections(&log).0, 1, "{backend:?}");

        let program = format!("{LIBRARIES}(notify-idle)\n{DROP}{SAID}{REPORT}");
        let (dir, child) = run(backend, &program, &[]);
        let out = finish(child);
        assert!(out.contains("(1 0)"), "{backend:?}: {out}");
        expected(&out, backend);
        assert_eq!(collections(&dir.path().join("gc.csv")).0, 1, "{backend:?}");

        // The session's first prompts find a small heap. The peak's own
        // brings one, and as little comes back as had been dropped by then:
        // so few are worth it after.
        let dir = TempDir::new().unwrap();
        let mut args = backend.to_vec();
        args.push("-i");
        let mut child = start(dir.path(), &args, &[]);
        let session = format!("{LIBRARIES}{DROP}");
        let log = dir.path().join("gc.csv");
        let pipe = child.stdin.as_mut().unwrap();
        pipe.write_all(session.as_bytes()).unwrap();
        assert!(idle_reaches(&log, 1), "{backend:?}: at a prompt");
        let pipe = child.stdin.as_mut().unwrap();
        pipe.write_all(format!("{REPORT}\n").as_bytes()).unwrap();
        expected(&finish(child), backend);
        assert_eq!(collections(&log).0, 1, "{backend:?}");
    }
}
