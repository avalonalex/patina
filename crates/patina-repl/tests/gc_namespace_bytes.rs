//! A namespace charges the collector for its tables (#615).
//!
//! `(environment '(scheme base))` builds an environment of 267 imports whose
//! tables, about 40 KiB, are Rust allocations; the heap saw one specifier
//! slot. A loop of them reached 2.9 GiB before its first collections, where
//! chibi stays under 9 MiB. A namespace now charges its tables to the heap's
//! external bytes, once when it is made and again as they grow, and gives
//! them back when it drops, so the byte trigger (#606) collects such a loop
//! about every 8 MiB of namespaces, and L, which counts the external bytes
//! held, raises the interval for a program that keeps them.
//!
//! These run the issue's shapes through the CLI in the default GC mode, on
//! both backends, and read what the heap reports in `gc-stats`: counts, not
//! resident memory, which is what the issue measured and what the external
//! bytes stand in for.

mod common;

use common::{BOTH_BACKENDS, new_expander, patina_command};
use tempfile::TempDir;

/// The adaptive interval's floor, `heap::gc::DEFAULT_MIN_BYTES`.
const FLOOR: u64 = 8 << 20;

const IMPORTS: &str = "(import (scheme base) (scheme write) (scheme eval) (scheme repl)
        (only (scheme r5rs) scheme-report-environment null-environment)
        (patina debug))
(define (stat key) (cdr (assq key (gc-stats))))
(define (namespace-bytes)
  (let ((stats (gc-stats)))
    (- (cdr (assq 'external-bytes stats)) (cdr (assq 'host-payload-bytes stats))
       (cdr (assq 'host-frame-bytes stats)) (cdr (assq 'code-bytes stats)))))
";

/// `namespace-bytes`, in [`IMPORTS`], is `external-bytes` less
/// `host-payload-bytes`, `host-frame-bytes` and `code-bytes`, the code of
/// the forms that read it included (#1354), from one `(gc-stats)`. On
/// the tree-walker the host payload table's slab holds a closure for every
/// `let` (#990), and its room follows the closures made in the last
/// interval, not the namespaces, so the readings that hold the namespaces'
/// charge to the byte take it out, as
/// [`a_replaced_library_with_a_procedure_is_released`] takes out the
/// document tables'. They take out the frames those closures captured too,
/// external bytes since 5c.11 (#1055). The slab's figure also holds the live
/// macros' bodies, which each macro's payload charges as external bytes
/// (#1026): the imports above make the libraries' macros before any reading,
/// and the programs that read it define no macro, so a difference of two
/// readings leaves them out.
///
/// Run `program` after [`IMPORTS`] on `backend`, in the default GC mode, and
/// parse the list of counts it writes.
fn run(backend: &[&str], program: &str) -> Vec<i64> {
    let dir = TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("program.scm"),
        format!("{IMPORTS}{program}"),
    )
    .unwrap();
    let mut args = backend.to_vec();
    args.push("program.scm");
    let output = patina_command(dir.path(), &args, &[])
        .env_remove("PATINA_GC")
        .env_remove("PATINA_GC_STRESS")
        .env_remove("PATINA_GC_ZEAL")
        .output()
        .expect("spawn patina");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "patina {args:?} failed\nstdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
        .replace(['(', ')'], " ")
        .split_whitespace()
        .map(|n| {
            n.parse()
                .unwrap_or_else(|_| panic!("not a count in {stdout:?}"))
        })
        .collect()
}

/// What a loop of `n` evaluations of `form` did, from a collection before it
/// to one after it.
#[derive(Debug)]
struct Loop {
    collections: u64,
    allocated: u64,
    /// The most external bytes held above the start, sampled every 16
    /// iterations: the dead namespaces waiting for a collection.
    peak: u64,
    /// External bytes held after a collection that followed the loop, less
    /// those held before it.
    left: i64,
}

