//! The GC census (#651) on both backends, through the binary.
//!
//! The census is compiled in only with `patina-core`'s `gc-census` feature,
//! so most of this file measures only when the binary has it:
//!
//! ```text
//! cargo test -p patina-repl --test gc_census --features patina-core/gc-census
//! ```
//!
//! Without the feature, the one test that runs pins what the shipped build
//! does with the census's variables: nothing.

mod common;

use common::{BOTH_BACKENDS, patina_command};
use patina_core::census::GC_CENSUS;
use std::collections::HashMap;
use tempfile::TempDir;

/// 400,000 iterations, each allocating a pair, a flonum and a closure,
/// storing a fixnum with `set-car!` and the pair with `vector-set!` into a
/// vector the program keeps: so at least 400,000 of each, enough to collect
/// by default, and nothing the loop allocated survives longer than eight
/// iterations. The flonum is out of the band that needs no box (5f.5).
const CHURN: &str = "(import (scheme base) (scheme lazy) (scheme write))
(define keep (make-vector 8 #f))
(define (churn n)
  (when (> n 0)
    (let ((p (cons (lambda () n) (* 1e300 n))))
      (set-car! p (+ n 1))
      (vector-set! keep (modulo n 8) p))
    (churn (- n 1))))
(churn 400000)
(force (delay-force (delay 1)))
(bytevector 1 2)
(expt 2 100)
(define-record-type held (make-held x) held? (x held-x))
(make-held 1)
(values 1 2)
(call/cc (lambda (k) k))
(display \"done\")
";

/// What one census run wrote: its summary's numbers and lists, its sites,
/// and its log's lines.
struct Census {
    numbers: HashMap<String, u64>,
    lists: HashMap<String, Vec<u64>>,
    sites: HashMap<String, HashMap<String, u64>>,
    type_tests: HashMap<String, [u64; 3]>,
    log: Vec<String>,
}

impl Census {
    fn list(&self, key: &str) -> &[u64] {
        self.lists
            .get(key)
            .unwrap_or_else(|| panic!("no {key} in the summary"))
    }

    /// The tests for `kind`: asked, answered by a header, yes.
    fn type_test(&self, kind: &str) -> [u64; 3] {
        self.type_tests.get(kind).copied().unwrap_or_default()
    }

    fn site(&self, name: &str, key: &str) -> u64 {
        self.sites
            .get(name)
            .and_then(|site| site.get(key))
            .copied()
            .unwrap_or(0)
    }
}

fn run(backend: &[&str], program: &str, env: &[(&str, &str)]) -> (TempDir, String) {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("program.scm"), program).unwrap();
    let mut args = backend.to_vec();
    args.push("program.scm");
    let mut command = patina_command(dir.path(), &args, env);
    for var in [
        "PATINA_GC",
        "PATINA_GC_STRESS",
        "PATINA_GC_ZEAL",
        "PATINA_GC_CENSUS_NURSERY",
    ] {
        command.env_remove(var);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("spawn patina");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "patina {args:?} failed\nstdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    (dir, stdout)
}

/// Run `program` with the census on, its summary and log in the run's
/// directory.
fn census(backend: &[&str], program: &str, env: &[(&str, &str)]) -> Census {
    let probe = TempDir::new().unwrap();
    let out = probe.path().join("census.txt");
    let log = probe.path().join("census.csv");
    let mut vars = vec![
        ("PATINA_GC_CENSUS", "1"),
        ("PATINA_GC_CENSUS_OUT", out.to_str().unwrap()),
        ("PATINA_GC_CENSUS_LOG", log.to_str().unwrap()),
    ];
    vars.extend_from_slice(env);
    let (_dir, stdout) = run(backend, program, &vars);
    assert!(stdout.contains("done"), "{backend:?}: {stdout}");
    let text = std::fs::read_to_string(&out).expect("the census wrote its summary");
    let mut census = Census {
        numbers: HashMap::new(),
        lists: HashMap::new(),
        sites: HashMap::new(),
        type_tests: HashMap::new(),
        log: std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect(),
    };
    for line in text.lines() {
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        if key == "site" {
            let (name, fields) = rest.split_once(' ').unwrap();
            let words: Vec<&str> = fields.split(' ').collect();
            let counts = words
                .chunks(2)
                .filter_map(|kv| Some((kv[0].to_owned(), kv.get(1)?.parse().ok()?)))
                .collect();
            census.sites.insert(name.to_owned(), counts);
        } else if key == "type_test" {
            let words: Vec<&str> = rest.split(' ').collect();
            let [kind, "asked", asked, "headers", headers, "yes", yes] = words[..] else {
                panic!("{line}");
            };
            let counts = [asked, headers, yes].map(|count| count.parse().unwrap());
            census.type_tests.insert(kind.to_owned(), counts);
        } else if let Some(list) = rest.strip_prefix('[').and_then(|r| r.split(']').next()) {
            let values = list
                .split(", ")
                .filter(|v| !v.is_empty())
                .map(|v| v.parse().unwrap())
                .collect();
            census.lists.insert(key.to_owned(), values);
        } else {
            let words: Vec<&str> = line.split(' ').collect();
            for kv in words.chunks(2) {
                if let [k, v] = kv
                    && let Ok(v) = v.parse()
                {
                    census.numbers.insert((*k).to_owned(), v);
                }
            }
        }
    }
    census
}

#[test]
fn without_the_feature_the_variables_change_nothing() {
    if GC_CENSUS {
        return;
    }
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("census.txt");
    let heaps = dir.path().join("heaps.log");
    for backend in BOTH_BACKENDS {
        let (_run, stdout) = run(
            backend,
            CHURN,
            &[
                ("PATINA_GC_CENSUS", "1"),
                ("PATINA_GC_CENSUS_OUT", out.to_str().unwrap()),
                ("PATINA_GC_CENSUS_HEAPS", heaps.to_str().unwrap()),
            ],
        );
        assert_eq!(stdout, "done", "{backend:?}");
        assert!(!out.exists() && !heaps.exists(), "{backend:?}");
    }
}

#[test]
fn the_census_counts_allocations_by_kind_and_stores_by_site() {
    if !GC_CENSUS {
        return;
    }
    for backend in BOTH_BACKENDS {
        let c = census(backend, CHURN, &[]);
        let total = c.numbers["alloc_total"];
        assert_eq!(
            c.list("alloc_by_arena").iter().sum::<u64>(),
            total,
            "{backend:?}"
        );
        assert_eq!(
            c.list("size_hist").iter().sum::<u64>(),
            total,
            "{backend:?}"
        );
        assert!(c.list("alloc_by_arena")[0] >= 100_000, "{backend:?}: pairs");
        assert!(c.list("obj_variant")[2] >= 100_000, "{backend:?}: flonums");
        // Each pair is two words in both layouts; each flonum a header and
        // a word in the headered one.
        assert!(c.list("bytes_by_arena")[0] == 16 * c.list("alloc_by_arena")[0]);
        assert_eq!(
            c.list("obj_variant_bytes")[2],
            16 * c.list("obj_variant")[2]
        );
        // What the bootstrap and the program allocate, by variant.
        let variant = |i: usize| c.list("obj_variant")[i];
        // The last variant, a promise's box (4g.3), which the program's
        // promises allocate: the per-variant tables have a row for it (the
        // review of 4g's stack S found them a row short, which panicked).
        assert!(variant(30) >= 1, "{backend:?}: PromiseBox");
        assert!(variant(4) >= 1, "{backend:?}: symbols");
        assert!(variant(9) >= 1, "{backend:?}: macros");
        assert!(variant(5) >= 1, "{backend:?}: bytevectors");
        assert!(variant(0) >= 1, "{backend:?}: bignums");
        assert!(variant(11) >= 1, "{backend:?}: records");
        assert!(variant(17) >= 1, "{backend:?}: values");
        // Which the tree-walker allocates none of.
        let on_the_vm = backend.is_empty();
        assert_eq!(variant(24) >= 1, on_the_vm, "{backend:?}");
        // set-car! stores a fixnum: an immediate, which a barrier's filter
        // drops. vector-set! stores the pair: the VM writes it inline.
        assert!(c.site("set_car", "total") >= 100_000, "{backend:?}");
        assert!(c.site("set_car", "imm") >= 100_000, "{backend:?}");
        let vector_stores = c.site("vector_set", "heapval") + c.site("vm_vector_set", "heapval");
        assert!(vector_stores >= 100_000, "{backend:?}: {vector_stores}");
        // A collection per log line, after the header.
        assert_eq!(
            c.log.len() as u64,
            c.numbers["collections"] + 1,
            "{backend:?}"
        );
    }
}

/// Compiled code enters nothing in the census, so a census build compiles
/// nothing, whatever it is asked for.
#[test]
fn a_census_build_compiles_nothing() {
    if !GC_CENSUS {
        return;
    }
    let program = "(import (scheme base) (scheme write) (patina debug))
(define (count n) (if (= n 0) 0 (count (- n 1))))
(count 10000)
(write (cdr (assq 'tier (jit-stats))))";
    for value in ["on", "eager"] {
        let (_dir, stdout) = run(&[], program, &[("PATINA_JIT", value)]);
        assert!(
            ["off", "absent"].contains(&stdout.trim()),
            "{value}: {stdout}"
        );
    }
}

/// Type tests are counted by the kind asked for, with whether a header had to
/// be read, which a tag of the kind's own would save (5f.1, #1058): what a
/// loop's tests add to the same loop without them. The collector asks by its
/// layout table and is not counted, so collecting more often changes
/// nothing.
#[test]
fn the_census_counts_type_tests_by_kind() {
    if !GC_CENSUS {
        return;
    }
    const TURNS: u64 = 100_000;
    // Of each kind, per turn: asked, answered by a header, yes.
    let tests = [
        (
            "(symbol? 'a) (symbol? 5) (symbol? bytes) (symbol? list)",
            [("Symbol", [4, 0, 1])],
        ),
        (
            "(bytevector? bytes) (bytevector? 'a) (bytevector? list)",
            [("Bytevector", [3, 0, 1])],
        ),
        ("(vector? vec) (vector? bytes)", [("Vector", [2, 0, 1])]),
        ("(string? \"a\") (string? 'a)", [("String", [2, 0, 1])]),
        ("(char? #\\a) (char? list)", [("Char", [2, 0, 1])]),
        (
            "(textual-port? port) (textual-port? 1/2) (textual-port? 'a)",
            [("Port", [3, 2, 1])],
        ),
        // The census's own, of what was allocated, are not the program's.
        ("(cons n n)", [("Pair", [0, 0, 0])]),
    ];
    let program = |body: &str| {
        format!(
            "(import (scheme base) (scheme write))
             (define bytes (bytevector 1)) (define list '(1)) (define vec (vector 1))
             (define port (current-output-port))
             (define (loop n) (if (> n 0) (begin {body} #f (loop (- n 1)))))
             (loop {TURNS})
             (display \"done\")"
        )
    };
    for backend in BOTH_BACKENDS {
        let without = census(backend, &program(""), &[]);
        for (body, expected) in &tests {
            let with = census(backend, &program(body), &[]);
            for (kind, per_turn) in expected {
                let (before, after) = (without.type_test(kind), with.type_test(kind));
                for ((before, after), per_turn) in before.into_iter().zip(after).zip(per_turn) {
                    // Expanding the longer body asks a few hundred more.
                    let added = after - before;
                    let expected = per_turn * TURNS;
                    assert!(
                        (expected..expected + TURNS / 50).contains(&added),
                        "{backend:?} {kind}: {added} for {expected}"
                    );
                }
            }
        }
        let often = census(backend, &program(""), &[("PATINA_GC_STRESS", "1000")]);
        assert!(often.numbers["collections"] >= 50, "{backend:?}");
        for kind in ["Pair", "Vector", "Symbol", "Identifier"] {
            let (often, seldom) = (often.type_test(kind)[0], without.type_test(kind)[0]);
            assert!(
                often.abs_diff(seldom) <= 10,
                "{backend:?} {kind}: {often}, {seldom}"
            );
        }
    }
}

/// Flonums are counted by the form `PRD/GC_PRD.md` §5's encoding gives each,
/// for K6 (#1058): the values at either edge of the band that needs no box,
/// and the ones just past it. The boxes made are those of the last class, and
/// the five shared ones, once each.
#[test]
fn the_census_counts_flonums_by_the_form_they_have() {
    if !GC_CENSUS {
        return;
    }
    const EACH: u64 = 1000;
    let classes: [&[&str]; 4] = [
        &[
            "(expt 2 -255)",
            "(- (expt 2 -255))",
            "1/3",
            "(- (expt 2 257) (expt 2 204))",
        ],
        &["0.0", "-0.0"],
        &["+inf.0", "-inf.0", "+nan.0"],
        &[
            "(- (expt 2 -255) (expt 2 -308))",
            "(expt 2 257)",
            "(- (expt 2 257))",
            "(expt 2 -1074)",
            "1e300",
        ],
    ];
    let program = format!(
        "(import (scheme base) (scheme write))
         (define (make x n) (if (> n 0) (begin (* x 1.0) (make x (- n 1)))))
         (for-each (lambda (x) (make (inexact x) {EACH})) (list {}))
         (display \"done\")",
        classes.concat().join(" ")
    );
    for backend in BOTH_BACKENDS {
        let c = census(backend, &program, &[]);
        let counted = c.list("flonum_class");
        assert_eq!(c.list("obj_variant")[2], counted[3] + 5, "{backend:?}");
        // What the start and the constants make is far less than one loop.
        let loops: Vec<u64> = counted.iter().map(|n| n / EACH).collect();
        assert_eq!(loops, classes.map(|c| c.len() as u64), "{backend:?}");
    }
}

/// Under a 16 K-allocation nursery the loop's garbage dies young: its pairs
/// and flonums survive their first collection at a few per cent at most,
/// while a list the program keeps survives whole.
#[test]
fn survival_is_measured_per_collection_interval() {
    if !GC_CENSUS {
        return;
    }
    let kept = "(import (scheme base) (scheme write))
(define (build n acc) (if (= n 0) acc (build (- n 1) (cons n acc))))
(define kept (build 200000 '()))
(display (if (= (length kept) 200000) \"done\" \"wrong\"))
";
    for backend in BOTH_BACKENDS {
        let stress = [("PATINA_GC_CENSUS_NURSERY", "16384")];
        let churn = census(backend, CHURN, &stress);
        assert!(churn.numbers["collections"] >= 10, "{backend:?}");
        let (allocated, survived) = (
            churn.list("young_alloc_class1"),
            churn.list("young_surv_class1"),
        );
        // Pair, flonum, closure: each counted as its own kind, a dead one
        // whose block died with it too (#1180).
        for class in [0, 3, 4] {
            assert!(
                allocated[class] >= 300_000,
                "{backend:?}: class {class}: {allocated:?}"
            );
            assert!(
                survived[class] * 20 <= allocated[class],
                "{backend:?}: class {class}: {survived:?} of {allocated:?}"
            );
        }
        let keep = census(backend, kept, &stress);
        let (allocated, survived) = (
            keep.list("young_alloc_class1"),
            keep.list("young_surv_class1"),
        );
        assert!(
            survived[0] * 10 >= allocated[0] * 9,
            "{backend:?}: pairs {survived:?} of {allocated:?}"
        );
    }
}

/// Vectors, strings and bytevectors the program keeps, in the small-object
/// space and in the large-object space (5d.2 and 5d.3, #1056): each counted
/// at its bytes in the blocks as it is made, and found live by every
/// collection after, which the log counts with the other granules' objects
/// (`live_pairs`). Read as the growth over the same program that keeps a
/// list of numbers.
#[test]
fn kept_arrays_are_counted_at_their_bytes_and_found_live() {
    if !GC_CENSUS {
        return;
    }
    let program = |make: &str| {
        format!(
            "(import (scheme base) (scheme write))
(define (times n make) (if (= n 0) '() (cons (make) (times (- n 1) make))))
(define kept (times 100 (lambda () {make})))
(define (churn n) (if (> n 0) (begin (cons n n) (churn (- n 1)))))
(churn 100000)
(display \"done\")
"
        )
    };
    let stress = [("PATINA_GC_CENSUS_NURSERY", "16384")];
    // A column of the log's last collection.
    let last = |census: &Census, name: &str| -> i64 {
        let column = census.log[0].split(',').position(|column| column == name);
        let row = census.log.last().expect("a collection");
        let cell = row.split(',').nth(column.expect("a column of the log"));
        cell.expect("a cell").parse().unwrap()
    };
    // A few objects more or less, from the forms' own difference.
    let near = |n: i64, exact: i64, slack: i64| (n - exact).abs() <= slack;
    for backend in BOTH_BACKENDS {
        let none = census(backend, &program("0"), &stress);
        for (make, arena, bytes, headered) in [
            ("(make-vector 10 0)", 1, 96, 88),
            ("(make-vector 2000 0)", 1, 16_016, 16_008),
            ("(make-string 10 #\\a)", 2, 48, 48),
            ("(make-string 3000 #\\a)", 2, 12_016, 12_008),
            ("(make-bytevector 10 7)", 3, 32, 32),
            ("(make-bytevector 9000 7)", 3, 9_008, 9_008),
        ] {
            let some = census(backend, &program(make), &stress);
            let grew = |key: &str, i: usize| some.list(key)[i] as i64 - none.list(key)[i] as i64;
            let kept = last(&some, "live_pairs") - last(&none, "live_pairs");
            let live = last(&some, "live_bytes") - last(&none, "live_bytes");
            for (what, n, exact, slack) in [
                ("made", grew("alloc_by_arena", arena), 100, 20),
                (
                    "bytes",
                    grew("today_bytes_by_arena", arena),
                    100 * bytes,
                    1_600,
                ),
                (
                    "headered",
                    grew("bytes_by_arena", arena),
                    100 * headered,
                    1_600,
                ),
                ("kept", kept, 100, 20),
                ("live bytes", live, 100 * headered, 1_600),
            ] {
                assert!(
                    near(n, exact, slack),
                    "{backend:?}: {make}: {what}: {n}, not {exact}"
                );
            }
        }
    }
}

/// How far `site`'s `key` grew from the census `from` to the census `to`.
fn grew(from: &Census, to: &Census, site: &str, key: &str) -> i64 {
    to.site(site, key) as i64 - from.site(site, key) as i64
}

/// `site`'s growth from `from` to `to`, as (total, with no holder).
fn site_growth(from: &Census, to: &Census, site: &str) -> (i64, i64) {
    (
        grew(from, to, site, "total"),
        grew(from, to, site, "target_unknown"),
    )
}

/// A record's re-point is a store into the record, logged at its own site
/// with the record as its holder (#834, choice C9): it can be an old record
/// given a young cell, an old-to-young edge a generational barrier must
/// see. The program defines a name it imported, which re-points its record
/// at a fresh cell of its own, and defines it again, which stores into that
/// cell, with the cell as the holder of `env_define`'s store. Each is read
/// as the growth over the same program without it, so that the load of
/// `(scheme base)`, which shares the census, cannot answer for it.
#[test]
fn a_record_repoint_is_logged_with_a_heap_holder() {
    if !GC_CENSUS {
        return;
    }
    let program = |defines: &str| {
        format!("(import (scheme base) (scheme write))\n{defines}(display \"done\")\n")
    };
    for backend in BOTH_BACKENDS {
        let none = census(backend, &program(""), &[]);
        let once = census(backend, &program("(define list-copy 0)\n"), &[]);
        let twice = census(
            backend,
            &program("(define list-copy 0)\n(define list-copy 1)\n"),
            &[],
        );
        assert_eq!(
            site_growth(&none, &once, "env_record_repoint"),
            (1, 0),
            "{backend:?}: the first define re-points the imported record, which it names"
        );
        assert_eq!(
            site_growth(&none, &once, "env_define"),
            (1, 1),
            "{backend:?}: the first define's value initialises a fresh cell, with no holder"
        );
        assert_eq!(
            site_growth(&once, &twice, "env_define"),
            (1, 0),
            "{backend:?}: the second define stores into the cell, which it names"
        );
        assert_eq!(
            site_growth(&once, &twice, "env_record_repoint"),
            (0, 0),
            "{backend:?}: a define over the namespace's own binding re-points nothing"
        );
    }
}

/// Every store into a cell is logged with the cell as its holder (#834), a
/// namespace's scoped entries' included: an introduced definition defined
/// again at its own scope set, and a template's `set!` of one. The
/// tree-walker keeps both in the global namespace's scoped table, the VM in
/// the renamed global's record. Each is read as the growth over the same
/// program without that form.
#[test]
fn a_store_into_an_introduced_definition_names_its_cell() {
    if !GC_CENSUS {
        return;
    }
    let definitions = |defines: &str| {
        format!(
            "(import (scheme base) (scheme write))
(define-syntax def-hidden
  (syntax-rules () ((_) (begin {defines}))))
(def-hidden)
(display \"done\")
"
        )
    };
    let assignment = |set: &str| {
        format!(
            "(import (scheme base) (scheme write))
(define-syntax def-getter
  (syntax-rules ()
    ((_ get set)
     (begin
       (define secret 1)
       (define-syntax get (syntax-rules () ((_) secret)))
       (define-syntax set (syntax-rules () ((_ v) (set! secret v))))))))
(def-getter get-secret set-secret!)
{set}(get-secret)
(display \"done\")
"
        )
    };
    for backend in BOTH_BACKENDS {
        let once = census(backend, &definitions("(define hidden 1)"), &[]);
        let twice = census(
            backend,
            &definitions("(define hidden 1) (define hidden 2)"),
            &[],
        );
        assert_eq!(
            site_growth(&once, &twice, "env_define"),
            (1, 0),
            "{backend:?}: defining an introduced definition again stores into its cell, \
             which it names: {:?}",
            twice.sites.get("env_define")
        );

        let read = census(backend, &assignment(""), &[]);
        let written = census(backend, &assignment("(set-secret! 7)\n"), &[]);
        let slot = site_growth(&read, &written, "env_set_slot_value");
        let scoped = site_growth(&read, &written, "env_set_scoped");
        assert_eq!(
            (slot.0 + scoped.0, slot.1 + scoped.1),
            (1, 0),
            "{backend:?}: a template's `set!` of an introduced definition stores into its cell, \
             which it names: slot {slot:?}, scoped {scoped:?}"
        );
    }
}

/// A template's `set!` the desugarer bound early stores into its linked
/// record's cell, logged at `env_set_slot_value` with the cell as its
/// holder (#837), as a store through a namespace's slot is: the VM's
/// through its pinned link-table entry (`LinkTable::assign`), the
/// tree-walker's through the record its `LinkedSet` carries
/// (`BindingLink::assign`). A store that bypassed the funnel would leave
/// the edge unlogged, which stage 7's barrier must see. Read as the growth
/// over the same program without the assignment.
#[test]
fn a_linked_assignment_names_its_records_cell() {
    if !GC_CENSUS {
        return;
    }
    let program = |set: &str| {
        format!(
            "(define-library (probe counter)
  (export counter bump!)
  (import (scheme base))
  (begin
    (define counter 0)
    (define-syntax bump!
      (syntax-rules () ((_ v) (set! counter v))))))
(import (scheme base) (scheme write) (probe counter))
{set}(display counter)
(display \"done\")
"
        )
    };
    for backend in BOTH_BACKENDS {
        let read = census(backend, &program(""), &[]);
        let written = census(backend, &program("(bump! 7)\n"), &[]);
        assert_eq!(
            site_growth(&read, &written, "env_set_slot_value"),
            (1, 0),
            "{backend:?}: a linked `set!` stores into its record's cell, which it names: {:?}",
            written.sites.get("env_set_slot_value")
        );
        assert_eq!(
            site_growth(&read, &written, "env_set_scoped"),
            (0, 0),
            "{backend:?}: and through no scoped entry"
        );
    }
}

#[test]
fn heaps_are_counted_per_process() {
    if !GC_CENSUS {
        return;
    }
    let dir = TempDir::new().unwrap();
    let heaps = dir.path().join("heaps.log");
    for backend in BOTH_BACKENDS {
        run(
            backend,
            CHURN,
            &[("PATINA_GC_CENSUS_HEAPS", heaps.to_str().unwrap())],
        );
    }
    let log = std::fs::read_to_string(&heaps).unwrap();
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["patina total=1 max_live=1 live_at_exit=1"; 2],
        "{log}"
    );
}
