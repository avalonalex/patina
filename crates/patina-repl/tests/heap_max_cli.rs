//! `--heap-max` and `PATINA_HEAP_MAX` through the command line (5e.7,
//! #1057): the heap's limit, what stays within it, and what a program that
//! cannot is told. Each on both backends, whose heaps are one kind.

mod common;

use common::patina_command;
use std::os::unix::process::ExitStatusExt;
use std::process::Output;
use tempfile::TempDir;

const BACKENDS: [&[&str]; 2] = [&[], &["--tree-walker"]];

const HEADER: &str = "(import (scheme base) (scheme write) (patina debug))
(define (stat name) (cdr (assq name (gc-stats))))
(define (repeat n thunk) (if (> n 0) (begin (thunk) (repeat (- n 1) thunk))))
";

/// Run `program`, after [`HEADER`], with `args` before the file's name and
/// `envs` set.
fn run(args: &[&str], envs: &[(&str, &str)], program: &str) -> Output {
    let dir = TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("program.scm"),
        format!("{HEADER}{program}\n"),
    )
    .unwrap();
    let mut all = args.to_vec();
    all.push("program.scm");
    patina_command(dir.path(), &all, envs)
        .output()
        .expect("spawn patina")
}

/// The same, of a program that runs to its end: what it printed.
fn printed(args: &[&str], envs: &[(&str, &str)], program: &str) -> String {
    let output = run(args, envs, program);
    assert!(output.status.success(), "{args:?} {envs:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The one line that `output`, of a program its limit stopped, has on
/// stderr.
fn stopped_with(output: &Output) -> String {
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(stderr.starts_with("patina: the heap is full: "), "{stderr}");
    assert!(
        stderr.contains("--heap-max") && stderr.contains("PATINA_HEAP_MAX"),
        "{stderr}"
    );
    stderr
}

const LIMIT: &str = "(write (stat 'heap-limit))";

/// The flag, the variable, both, neither, and a size under the floor.
#[test]
fn the_limit_is_the_flag_s_then_the_variable_s_then_the_default() {
    let variable = [("PATINA_HEAP_MAX", "64M")];
    let limits = patina_core::heap::budget::MemoryLimits::detect();
    for backend in BACKENDS {
        let with = |args: &[&'static str]| [backend, args].concat();
        let flag = with(&["--heap-max", "128M"]);
        assert_eq!(printed(&flag, &[], LIMIT), "134217728");
        assert_eq!(printed(&flag, &variable, LIMIT), "134217728");
        assert_eq!(printed(backend, &variable, LIMIT), "67108864");
        let small = with(&["--heap-max", "1"]);
        assert_eq!(printed(&small, &[], LIMIT), "16777216", "the floor");
        // A reservation too small for the default, as in a small address
        // space, cuts the limit too.
        let default = limits.default_heap_limit();
        if limits.heap_reservation_bytes() >= limits.heap_reservation_for(default) {
            let default = default.to_string();
            assert_eq!(printed(backend, &[], LIMIT), default);
            let empty = [("PATINA_HEAP_MAX", "")];
            assert_eq!(printed(backend, &empty, LIMIT), default);
        }
    }
}

/// The limit takes any size up to the machine's memory, 16 GiB, the
/// default's reservation, being no bound; and past memory it is held to it.
#[test]
fn a_limit_may_be_as_large_as_memory_and_no_larger() {
    let limits = patina_core::heap::budget::MemoryLimits::detect();
    let (Some(budget), None) = (limits.budget(), limits.address_space) else {
        eprintln!("no memory budget can be read here, or the address space is limited");
        return;
    };
    let program = "(write (stat 'heap-limit)) (display \" \") (write (stat 'memory-budget))";
    let text = printed(&["--heap-max", "17179869183G"], &[], program);
    assert_eq!(text, format!("{budget} {budget}"));
}

/// What is not a size is refused before anything runs, by the flag and by
/// the variable, on either backend.
#[test]
fn a_malformed_size_is_refused_before_anything_runs() {
    for backend in BACKENDS {
        for size in ["2MB", "lots", "-1"] {
            let flag = [backend, &["--heap-max", size]].concat();
            let variable = [("PATINA_HEAP_MAX", size)];
            for (named, output) in [
                ("--heap-max", run(&flag, &[], "(display \"ran\")")),
                (
                    "PATINA_HEAP_MAX",
                    run(backend, &variable, "(display \"ran\")"),
                ),
            ] {
                let stderr = String::from_utf8(output.stderr).unwrap();
                assert_eq!(output.status.code(), Some(1), "{size}: {stderr}");
                assert_eq!(output.stdout, b"", "{size}");
                assert!(
                    stderr.starts_with(&format!("Error: {named}: "))
                        && stderr.contains(&format!("`{size}`")),
                    "{size}: {stderr}"
                );
            }
        }
    }
    let output = run(&["--stack-max", "2M", "--heap-max", "8X"], &[], "");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

/// A program whose garbage is many times the limit stays within it, in
/// objects of every space and in a port's text. What the limit counts is
/// read at each step, so a passing excess would show.
#[test]
fn garbage_does_not_reach_the_limit() {
    let program = "
(define peak 0)
(define (note)
  (let ((held (+ (stat 'committed-bytes) (stat 'metadata-bytes) (stat 'external-bytes))))
    (if (> held peak) (set! peak held))))
(define kept (vector-map (lambda (i) (make-vector 1000 i)) (make-vector 1000 7)))
(define (cycle n thunk) (repeat n (lambda () (thunk) (note))))
(cycle 40 (lambda () (vector->list (make-vector 50000 0))))
(cycle 200 (lambda () (make-vector 60000 0)))
(cycle 200 (lambda () (make-string 100000 #\\a)))
(cycle 100 (lambda ()
  (let ((port (open-output-string)) (text (make-string 10000 #\\b)))
    (repeat 40 (lambda () (write-string text port))))))
(write (vector-ref (vector-ref kept 999) 999))
(display (if (<= peak (stat 'heap-limit)) \" within \" \" past \"))
(display (if (< 10 (stat 'collections)) 'collected (stat 'collections)))";
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "32M"]].concat();
        assert_eq!(printed(&args, &[], program), "7 within collected");
    }
}

/// A call that makes a long list has no safe point in it: what it allocates
/// past the collection's post, 5 MB here, is within the reserve.
#[test]
fn a_long_list_made_in_one_call_does_not_reach_the_limit() {
    let program = "
(define kept (make-vector 12500000 0))
(define v (make-vector 300000 0))
(repeat 100 (lambda () (vector->list v)))
(write (vector-length kept))";
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "256M"]].concat();
        assert_eq!(printed(&args, &[], program), "12500000");
    }
}

/// A table that was live at the last collection and was dropped since, and
/// then `make`, whose answer is printed with whether anything was collected
/// for it.
const AFTER_GARBAGE: &str = "
(define mib 1048576)
(define table #f)
(define table-length (* 5 mib))
(define (after-garbage make)
  (set! table (make-vector table-length 0))
  (gc)
  (set! table #f)
  (let* ((before (stat 'collections)) (made (make)))
    (write (if (< before (stat 'collections)) made (list made 'uncollected)))
    (display \" \")))
";

/// A request that the limit has no room for while the garbage of the calls
/// before it stands has a collection first, and then the room (5e.8): in
/// each kind of primitive that may make something large, called by name and
/// as a value. Each makes more than the table leaves of the limit, and less
/// than the limit. A write to a port in memory has it before the port's
/// buffer grows past the limit, which the next safe point would find only
/// afterwards.
#[test]
fn a_large_request_has_the_room_that_garbage_held() {
    let requests = "
(define big (make-bytevector (* 12 mib) 97))
(after-garbage (lambda ()
  (write-bytevector big (open-output-bytevector))
  (if (> (stat 'bytes-since-gc) mib) 'written 'collected-after)))
(set! big #f)
(define (of n x) (vector->list (make-vector n x)))
(define text (make-string mib #\\a))
(define vector-of (make-vector (quotient mib 2) 7))
(define bytes (make-bytevector mib 97))
(define make make-vector)
(after-garbage (lambda () (vector-length (make-vector (* 4 mib) 0))))
(after-garbage (lambda () (vector-length (make (* 4 mib) 0))))
(after-garbage (lambda () (string-length (make-string (* 8 mib) #\\x))))
(after-garbage (lambda () (bytevector-length (make-bytevector (* 32 mib) 0))))
(after-garbage (lambda () (string-length (apply string-append (of 7 text)))))
(after-garbage (lambda () (vector-length (apply vector-append (of 7 vector-of)))))
(after-garbage (lambda () (bytevector-length (apply bytevector-append (of 28 bytes)))))";
    let expected = "written 4194304 4194304 8388608 33554432 7340032 3670016 29360128 ";
    let program = format!("{AFTER_GARBAGE}{requests}");
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "64M"]].concat();
        assert_eq!(printed(&args, &[], &program), expected);
    }
}

/// So do the primitives that make a list of a length they are told or can
/// count, and the ones that map a string's case. A text's characters are
/// counted, not its bytes, which would be more than the limit here.
#[test]
fn a_long_list_and_a_long_string_have_the_room_that_garbage_held() {
    let requests = "
(import (scheme char))
(define long (make-list (* 3 (quotient mib 4)) 0))
(after-garbage (lambda () (length (list-copy long))))
(set! long #f)
(define text (make-string (quotient (* 11 mib) 4) #\\a))
(after-garbage (lambda () (length (make-list (* 2 mib) 0))))
(after-garbage (lambda () (string-length (string-upcase text))))
(after-garbage (lambda () (string-length (string-downcase text))))
(after-garbage (lambda () (string-length (string-foldcase text))))
(set! table-length (* 4 mib))
(set! text (string->utf8 (make-string (quotient (* 17 mib) 4) #\\x1f600)))
(after-garbage (lambda () (string-length (utf8->string text))))";
    let expected = "786432 2097152 2883584 2883584 2883584 4456448 ";
    let program = format!("{AFTER_GARBAGE}{requests}");
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "64M"]].concat();
        assert_eq!(printed(&args, &[], &program), expected);
    }
}

/// A read of a whole file asks for more than there is, often for more than
/// the limit: it has the collection that what there is needs, whose
/// characters are fewer than its bytes. What it
/// looked ahead at is read, once, and by any later read of the port.
#[test]
fn a_read_of_a_whole_file_has_the_room_that_garbage_held() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("long.txt");
    std::fs::write(&path, "x\u{1f600}".repeat(5 << 20)).unwrap();
    let program = format!(
        "(import (scheme file)){AFTER_GARBAGE}
(define (whole open read size)
  (after-garbage (lambda ()
    (let* ((port (open {path:?})) (made (read port)) (rest (read port)))
      (close-port port)
      (list (size made) (eof-object? rest))))))
(whole open-input-file (lambda (port) (read-string 1000000000 port)) string-length)
(whole open-binary-input-file
  (lambda (port) (read-bytevector 1000000000 port)) (lambda (made)
    (list (bytevector-length made) (bytevector-u8-ref made 26214399))))
(define port (open-input-file {path:?}))
(define first (read-string (* 3 mib) port))
(display (list (string-length first) (string-ref first 1) (read-char port)))"
    );
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "64M"]].concat();
        let text = printed(&args, &[], &program);
        assert_eq!(
            text,
            "(10485760 #t) ((26214400 128) #t) (3145728 \u{1f600} x)"
        );
    }
}

/// Garbage that a deep recursion makes as it returns stays within the limit
/// too, though no return of the VM's is a poll: one collects where the heap
/// is near its limit, before the 64 MiB that a posted collection may wait
/// for elsewhere (#1205).
#[test]
fn garbage_made_at_returns_stays_within_the_limit() {
    let in_the_heap = "
(define (f n)
  (if (= n 0) 0 (+ (f (- n 1)) (vector-length (make-vector 100 0)))))
(display (f 300000))";
    // A port on a string holds a copy of its text outside the heap.
    let outside = "
(define text (make-string 10000 #\\a))
(define (f n)
  (if (= n 0) 0 (+ (f (- n 1)) (if (open-input-string text) 1 0))))
(display (f 20000))";
    for backend in BACKENDS {
        for max in ["32M", "128M"] {
            let args = [backend, &["--heap-max", max]].concat();
            assert_eq!(printed(&args, &[], in_the_heap), "30000000", "{max}");
            assert_eq!(printed(&args, &[], outside), "20000", "{max}");
        }
    }
}

/// A capture of a deep stack is such a request too, full or delimited, and
/// what it captures is the program's own stack: `k` returns into it. The
/// tree-walker's capture copies no stack.
#[test]
fn a_capture_has_the_room_that_garbage_held() {
    let program = format!(
        "{AFTER_GARBAGE}
(define (deep n thunk) (if (= n 0) (thunk) (+ 1 (deep (- n 1) thunk))))
(define kept #f)
(define times 0)
(after-garbage (lambda ()
  (let ((n (deep 200000 (lambda () (call/cc (lambda (k) (set! kept k) 0))))))
    (set! times (+ times 1))
    (if (< times 3) (kept times))
    n)))
(set! kept #f)
(after-garbage (lambda ()
  (call-with-continuation-prompt (lambda ()
    (deep 200000 (lambda ()
      (call-with-composable-continuation (lambda (k) (set! kept k) 0))))))))"
    );
    let args = ["--heap-max", "64M"];
    assert_eq!(printed(&args, &[], &program), "200002 200000 ");
}

/// A program that does not handle the condition of a full heap ends as any
/// uncaught error ends one: one line that names the limit and what sets
/// another, status 1, and what it wrote to a file it has open in the file.
/// Whatever fills the heap: an object larger than the limit, one larger
/// than what is left of it, and small ones.
#[test]
fn a_program_that_fills_its_heap_ends_with_an_error() {
    for full in [
        "(make-vector 100000000000 0)",
        "(make-vector 10000000 0)",
        "(let grow ((kept '())) (grow (cons 1 kept)))",
    ] {
        for backend in BACKENDS {
            let dir = TempDir::new().unwrap();
            let program = format!(
                "(import (scheme base) (scheme file) (scheme write))
(define port (open-output-file \"out.txt\"))
(write-string \"written\" port)
(display \"before\")
{full}
(display \"after\")"
            );
            std::fs::write(dir.path().join("program.scm"), program).unwrap();
            let args = [backend, &["--heap-max", "32M", "program.scm"]].concat();
            let output = patina_command(dir.path(), &args, &[]).output().unwrap();
            assert_eq!(output.status.code(), Some(1), "{full}: {output:?}");
            let error = String::from_utf8(output.stderr).unwrap();
            assert!(error.contains("heap exhausted: "), "{error}");
            assert!(error.contains("limit of 33554432 bytes"), "{error}");
            assert!(
                error.contains("--heap-max") && error.contains("PATINA_HEAP_MAX"),
                "{error}"
            );
            assert_eq!(output.stdout, b"before", "{full}");
            let written = std::fs::read_to_string(dir.path().join("out.txt")).unwrap();
            assert_eq!(written, "written", "{full}");
        }
    }
}

/// A request that nothing may collect for is refused at once, though
/// garbage holds the room: in a procedure that a primitive calls, and with
/// no collector.
#[test]
fn a_large_request_that_nothing_may_collect_for_is_refused() {
    let request = "(guard (e ((heap-exhausted? e) 'refused)) (make-vector (* 4 mib) 0))";
    let header = format!("(import (patina limits)){AFTER_GARBAGE}");
    let nested = format!(
        "(import (prefix (only (patina internal lists) member) in-rust:)){header}
(define answer #f)
(define (inside a b) (set! answer {request}) #t)
(after-garbage (lambda () (in-rust:member 1 '(1) inside) answer))"
    );
    let alone = format!(
        "{header}(set! table (make-vector (* 5 mib) 0)) (set! table #f) (display {request})"
    );
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "64M"]].concat();
        // Nothing collects here: `after-garbage` says so of its thunk.
        let text = printed(&args, &[], &nested);
        assert_eq!(text, "(refused uncollected) ", "{backend:?}");
        assert_eq!(
            printed(&args, &[("PATINA_GC", "0")], &alone),
            "refused",
            "{backend:?}"
        );
    }
}

/// A program that catches every condition and keeps what it held uses the
/// reserve up in a few: each handler has half of what is left, and no less
/// than a few refills.
#[test]
fn a_program_that_catches_on_and_on_is_raised_a_few_conditions() {
    let program = "(define kept '())
(define (grow) (set! kept (cons 1 kept)) (grow))
(let again () (guard (e (#t (display \".\"))) (grow)) (again))";
    // Most of what this one keeps is outside the heap, and takes it past its
    // limit with no block taken.
    let outside = "(define kept '())
(define text (make-string 10000 #\\a))
(define (grow) (set! kept (cons (open-input-string text) kept)) (grow))
(let again () (guard (e (#t (display \".\"))) (grow)) (again))";
    for backend in BACKENDS {
        let args = [backend, &["--heap-max", "32M"]].concat();
        for program in [program, outside] {
            let output = run(&args, &[], program);
            stopped_with(&output);
            let caught = output.stdout.len();
            assert!((3..30).contains(&caught), "{backend:?}: {caught}");
        }
    }
}

/// Where the reserve runs out before there is a safe point to raise from,
/// the process stops, with what the program had printed out and its files
/// written: in one call that makes many small objects, which `append` does
/// not count first, and with no collector.
#[test]
fn a_program_that_uses_its_reserve_up_is_stopped() {
    let keep = "(import (scheme file))
(define port (open-output-file \"out.txt\"))
(write-string \"written\" port)
(display \"before\") (newline)
(define kept '())
(define (grow n) (if (not (= n 0)) (begin (set! kept (cons 1 kept)) (grow (- n 1)))))
";
    let append = "(grow mib) (guard (e (#t #f)) (append kept kept '()))";
    let alone = "(guard (e (#t #f)) (grow -1))";
    for backend in BACKENDS {
        for (full, envs) in [(append, &[][..]), (alone, &[("PATINA_GC", "0")])] {
            let dir = TempDir::new().unwrap();
            let program = format!("{HEADER}(define mib 1048576)\n{keep}{full}\n");
            std::fs::write(dir.path().join("program.scm"), program).unwrap();
            let args = [backend, &["--heap-max", "32M", "program.scm"]].concat();
            let output = patina_command(dir.path(), &args, envs).output().unwrap();
            let line = stopped_with(&output);
            assert!(line.contains("it needs 33"), "{line}");
            assert!(line.contains("its limit is 33554432 "), "{line}");
            assert_eq!(output.stdout, b"before\n");
            let written = std::fs::read_to_string(dir.path().join("out.txt")).unwrap();
            assert_eq!(written, "written");
        }
    }
}

/// Compiled code counts (#1354), though it is not in the heap's blocks: a
/// program that keeps every procedure it compiles is raised the condition,
/// and one that keeps none, or the last few, runs on. What it compiles, 100
/// calls a procedure, comes to several times the limit.
#[test]
fn compiled_code_counts_against_the_limit() {
    let program = |keep: &str, count: usize| {
        format!(
            "
(import (scheme eval) (patina limits))
(define env (environment '(scheme base)))
(define (calls i n)
  (if (= i 0) '() (cons (list 'vector-ref 'x (list '+ i n)) (calls (- i 1) n))))
(define kept '())
(define (keep p) {keep})
(define (compile n)
  (if (= n {count})
      'done
      (begin (keep (eval (list 'lambda '(x) (cons 'list (calls 100 n))) env))
             (compile (+ n 1)))))
(define result
  (call/cc (lambda (k)
    (with-exception-handler
      (lambda (e) (k (if (heap-exhausted? e) 'full e)))
      (lambda () (compile 0))))))
(set! kept '())
(write result)"
        )
    };
    for (backend, count) in BACKENDS.into_iter().zip([3000, 300]) {
        for (keep, expected) in [
            ("(set! kept (cons p kept))", "full"),
            ("p", "done"),
            (
                "(set! kept (list p (if (pair? kept) (car kept) #f)))",
                "done",
            ),
        ] {
            let args = [backend, &["--heap-max", "16M"]].concat();
            let printed = printed(&args, &[], &program(keep, count));
            assert_eq!(printed, expected, "{backend:?} {keep}");
        }
    }
}

/// A program that keeps 24 MiB runs under 32, and under 30.
#[test]
fn a_program_that_keeps_most_of_its_limit_still_runs() {
    let program = "
(define kept (make-vector (* 3 1048576) 0))
(repeat 100 (lambda () (vector->list (make-vector 10000 0))))
(write (vector-length kept))";
    for backend in BACKENDS {
        for max in ["32M", "30M"] {
            let args = [backend, &["--heap-max", max]].concat();
            assert_eq!(printed(&args, &[], program), "3145728", "{max}");
        }
    }
}

/// Under a real address-space limit startup succeeds, with a smaller
/// reservation, and the limit and the budget are what that leaves (5e.7's
/// acceptance). macOS refuses to set `RLIMIT_AS`, so this runs on the Linux
/// leg only.
#[cfg(target_os = "linux")]
#[test]
fn the_limit_fits_under_a_real_address_space_limit() {
    for backend in BACKENDS {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("program.scm"),
            format!("{HEADER}(write (stat 'memory-budget)) (newline) {LIMIT}\n"),
        )
        .unwrap();
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg("ulimit -S -v 4194304 && exec \"$0\" \"$@\"")
            .arg(env!("CARGO_BIN_EXE_patina"))
            .args(backend)
            .arg("program.scm")
            .env_remove("PATINA_STACK_MAX")
            .env_remove("PATINA_HEAP_MAX")
            .env("HOME", dir.path())
            .current_dir(dir.path())
            .output()
            .expect("spawn sh");
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let mut sizes = text.lines().map(|line| line.parse::<u64>().unwrap());
        let budget = sizes.next().unwrap();
        assert!(budget <= 4 << 30, "{text}");
        let limit = sizes.next().unwrap();
        assert!((16 << 20..=1 << 30).contains(&limit), "{text}");
    }
}