/// Every global the measurement uses is defined, and the loop expanded,
/// before the first count is read: a definition can grow the global
/// environment's tables, and a namespace charges the names defined since its
/// last growth when a table next grows (`NamespaceCharge`), so a definition
/// between the two reads of `namespace-bytes` could charge the global
/// environment there and leave `left` above zero with nothing wrong.
fn run_loop(backend: &[&str], form: &str, n: usize) -> Loop {
    let program = format!(
        "(define c0 0) (define a0 0) (define e0 0) (define peak 0) (define c1 0) (define a1 0)
(define (run)
  (let loop ((i 0))
    (when (< i {n})
      {form}
      (when (= 0 (modulo i 16))
        (set! peak (max peak (- (namespace-bytes) e0))))
      (loop (+ i 1)))))
(gc)
(set! c0 (stat 'collections))
(set! a0 (stat 'bytes-allocated))
(set! e0 (namespace-bytes))
(run)
(set! c1 (stat 'collections))
(set! a1 (stat 'bytes-allocated))
(gc)
(write (list (- c1 c0) (- a1 a0) peak (- (namespace-bytes) e0)))
(newline)"
    );
    let [collections, allocated, peak, left] = run(backend, &program)[..] else {
        panic!("{backend:?}: want four counts")
    };
    Loop {
        collections: collections as u64,
        allocated: allocated as u64,
        peak: peak as u64,
        left,
    }
}

/// The issue's loop, and its three neighbours: each discarded namespace is
/// charged, so the loop collects about every 8 MiB of them, and what it holds
/// between collections is bounded by the interval, not by the number of
/// calls. The bound is the same at four times the calls, which is the
/// issue's 80,000-against-320,000 comparison in counts. After the loop and a
/// collection the account is back where it started: every namespace that
/// died gave its bytes back.
#[test]
fn discarded_namespaces_collect_by_their_tables() {
    // Each about 32 MiB of namespaces: 40 KiB, 40 KiB, 20 KiB and 3 KiB a call.
    let loops = [
        ("(environment '(scheme base))", 800),
        (
            "(let ((e (environment '(scheme base)))) (eval '(+ 1 2) e))",
            800,
        ),
        ("(scheme-report-environment 5)", 1_600),
        ("(null-environment 5)", 11_000),
    ];
    for backend in BOTH_BACKENDS {
        for (form, n) in loops {
            for n in [n, 4 * n] {
                let r = run_loop(backend, form, n);
                let what = format!("{backend:?} {n} x {form}: {r:?}");
                assert!(r.allocated > 3 * FLOOR, "{what}");
                assert!(r.collections >= r.allocated / FLOOR / 2, "{what}");
                assert!(r.peak < 2 * FLOOR, "{what}");
                assert_eq!(r.left, 0, "{what}");
            }
        }
    }
}

/// `interaction-environment` answers one specifier for the one global
/// environment, which is charged once: a loop of it allocates nothing, so it
/// collects no more often than a loop of `(cons 1 2)`, and holds no more.
/// The issue's 1,000,000 calls, so that the `cons` loop, 16 MB of pairs,
/// collects and the comparison can fail: a specifier a call, 72 MB of them,
/// collected eight times.
#[test]
fn the_interaction_environment_is_charged_once() {
    let program = "(define (measure thunk)
  (gc)
  (let ((c0 (stat 'collections)) (a0 (stat 'bytes-allocated)) (e0 (namespace-bytes)))
    (let loop ((i 0))
      (when (< i 1000000) (thunk) (loop (+ i 1))))
    (list (- (stat 'collections) c0) (- (stat 'bytes-allocated) a0)
          (- (namespace-bytes) e0))))
(write (list (if (eq? (interaction-environment) (interaction-environment)) 1 0)
             (measure (lambda () (interaction-environment)))
             (measure (lambda () (cons 1 2)))))
(newline)";
    for backend in BOTH_BACKENDS {
        let counts = run(backend, program);
        let [
            same,
            ie_collections,
            ie_allocated,
            ie_external,
            cons_collections,
            cons_allocated,
            _,
        ] = counts[..]
        else {
            panic!("{backend:?}: want seven counts, got {counts:?}")
        };
        let what = format!("{backend:?}: {counts:?}");
        assert_eq!(same, 1, "{what}");
        assert!(cons_collections >= 1, "{what}");
        assert!(ie_collections <= cons_collections, "{what}");
        assert!(ie_allocated <= cons_allocated, "{what}");
        assert_eq!(ie_external, 0, "{what}");
    }
}

/// Namespaces a program keeps are live bytes, which raise the interval: 2,200
/// kept environments, about 80 MB, collect twice (three times until 5e.4's
/// boost, #1057, put the third past the end), where a trigger that left their
/// tables out of L would collect at every 8 MiB of them, nine times. An
/// environment is about 37 KB with its binding records since #834, where it
/// was about 41 KB.
#[test]
fn kept_namespaces_raise_the_interval() {
    let program = "(gc)
(define c0 (stat 'collections))
(define a0 (stat 'bytes-allocated))
(define kept '())
(let loop ((i 0))
  (when (< i 2200)
    (set! kept (cons (environment '(scheme base)) kept))
    (loop (+ i 1))))
(write (list (- (stat 'collections) c0) (- (stat 'bytes-allocated) a0) (stat 'live-bytes)))
(newline)";
    for backend in BOTH_BACKENDS {
        let counts = run(backend, program);
        let [collections, allocated, live] = counts[..] else {
            panic!("{backend:?}: want three counts, got {counts:?}")
        };
        let what = format!("{backend:?}: {counts:?}");
        assert!(allocated as u64 > 2200 * 30_000, "{what}");
        assert!(collections >= 2, "{what}");
        // L counted the namespaces: the first collection, at the floor, found
        // them all live, and so did the second, after twice that.
        assert!(live as u64 > 3 * FLOOR, "{what}");
        assert!(
            (collections as u64) * 2 < allocated as u64 / FLOOR,
            "{what}"
        );
    }
}

/// A namespace charges for its tables as they grow after it is made: the
/// global environment, defined into under `eval`, is charged each slot and
/// its name. Frames are not namespaces, and a program that only calls and
/// binds charges them nothing there: read at the bottom of a recursion, where
/// the tree-walker holds 200 frames, each a call's or a `let`'s, that the
/// pending `(+ n …)` needs. The tree-walker's `let` closures charge the
/// host payload table's slab (#990) and the frames they capture
/// (`host-frame-bytes`, external bytes too since 5c.11, #1055), which
/// `namespace-bytes` takes out. Those frames are charged beside it: at the
/// bottom of one recursion, the 100 calls' frames that its `let`s captured
/// on the tree-walker, and none on the VM.
#[test]
fn a_namespace_charges_its_growth_and_a_frame_nothing() {
    // Each measurement is a procedure, expanded before it runs, so that what
    // expanding a form installs in the global environment is not counted.
    let program = "(define frame-peak 0)
(define (deep n e0)
  (if (= n 0)
      (begin (set! frame-peak (max frame-peak (- (namespace-bytes) e0))) 0)
      (+ n (let ((m (- n 1))) (deep m e0)))))
(define (frames)
  (let ((e0 (namespace-bytes)))
    (let loop ((i 0)) (when (< i 1000) (deep 100 e0) (loop (+ i 1))))
    frame-peak))
(define (captured)
  (gc)
  (let* ((s0 (gc-stats))
         (s1 (let down ((n 100))
               (if (= n 0) (gc-stats) (let ((m (- n 1))) (let ((r (down m))) r)))))
         (grown (lambda (key) (- (cdr (assq key s1)) (cdr (assq key s0))))))
    (list (grown 'host-frame-bytes)
          (- (grown 'external-bytes) (grown 'host-payload-bytes) (grown 'host-frame-bytes)))))
(define (globals)
  (let ((e0 (namespace-bytes)))
    (let loop ((i 0))
      (when (< i 2000)
        (eval (list 'define (string->symbol (string-append \"g\" (number->string i))) i)
              (interaction-environment))
        (loop (+ i 1))))
    (- (namespace-bytes) e0)))
(define charged (append (list (frames) (globals)) (captured)))
(write charged)
(newline)";
    for backend in BOTH_BACKENDS {
        let counts = run(backend, program);
        let [frames, globals, captured, rest] = counts[..] else {
            panic!("{backend:?}: want four counts, got {counts:?}")
        };
        let what = format!("{backend:?}: {counts:?}");
        assert_eq!(frames, 0, "{what}");
        // A slot of 24 bytes and a name of at least 17, each.
        assert!(globals >= 2000 * 41, "{what}");
        // Each `let` of the recursion captured a frame that binds a
        // parameter, over 500 bytes of it.
        if backend.is_empty() {
            assert_eq!(captured, 0, "{what}");
        } else {
            assert!(captured >= 100 * 500, "{what}");
        }
        assert_eq!(
            rest, 0,
            "in `external-bytes` whole, and nothing else: {what}"
        );
    }
}

/// A macro that introduces a top-level definition, expanded again and again
/// in one namespace, as the steady-state lane's `hidden-define` does (#833).
/// While each expansion's procedure is kept, so is its definition, and with
/// it what the namespace holds for it in Rust: on the tree-walker a binding
/// in the spelling's list of scoped bindings and a position in its index,
/// about 97 bytes an expansion at those buffers' capacities; on the VM a
/// renamed global's name and its entry beside its record, about 128 bytes,
/// and its identity and index, about 97 more. All of it is in
/// `external-bytes`, read between 2,000 and 8,000 expansions, the lane's N
/// and 4N, after two collections. On `main` before #833 the tree-walker
/// charged none of it and the VM only the global.
///
/// And once nothing reaches the definitions, the collections give all of it
/// back (5c.9, #1055), but for the capacity a table keeps for what is left.
/// Less the host payload table's slab, which keeps the capacity its peak of
/// closures took on the tree-walker (#1009).
///
/// The new expander (#1640) has a syntax object for each definition, and the
/// table of their scopes keeps its room while one of the newest lives. So its
/// first reading is taken after as many expansions as will follow.
#[test]
fn macro_introduced_definitions_are_charged() {
    let peak = match new_expander() {
        true => "(expand 8000) (set! kept '())",
        false => "",
    };
    let program = "(define env (interaction-environment))
(define e2000 0)
(define e8000 0)
(define kept '())
(eval '(define-syntax def-counter
         (syntax-rules ()
           ((_ name) (begin (define state 0)
                            (define (name) (set! state (+ state 1)) state)))))
      env)
(define (expand n)
  (let loop ((i 0))
    (when (< i n)
      (eval '(def-counter counter) env)
      (eval '(counter) env)
      (set! kept (cons (eval 'counter env) kept))
      (loop (+ i 1)))))
(define (settled) (gc) (gc) (namespace-bytes))
PEAK
(expand 1)
(define e1 (settled))
(expand 1999)
(set! e2000 (settled))
(expand 6000)
(set! e8000 (settled))
(set! kept '())
(define e0 (settled))
(write (list e1 e2000 e8000 e0))
(newline)"
        .replace("PEAK", peak);
    // Both backends are read before either is judged, so that a failure
    // shows what each charged.
    let mut short = Vec::new();
    for (backend, least) in BOTH_BACKENDS.into_iter().zip([200, 80]) {
        let counts = run(backend, &program);
        let [at_1, at_2000, at_8000, let_go] = counts[..] else {
            panic!("{backend:?}: want four counts, got {counts:?}")
        };
        // What the first expansion's own code and tables took is in `at_1`.
        if let_go > at_1 + 4096 {
            short.push(format!(
                "{backend:?}: {let_go} bytes once every counter was let go, {at_1} with one held"
            ));
        }
        let per_expansion = (at_8000 - at_2000) / 6000;
        if per_expansion < least {
            short.push(format!(
                "{backend:?}: {per_expansion} bytes an expansion from {at_2000} to {at_8000}, \
                 want at least {least}"
            ));
        }
    }
    assert!(short.is_empty(), "{}", short.join("\n"));
}

/// A specifier's namespace lives while code compiled in it does (decision 26
/// on #782, #834): 200 closures, each `eval`'d in a fresh
/// `(environment '(scheme base))` whose specifier the program does not keep.
/// While the closures live, each one's namespace stays charged and counted:
/// one specifier's charge, about 32 KB once its import links and owners
/// went with #834, calibrated here from one environment made and dropped
/// first; once they are dropped and collected, every charge is given back
/// and every namespace uncounted. On the VM the unit holds it: each
/// closure's code id reports its unit, whose link table holds the namespace
/// it was linked in, and a closure holds no environment (#836); the lambda
/// names no global, so its table links no record, and only the table's
/// namespace edge holds the namespace. On the tree-walker a closure's
/// captured environment holds it. The binding records keep both: the
/// namespace's records die with it, and nothing else holds it.
#[test]
fn a_specifier_namespace_lives_while_code_compiled_in_it_does() {
    let program = "(define closures '())
(define one #f)
(define before 0)
(define ns-before 0)
(define one-charge 0)
(define ns-one 0)
(define base 0)
(define ns-base 0)
(define held 0)
(define ns-held 0)
(define after 0)
(define ns-after 0)
(define (make n)
  (let loop ((i 0))
    (when (< i n)
      (set! closures (cons (eval '(lambda () 'compiled) (environment '(scheme base)))
                           closures))
      (loop (+ i 1)))))
(define (settled) (gc) (gc) (namespace-bytes))
(set! before (settled))
(set! ns-before (stat 'namespaces))
(set! one (environment '(scheme base)))
(set! one-charge (- (settled) before))
(set! ns-one (- (stat 'namespaces) ns-before))
(set! one #f)
(set! base (settled))
(set! ns-base (stat 'namespaces))
(make 200)
(set! held (settled))
(set! ns-held (stat 'namespaces))
(set! closures '())
(set! after (settled))
(set! ns-after (stat 'namespaces))
(write (list one-charge ns-one base held ns-base ns-held after ns-after))
(newline)";
    for backend in BOTH_BACKENDS {
        let counts = run(backend, program);
        let [
            one_charge,
            ns_one,
            base,
            held,
            ns_base,
            ns_held,
            after,
            ns_after,
        ] = counts[..]
        else {
            panic!("{backend:?}: want eight counts, got {counts:?}")
        };
        let what = format!("{backend:?}: {counts:?}");
        assert_eq!(ns_one, 1, "one specifier is one namespace: {what}");
        assert!(one_charge >= 20_000, "{what}");
        assert!(
            (held - base) * 100 >= 95 * 200 * one_charge,
            "200 namespaces held, each about one specifier's charge: {what}"
        );
        assert_eq!(ns_held - ns_base, 200, "{what}");
        assert_eq!(after, base, "{what}");
        assert_eq!(ns_after, ns_base, "{what}");
    }
}

/// A library redefined and imported again gives its old namespace back
/// (#834): the program's import names the new export's cell, and nothing
/// holds the old namespace once the registry replaces it, where an import
/// owner held every replaced one before. The library's procedure refers to
/// itself, so its code holds the library's namespace too, and that goes with
/// it: on the VM its unit's link table holds the namespace and links `f`'s
/// record, whose cell holds the procedure, a cycle no root reaches once the
/// registry lets the library go, since a link table is traced only by the
/// code id of a frame, a marked closure or the running code (#836). The
/// steady-state lane's `library-stream` shape, in file mode: after the
/// redefinition and two collections the namespaces are counted and charged
/// as they were before it. The document tables' charge (#791) is taken out
/// of the reading: it follows the locations that live, which the second
/// load's forms need not leave as the first's did. So is the host payload
/// table's: it follows its highest live entry (5c.5, #1055), and on the
/// tree-walker the new `f`'s is made while the old one's is still held.
#[test]
fn a_replaced_library_with_a_procedure_is_released() {
    let program = "(define ns0 0)
(define ext0 0)
(define ns1 0)
(define ext1 0)
(define-library (stream lib) (import (scheme base)) (export f) (begin (define (f) f)))
(import (stream lib))
(gc)
(gc)
(set! ns0 (stat 'namespaces))
(set! ext0 (- (namespace-bytes) (stat 'document-bytes)))
(define-library (stream lib) (import (scheme base)) (export f) (begin (define (f) f)))
(import (stream lib))
(gc)
(gc)
(set! ns1 (stat 'namespaces))
(set! ext1 (- (namespace-bytes) (stat 'document-bytes)))
(write (list ns0 ns1 ext0 ext1 (if (eq? (f) f) 1 0)))
(newline)";
    for backend in BOTH_BACKENDS {
        let counts = run(backend, program);
        let [ns0, ns1, ext0, ext1, same] = counts[..] else {
            panic!("{backend:?}: want five counts, got {counts:?}")
        };
        let what = format!("{backend:?}: {counts:?}");
        assert_eq!(same, 1, "the new library's `f`: {what}");
        assert_eq!(ns1, ns0, "the replaced namespace was released: {what}");
        assert_eq!(ext1, ext0, "and gave its charge back: {what}");
    }
}

/// The heap's list of placeholder stores holds no namespace (#836's M2):
/// 200 procedures, each `eval`'d in a fresh `(environment '(scheme base))`
/// whose specifier the program does not keep, read a name nothing binds,
/// which the VM links, at load, to a placeholder in that namespace's store,
/// and the store goes on the heap's list. Once the procedures are dead, two
/// collections let their units go, and with them every namespace, whose
/// store leaves the list as it drops and gives its charge back: the
/// namespaces are counted and charged as they were before the loop. A list
/// that kept a dropped store would leave its charge, and one that held its
/// namespace the namespace too. The tree-walker makes no placeholder, and
/// its namespaces go with their closures. Every variable is defined, and
/// the loop expanded, before the first reading, for `run_loop`'s reason.
#[test]
fn the_placeholder_list_holds_no_namespace() {
    let program = "(define ns0 0)
(define ext0 0)
(define ns1 0)
(define ext1 0)
(define (make n)
  (let loop ((i 0))
    (when (< i n)
      (eval '(lambda () unbound-k) (environment '(scheme base)))
      (loop (+ i 1)))))
(define (settled) (gc) (gc) (namespace-bytes))
(make 1)
(set! ext0 (settled))
(set! ns0 (stat 'namespaces))
(make 200)
(set! ext1 (settled))
(set! ns1 (stat 'namespaces))
(write (list ns0 ns1 ext0 ext1))
(newline)";
    for backend in BOTH_BACKENDS {
        let counts = run(backend, program);
        let [ns0, ns1, ext0, ext1] = counts[..] else {
            panic!("{backend:?}: want four counts, got {counts:?}")
        };
        let what = format!("{backend:?}: {counts:?}");
        assert_eq!(ns1, ns0, "the specifiers' namespaces were released: {what}");
        assert_eq!(ext1, ext0, "and gave their charges back: {what}");
    }
}
