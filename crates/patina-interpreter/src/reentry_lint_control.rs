//! Positive control for the workspace `clippy.toml`'s re-entry rule (#622).
//!
//! Every entry of `disallowed-methods` that this crate can name is called
//! here once, under an `expect` of its own. Deleting or misspelling an entry
//! leaves its `expect` unfulfilled, and clippy fails. That covers a misspelled
//! crate name too, which clippy otherwise ignores without a word: a path into
//! a crate the linted crate does not depend on is skipped, and this crate
//! depends on every crate the list names.
//!
//! The private entries (`across_reentry`, `run_loop_until`, `run_trampoline`,
//! `run_synchronously` and the rest) cannot be named from here. Their own
//! call sites carry `expect`s, and a private entry left with no call site is
//! dead code, which rustc reports.
//!
//! Nothing here runs: each probe is a closure the test builds and drops.
//!
//! `std::thread_local` (disallowed-macros) is the other half. Clippy takes
//! that lint only at a crate root, so a crate that has one lists its statics
//! in one crate-root `expect`, which every later invocation in the crate also
//! fulfils: the lint alone would let a new one through. The second test here
//! reads each crate's sources and holds the statics they declare to the list
//! that `expect`'s reason gives, so a static added or removed without its
//! line in the reason fails.
//!
//! The rest of the threading-readiness check (C9, #711; `PRD/GC_PRD.md`
//! §18.6) reads the sources the same way: no crate declares a `static mut`,
//! and no `HeapObjectData` payload holds an `Rc`, a `RefCell` or a `Cell`
//! beyond the ones `SHARED_PAYLOADS` lists. Each scan has a positive
//! control. Beside it, `DROP_PAYLOADS` holds the payload fields that still
//! need `Drop`, each with the stage-5 sub-stage that takes it out: GC stage
//! 4g's gate (#1027).
//!
//! The re-entry reasons are scanned too (#948, 4e.8a). Every
//! `#[expect(clippy::disallowed_methods, reason = …)]` outside this file
//! opens its reason with one or more tags from a closed vocabulary
//! ([`REENTRY_TAGS`]) naming what keeps the site sound, and the count of each
//! tag is pinned: a site added, removed or re-argued moves a count, and the
//! test names the tag, so the change is made on purpose. Since 4e.8b one
//! nested loop collects, the one a load stub's `LoadLibraryAtCall` starts
//! with the driver it lends (Q3 on #782, #948), and its sites carry a tag of
//! their own, `stub-lent`. The lend itself, `lend_for_load`, has one caller,
//! that instruction's `load_at_call`, which a scan here holds it to.

use crate::{Backend, Environment, Evaluator, Interpreter, TaggedValue, VmBackend};
use patina_primitives::ApplyContext;
use patina_tree_walker::CpsEvaluator;
use patina_vm::runtime::{LoadedUnit, VmState};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

type Vm = Interpreter<VmBackend>;

#[test]
fn every_nameable_entry_is_matched() {
    // patina-primitives
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |c: &dyn ApplyContext| c.apply_proc(TaggedValue::NULL, Vec::new());
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |c: &dyn ApplyContext, env: &Rc<Environment>| c.eval_expr(TaggedValue::NULL, env);

    // patina-vm
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |s: &mut VmState, u: LoadedUnit| patina_vm::runtime::execute(s, u);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend| b.load_library(&[]);

    // patina-tree-walker
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |c: &CpsEvaluator<'_>, e: &patina_core::CpsExpr| c.eval(e);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |c: &CpsEvaluator<'_>, e: Rc<patina_core::CpsExpr>, env: Rc<Environment>| {
        c.eval_in_env(e, env)
    };
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |c: &CpsEvaluator<'_>| c.apply_from_direct_tagged(TaggedValue::NULL, Vec::new());
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |e: &crate::CoreExpr,
             literals: patina_core::LiteralPool,
             env: Rc<Environment>,
             ev: &Evaluator| { patina_tree_walker::eval_cps(e, literals, env, ev) };
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |ev: &Evaluator| ev.load_library(&[]);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |ev: &Evaluator| ev.eval_inline_define_library(TaggedValue::NULL);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |ev: &Evaluator, set: &patina_frontend::ImportSet, env: &Rc<Environment>| {
        ev.process_import_for_eval(set, env)
    };

    // patina-runtime
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend, env: &Rc<Environment>| b.eval(TaggedValue::NULL, env);
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend| b.eval_global(TaggedValue::NULL);
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend, env: &Rc<Environment>, map: &Rc<RefCell<crate::SourceMap>>| {
        b.eval_with_source_map(TaggedValue::NULL, env, map)
    };
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend| b.call(TaggedValue::NULL, &[]);
    // the handle methods (#839)
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend, e: &crate::OwnedEnvironment, d: &crate::Owned| b.eval_in(e, d, None);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |b: &VmBackend, f: &crate::Owned| b.call_owned(f, &[]);

    // patina-interpreter: a host's call of a procedure (#710)
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &mut Vm, f: &crate::Owned| i.call(f, &[]);

    // patina-interpreter: the twins that answer a handle (#605)
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_str_owned("");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_str_with_source_name_owned("", "");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm, env: &crate::OwnedEnvironment| i.eval_str_in_env("", "", env);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_owned("");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_resilient_owned("");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_with_source_name_owned("", "");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm, fold_case: &mut bool| i.eval_program_with_fold_case_owned("", "", fold_case);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm, fold_case: &mut bool, env: &crate::OwnedEnvironment| {
        i.eval_program_in_env("", "", fold_case, env)
    };
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_resilient_with_source_name_owned("", "");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm, env: &crate::OwnedEnvironment| i.eval_str_in(env, "");
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm, env: &crate::OwnedEnvironment| i.eval_program_in(env, "");

    // patina-interpreter: the bare-value forms, deprecated until stage 5e
    // removes them (#605)
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_str("");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_str_with_source_name("", "");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_str_tracked("");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program("");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_resilient("");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_with_source_name("", "");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm, fold_case: &mut bool| i.eval_program_with_fold_case("", "", fold_case);
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_tracked("");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_resilient_tracked("");
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |i: &Vm| i.eval_program_resilient_with_source_name("", "");

    // patina-interpreter's deprecated adapters
    #[cfg(feature = "legacy-pipeline")]
    {
        use crate::legacy::Pipeline;
        #[expect(clippy::disallowed_methods, reason = "positive control")]
        let _ = |p: &dyn Pipeline, env: &Rc<Environment>| p.eval("", env);
        #[expect(clippy::disallowed_methods, reason = "positive control")]
        let _ = |p: &dyn Pipeline, env: &Rc<Environment>| p.eval_program("", env);
        #[allow(deprecated)]
        #[expect(clippy::disallowed_methods, reason = "positive control")]
        let _ = |i: &crate::SimpleInterpreter| i.eval_str("");
        #[allow(deprecated)]
        #[expect(clippy::disallowed_methods, reason = "positive control")]
        let _ = |i: &crate::SimpleInterpreter| i.eval_program("");
    }

    // patina-core
    #[allow(deprecated)]
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |parent: Rc<Environment>| Environment::with_parent(parent);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |parent: Rc<Environment>| Environment::child_frame(parent);
    #[expect(clippy::disallowed_methods, reason = "positive control")]
    let _ = |parent: Rc<Environment>| Environment::for_temporaries(parent);
}

/// Every crate's `thread_local!` statics are the ones its crate root's
/// `#![expect(clippy::disallowed_macros, reason = …)]` names, no more and no
/// fewer: the list is what the threading-readiness check (C9) reads, and the
/// lint cannot keep it whole by itself.
#[test]
fn every_thread_local_is_listed_at_its_crate_root() {
    let mut declared_anywhere = 0;
    for dir in crate_dirs() {
        let src = dir.join("src");
        let mut declared = BTreeSet::new();
        for file in rust_files(&src) {
            let text = std::fs::read_to_string(&file).expect("read a source file");
            declared.extend(thread_local_statics(&text));
        }
        let listed: BTreeSet<String> = ["lib.rs", "main.rs"]
            .iter()
            .filter_map(|root| std::fs::read_to_string(src.join(root)).ok())
            .flat_map(|text| listed_statics(&text))
            .collect();
        assert_eq!(
            declared,
            listed,
            "{}: the `thread_local!` statics in src/ (left) and the ones the crate root's \
             `disallowed_macros` expect names (right) differ; name each static there with what \
             it holds (#622)",
            dir.display()
        );
        declared_anywhere += declared.len();
    }
    // The scan itself is under test: it must find the statics that exist.
    assert!(declared_anywhere >= 10, "found {declared_anywhere} statics");
}

/// No crate declares a `static mut` (C9): it is state no carrier owns, which
/// a build with more than one carrier could not share. Nothing is listed.
#[test]
fn no_crate_declares_a_static_mut() {
    let mut found = Vec::new();
    let mut scanned = 0;
    for dir in crate_dirs() {
        for file in rust_files(&dir) {
            let text = std::fs::read_to_string(&file).expect("read a source file");
            scanned += 1;
            found.extend(
                static_muts(&text)
                    .into_iter()
                    .map(|line| format!("{}: {}", file.display(), line.trim())),
            );
        }
    }
    assert!(
        found.is_empty(),
        "a `static mut` is state no carrier owns (C9, #711): make process-wide state an \
         atomic, a `OnceLock` or a `Mutex`, and keep a heap's or a carrier's state in it: \
         {found:#?}"
    );
    // The scan itself is under test: it must read the workspace.
    assert!(scanned >= 300, "scanned {scanned} files");
}

/// The `HeapObjectData` payloads that hold an `Rc`, a `RefCell` or a `Cell`,
/// as `Variant.field`, or `Variant.0` for a tuple variant's (an `Interior`,
/// a `RefCell` only core could borrow, until 4g.6 deleted it, #1024). Rule 3 (`PRD/GC_PRD.md` §18.2) takes them out of the
/// heap by stage 5 (§18.3), and an entry comes off as its payload goes. A new
/// one is added on purpose: the test below fails until it is listed (C9).
const SHARED_PAYLOADS: &[&str] = &[
    "Procedure.0",
    "Symbol.0",
    // The unit's link table, which every member's descriptor holds and
    // traces (#943), and the code body no longer does (4e.6, #946, C11):
    // stage 5 takes it out of the payload.
    "VmCode.links",
];

/// The payloads of `HeapObjectData` holding an `Rc`, a `RefCell` or a
/// `Cell` are the ones `SHARED_PAYLOADS` lists (C9). The scan reads
/// each payload's type as written, so a type that wraps one inside a struct
/// of its own is beyond it unless `SHARED_WRAPPERS` names the struct.
#[test]
fn heap_payloads_hold_no_new_shared_state() {
    let heap = Path::new(env!("CARGO_MANIFEST_DIR")).join("../patina-core/src/heap/mod.rs");
    let text = std::fs::read_to_string(heap).expect("read the heap's source");
    let found: BTreeSet<String> = shared_payloads(&text, SHARED_WRAPPERS)
        .into_iter()
        .collect();
    let listed: BTreeSet<String> = SHARED_PAYLOADS.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        found, listed,
        "the payloads of `HeapObjectData` holding an `Rc`, `RefCell` or `Cell` \
         (left) and `SHARED_PAYLOADS` (right) differ. A new one is shared state that rule 3 \
         (`PRD/GC_PRD.md` §18.2) takes out by stage 5 (C9, #711): keep it out of the payload \
         where it can be, and list it where not. One that has gone comes off the list"
    );
}

/// The `HeapObjectData` payload fields whose type needs `Drop`, each with
/// the stage-5 sub-stage that takes it out of the payload (`PRD/GC_PRD.md`
/// §19 row 5): GC stage 4g's gate, the owner's ruling Q1 (a) of 2026-12-04
/// (#1027). A sweep that frees such an object runs Rust code, and stage 5's
/// blocks hold none (§6). 5c moves procedures and the fixed-size kinds
/// (§6's condition, host handle, record type and descriptors), 5d vectors,
/// bytevectors, bignums, records, values and 4e's continuation objects. The
/// census reports the share of allocations these variants take (K9;
/// `scripts/gc_census.py`). A field that comes to need `Drop` is added on
/// purpose, with its owner: the test below fails until it is listed.
const DROP_PAYLOADS: &[(&str, &str)] = &[
    ("BigInt.0", "5d"),
    // A ratnum is a fixed-size kind, but what needs `Drop` is its bignum
    // limbs, which move with the bignums.
    ("Rational.0", "5d"),
    ("Symbol.0", "5c"),
    ("Bytevector.0", "5d"),
    // §6's condition: header(kind), message, irritants, extra.
    ("Exception.kind", "5c"),
    ("Exception.message", "5c"),
    ("Exception.irritants", "5c"),
    ("Procedure.0", "5c"),
    // §6's host handle: header(kind), host id, optional literal vector.
    ("Macro.literals", "5c"),
    ("RecordType.fields", "5c"),
    ("Record.fields", "5d"),
    ("Values.0", "5d"),
    ("VmClosure.free_vars", "5c"),
    // The descriptors (§11.2): its constants, and the unit's link table.
    ("VmCode.constants", "5c"),
    ("VmCode.links", "5c"),
    ("VmContinuation.words", "5d"),
    ("VmDelimitedContinuation.words", "5d"),
];

/// GC stage 4g's gate (#1027): the payload fields that need `Drop`, as the
/// compiler answers for each field's type
/// (`patina_core::heap::payload_fields_needing_drop`), are the ones
/// `DROP_PAYLOADS` lists, each owned by 5c or 5d; and every shared payload
/// is among them, since an `Rc` needs `Drop`.
#[test]
fn heap_payloads_needing_drop_are_listed_with_their_owners() {
    let found: BTreeSet<&str> = patina_core::heap::payload_fields_needing_drop()
        .into_iter()
        .collect();
    let listed: BTreeSet<&str> = DROP_PAYLOADS.iter().map(|(field, _)| *field).collect();
    assert_eq!(
        found, listed,
        "the payload fields of `HeapObjectData` that need `Drop` (left) and `DROP_PAYLOADS` \
         (right) differ. A new one owns a Rust value that stage 5 has to take out (#1027): \
         keep it plain where it can be, and list it with its stage-5 owner where not. One \
         made plain comes off the list"
    );
    assert_eq!(listed.len(), DROP_PAYLOADS.len(), "each field listed once");
    for (field, owner) in DROP_PAYLOADS {
        assert!(matches!(*owner, "5c" | "5d"), "{field}: owner {owner}");
    }
    for shared in SHARED_PAYLOADS {
        assert!(
            listed.contains(shared),
            "{shared} is shared, so it needs `Drop`"
        );
    }
}

/// Positive control: the scan finds a `static mut` declared outside a
/// comment, and not one in a comment, a `static` or a `&'static mut`. The
/// declaration is put together here, so that the workspace scan does not
/// find this file.
#[test]
fn the_static_scan_finds_a_static_mut() {
    let declaration = format!("pub {} mut COUNTER: u32 = 0;", "static");
    let text = format!(
        "// {declaration}\n\
         static COUNT: AtomicU32 = AtomicU32::new(0);\n\
         fn leak() -> &'static mut u32 {{ Box::leak(Box::new(0)) }}\n\
         {declaration}\n"
    );
    assert_eq!(static_muts(&text), [declaration]);
}

/// Positive control: the payload scan finds a struct variant's `RefCell`
/// field, a tuple variant's `Rc`, one that rustfmt split over lines and a
/// wrapper it was told holds shared state, and passes the rest, comments
/// and attributes among them.
#[test]
fn the_payload_scan_finds_new_shared_state() {
    let text = "pub enum HeapObjectData {
    Pair(TaggedValue, TaggedValue),
    /// A counter. An `Rc<str>` in a comment is not a payload.
    #[allow(dead_code)]
    Counter {
        hits: RefCell<u32>,
        name: String, // nor is a Cell<u8> here
    },
    Shared(TaggedValue, Rc<str>),
    Split(
        std::collections::HashMap<String, std::rc::Rc<crate::port::Port>>,
    ),
    Callback(Box<dyn Fn(TaggedValue) -> TaggedValue>),
    Counted(Arc<RefCellCount>),
    Carrying {
        words: Box<[TaggedValue]>,
        relinks: Box<[crate::binding_record::CarriedRelink]>,
        other: Box<[CarriedRelinkCount]>,
    },
    Free,
}
";
    // The wrapper the list held until a macro's relinks moved to its host
    // payload (4g.8, #1026), told to the scan here.
    assert_eq!(
        shared_payloads(text, &["CarriedRelink"]),
        ["Counter.hits", "Shared.1", "Split.0", "Carrying.relinks"]
    );
}

/// The tags a re-entry reason opens with (#948), each with the number of
/// sites that carry it. A reason carries every tag its argument rests on, so
/// the counts sum past the number of sites.
///
/// - `may-collect`: the call can reach a collection today: a driver entry, or
///   a load or a run that collects when its caller is outermost. What the
///   frame holds is then safe only by `holds-nothing`, `rooted` or `machine`,
///   never by a deferral; the scan refuses it beside `guarded`, `cx` or
///   `no-driver`.
/// - `wrapper`: a function whose one statement is the call; its callers give
///   the reason, so it carries no other tag, `may-collect` included, whatever
///   its callee does.
/// - `holds-nothing`: nothing the frame reads after the call, or its arguments
///   move into the run, which roots them.
/// - `rooted`: a root reaches what it holds: a library's registry entry, the
///   machine's `globals`, a host's handle, the code store, a run's tree.
/// - `machine`: the state is in the machine: a frame it pushed, a step the
///   trampoline roots, `resume_stub`.
/// - `guarded`: a holder's `GcDeferGuard::holding` defers collection
///   (`ParsedLibrary`, the tree-walker's detached `ApplyContext`).
/// - `cx`: beneath a context, a primitive's `Cx` or an expansion's
///   `NoGcScope::cross`, where nothing collects.
/// - `no-driver`: a nested entry, whose loop or trampoline gets no driver and
///   opens a `NoGcScope` for its extent; since 4e.8b only a load stub's
///   `LoadLibraryAtCall` lends a nested loop a driver (`stub-lent`).
/// - `stub-lent`: the call runs a load, or one of its body loops, with the
///   driver a load stub's `LoadLibraryAtCall` lent (Q3 on #782, #948), the one
///   nested loop that may collect; the site may also run without it, where
///   the load is deferred by what reaches it. Always beside `may-collect`,
///   and never beside a deferral (`guarded`, `cx`, `no-driver`).
/// - `test`: a test's call, on state the test owns.
const REENTRY_TAGS: &[(&str, usize)] = &[
    ("may-collect", 54),
    ("wrapper", 14),
    ("holds-nothing", 35),
    ("rooted", 30),
    ("machine", 8),
    ("guarded", 11),
    ("cx", 21),
    ("no-driver", 10),
    ("stub-lent", 5),
    ("test", 18),
];

/// The crate-level exemptions for unit tests, each naming the lint once in a
/// `#![cfg_attr(test, allow(…))]`: the only naming outside an `expect` the scan
/// accepts.
const TEST_ONLY_ALLOWS: &[&str] = &["patina-core/src/lib.rs"];

/// The groups that hold `clippy::disallowed_methods` (clippy's `style`, and
/// `all` above it) and rustc's group of every warning: an `allow` or
/// `expect` of one silences the lint without naming it, so the scan refuses
/// each, in an attribute and in a `[lints]` table.
const GROUPS_WITH_THE_LINT: &[&str] = &["clippy::all", "clippy::style", "warnings"];

/// The crates exempt from the lint (`clippy.toml`'s header), the only ones
/// whose `Cargo.toml` may allow it.
const EXEMPT_CRATES: &[&str] = &["patina-repl", "patina-tests"];

/// Every re-entry reason outside this file opens with its tags, each from
/// [`REENTRY_TAGS`], and each tag is carried by the number of sites pinned
/// there (#948).
#[test]
fn every_reentry_reason_opens_with_its_tags() {
    let this_file = Path::new(file!()).file_name().expect("this file's name");
    let mut counts: std::collections::BTreeMap<&str, usize> =
        REENTRY_TAGS.iter().map(|&(tag, _)| (tag, 0)).collect();
    let mut wrong = Vec::new();
    let mut sites = 0;
    for dir in crate_dirs() {
        for file in rust_files(&dir.join("src")) {
            if file.file_name() == Some(this_file) {
                continue;
            }
            let text = std::fs::read_to_string(&file).expect("read a source file");
            for reason in reentry_reasons(&text) {
                sites += 1;
                match reason_tags(&reason) {
                    Ok(tags) => {
                        for tag in tags {
                            *counts.get_mut(tag).expect("a known tag") += 1;
                        }
                    }
                    Err(why) => wrong.push(format!("{}: {why}: {reason}", file.display())),
                }
            }
            // Every naming of the lint is one of those attributes: an
            // `allow`, a crate-level or `cfg_attr` one would escape the scan,
            // and so would an `allow` of a group that holds the lint.
            for attribute in group_silencings(&text) {
                wrong.push(format!(
                    "{}: silences a group that holds `clippy::disallowed_methods`: {attribute}",
                    file.display()
                ));
            }
            let expected = reentry_reasons(&text).len()
                + TEST_ONLY_ALLOWS
                    .iter()
                    .filter(|path| file.ends_with(path))
                    .count();
            let named = lint_mentions(&text);
            if named != expected {
                wrong.push(format!(
                    "{}: names `clippy::disallowed_methods` {named} times, in {expected} \
                     `#[expect(…, reason = …)]` attributes and listed exemptions",
                    file.display()
                ));
            }
        }
    }
    // A `[lints]` table is the other way to silence the lint for a crate.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the workspace root");
    let manifests = std::iter::once(root.to_path_buf()).chain(crate_dirs());
    for dir in manifests {
        let manifest = dir.join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        let exempt = dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| EXEMPT_CRATES.contains(&name));
        for line in manifest_silencings(&text, exempt) {
            wrong.push(format!(
                "{}: silences `clippy::disallowed_methods` in a `[lints]` table: {line}",
                manifest.display()
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "a re-entry reason opens with its tags from `REENTRY_TAGS`, which say what keeps the \
         site sound (#948): {wrong:#?}"
    );
    let pinned: std::collections::BTreeMap<&str, usize> = REENTRY_TAGS.iter().copied().collect();
    assert_eq!(
        counts, pinned,
        "the tags the re-entry reasons carry (left) and the counts `REENTRY_TAGS` pins (right) \
         differ: a site added, removed or re-argued updates its tag's count there (#948)"
    );
    // The scan itself is under test: it must find the sites that exist.
    assert!(sites >= 120, "found {sites} sites");
}

/// Positive control: the reason scan reads a reason split over lines with a
/// continuation, beside another lint, and passes a `disallowed_macros` one;
/// the tag reader refuses an untagged reason, an unknown tag, and
/// `may-collect` beside a deferral; the naming count reads a spaced naming,
/// and the group scans find an `allow` or `expect` of a group that holds the
/// lint, in an attribute and in a `[lints]` table. The attributes are put
/// together here, so
/// that the workspace scan, which skips this file anyway, would not find them.
/// The driver is lent at one place (#948, Q3 on #782): `lend_for_load`, the
/// only way a `LentDriver` is made, is called once in the workspace, by the
/// load stub's `LoadLibraryAtCall` (`load_at_call` in the VM's
/// `control.rs`), and `LentDriver`'s field is set nowhere else. A second
/// caller would let a loop some other instruction starts collect. Any naming
/// of the lend outside a `use` counts as a caller; a unit-test module is left
/// out up to its closing brace, and code after it is read.
#[test]
fn the_driver_is_lent_only_by_the_load_instruction() {
    let lend = &format!("{}_for_load", "lend");
    let built = format!("{}{{", "LentDriver");
    let mut calls = Vec::new();
    let mut built_at = Vec::new();
    for dir in crate_dirs() {
        for file in rust_files(&dir.join("src")) {
            // This file names the lend in its messages, and calls nothing.
            if file.ends_with("reentry_lint_control.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&file).expect("read a source file");
            let mut function = None;
            // The closing line of the unit-test module being skipped: its
            // `}` at the indentation its `mod` line had.
            let mut skip_until: Option<String> = None;
            // Inside a `use` declaration, which names the lend without
            // calling it, until its `;`.
            let mut in_use = false;
            // Whether the last line with code was `#[cfg(test)]`.
            let mut after_cfg_test = false;
            for line in text.lines() {
                if let Some(close) = &skip_until {
                    if line.trim_end() == close {
                        skip_until = None;
                    }
                    continue;
                }
                let mut code = line.split("//").next().unwrap_or("");
                let cfg_test = after_cfg_test;
                after_cfg_test =
                    code.trim() == "#[cfg(test)]" || (code.trim().is_empty() && after_cfg_test);
                // A unit-test module, which the scan leaves out up to its
                // closing brace, and only one under `#[cfg(test)]`: its tests
                // call the lend on purpose (`lent.rs`'s check-build control).
                if cfg_test
                    && code.trim_start().starts_with("mod ")
                    && code.trim_end().ends_with('{')
                {
                    let indent = &code[..code.len() - code.trim_start().len()];
                    skip_until = Some(format!("{indent}}}"));
                    continue;
                }
                let trimmed = code.trim_start();
                if trimmed.starts_with("use ")
                    || trimmed.starts_with("pub(crate) use ")
                    || trimmed.starts_with("pub(super) use ")
                    || trimmed.starts_with("pub use ")
                {
                    in_use = true;
                }
                // The rest of the line after a `use` declaration's `;` is
                // read, so that a call written after it on the same line counts.
                if in_use {
                    match code.find(';') {
                        Some(end) => {
                            in_use = false;
                            code = &code[end + 1..];
                        }
                        None => continue,
                    }
                }
                if let Some(name) = code
                    .trim_start()
                    .strip_prefix("pub(super) fn ")
                    .or_else(|| code.trim_start().strip_prefix("pub(in crate::runtime) fn "))
                    .or_else(|| code.trim_start().strip_prefix("fn "))
                {
                    function = name.split(['(', '<']).next().map(str::to_string);
                }
                // Any naming of the lend counts, not only a call spelled
                // `lend_for_load(`: a turbofish or a function pointer would
                // make a second caller too.
                let names_it = code.match_indices(lend).any(|(at, _)| {
                    let before = code[..at].chars().next_back();
                    let after = code[at + lend.len()..].chars().next();
                    let ident =
                        |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    !ident(before) && !ident(after)
                });
                if names_it && !code.contains("fn lend_for_load") {
                    calls.push(format!(
                        "{}: {}",
                        file.display(),
                        function.clone().unwrap_or_default()
                    ));
                }
                // A construction however it is spaced: `LentDriver {`,
                // `LentDriver{`, or split from its brace by a line break.
                let compact: String = code.split_whitespace().collect();
                if (compact.contains(&built) || compact.ends_with("LentDriver"))
                    && !compact.contains("structLentDriver")
                    && !compact.contains("implLentDriver")
                    && !compact.contains("&mutLentDriver")
                    && !compact.contains("<&mutLentDriver>")
                    && !compact.contains("->LentDriver")
                {
                    built_at.push(format!(
                        "{}: {}",
                        file.display(),
                        function.clone().unwrap_or_default()
                    ));
                }
            }
        }
    }
    assert!(
        calls.len() == 1
            && calls[0].contains("patina-vm/src/runtime/control.rs")
            && calls[0].ends_with(": load_at_call"),
        "`lend_for_load` called other than once, by `load_at_call`: {calls:?}"
    );
    assert!(
        built_at.len() == 1 && built_at[0].ends_with("lent.rs: lend_for_load"),
        "a `LentDriver` made other than in `lend_for_load`: {built_at:?}"
    );
}

#[test]
fn the_reason_scan_reads_tags() {
    let open = format!("#[{}(", "expect");
    let text = format!(
        "{open}\n    clippy::disallowed_methods,\n    reason = \"[cx][no-driver] holds (a) \\\n \
         value\"\n)]\nlet x = f();\n\
         {open}deprecated, clippy::disallowed_methods, reason = \"[wrapper] holds nothing\")]\n\
         {open}clippy::disallowed_macros, reason = \"a static\")]\n"
    );
    assert_eq!(
        reentry_reasons(&text),
        ["[cx][no-driver] holds (a) value", "[wrapper] holds nothing"]
    );
    assert_eq!(
        reason_tags("[cx][no-driver] holds (a) value"),
        Ok(vec!["cx", "no-driver"])
    );
    assert!(reason_tags("holds nothing").is_err());
    assert!(reason_tags("[sound] holds nothing").is_err());
    assert!(reason_tags("[may-collect][guarded] holds a body").is_err());
    assert!(reason_tags("[may-collect][wrapper] a wrapper").is_err());
    assert_eq!(
        reason_tags("[may-collect][stub-lent][rooted] a lent load"),
        Ok(vec!["may-collect", "stub-lent", "rooted"])
    );
    assert!(reason_tags("[stub-lent][rooted] a lent load").is_err());
    assert!(reason_tags("[may-collect][stub-lent][cx] a lent load").is_err());
    // An `expect` without a reason is read as an empty one, refused; an
    // `allow`, a crate-level or a `cfg_attr` attribute is no reason the scan
    // reads, but a naming of the lint, which the scan counts against them.
    let bare = format!("{open}clippy::disallowed_methods)]\nlet y = g();\n");
    assert_eq!(reentry_reasons(&bare), [""]);
    assert!(reason_tags("").is_err());
    let hidden = format!(
        "#[{}(clippy::disallowed_methods, reason = \"x\")]\n\
         #![{}(clippy::disallowed_methods, reason = \"x\")]\n\
         #![cfg_attr(test, {}(clippy::disallowed_methods))]\n\
         // clippy::disallowed_methods in a comment\n",
        "allow", "expect", "allow"
    );
    assert!(reentry_reasons(&hidden).is_empty());
    assert_eq!(lint_mentions(&hidden), 3);
    // A naming spelled with spaces is still a naming, which an `expect` the
    // reason scan cannot read leaves unmatched.
    let spaced = format!(
        "#[{} (clippy :: disallowed_methods, reason = \"x\")]\n",
        "expect"
    );
    assert!(reentry_reasons(&spaced).is_empty());
    assert_eq!(lint_mentions(&spaced), 1);
    // So is the lint's old name, which clippy still answers to.
    let renamed = format!("#[{}(clippy::disallowed_method)]\n", "allow");
    assert!(reentry_reasons(&renamed).is_empty());
    assert_eq!(lint_mentions(&renamed), 1);
    // A group that holds the lint, in an attribute over one line or several,
    // inner or outer, under `cfg_attr` too; not a comment, a group that does
    // not hold it, a `warn`, nor a group a reason's text names.
    let groups = format!(
        "#![{allow}(clippy::style)]\n#[{allow}(dead_code, clippy :: all)]\n\
         #[{expect}(\n    warnings,\n    reason = \"x\"\n)]\n\
         #![cfg_attr(test, {allow}(clippy::style))]\n\
         // #[{allow}(clippy::style)]\n#[{allow}(clippy::pedantic)]\n\
         #[warn(clippy::all)]\n#[{allow}(clippy::style_x)]\n\
         #[{expect}(clippy::disallowed_methods, reason = \"[cx] warnings, clippy::all\")]\n\
         #[{expect}(clippy::disallowed_methods, reason = \"[cx] a \\\" mark, clippy::all\")]\n",
        allow = "allow",
        expect = "expect"
    );
    assert_eq!(group_silencings(&groups).len(), 4);
    // The same in a `[lints]` table: an exempt crate may allow the lint by
    // name (or its old name), and no crate a group that holds it, an inline
    // table over several lines too.
    let manifest = format!(
        "[package]\nname = \"x\"\n[lints.clippy]\ndisallowed_methods = \"{allow}\"\n\
         style = {{ level = \"{allow}\", priority = -1 }}\npedantic = \"{allow}\"\n\
         disallowed_method = \"{allow}\"\nall = {{\n  level = \"{allow}\",\n  priority = -1 }}\n\
         [lints.rust]\nwarnings = \"{allow}\"\n[workspace.lints.clippy]\nall = \"warn\"\n\
         [dependencies]\nstyle = \"{allow}\"\n",
        allow = "allow"
    );
    assert_eq!(manifest_silencings(&manifest, false).len(), 5);
    assert_eq!(manifest_silencings(&manifest, true).len(), 3);
}

/// The reason of each `#[expect(…)]` in `text` that names
/// `clippy::disallowed_methods`, with its line continuations joined.
fn reentry_reasons(text: &str) -> Vec<String> {
    let open = "#[expect(";
    let mut reasons = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(open) {
        let start = from + at + open.len();
        // The attribute's extent: its parentheses balanced outside strings.
        let (mut depth, mut in_string, mut escaped, mut end) = (1, false, false, text.len());
        for (i, c) in text[start..].char_indices() {
            match (in_string, c) {
                (true, _) if escaped => escaped = false,
                (true, '\\') => escaped = true,
                (_, '"') => in_string = !in_string,
                (false, '(') => depth += 1,
                (false, ')') => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let attribute = &text[start..end];
        from = end;
        if !attribute.contains("clippy::disallowed_methods") {
            continue;
        }
        // An `expect` without a reason is answered as an empty one, which
        // carries no tag and so is refused.
        let Some(reason) = attribute.split_once("reason").map(|(_, rest)| rest) else {
            reasons.push(String::new());
            continue;
        };
        let Some((_, literal)) = reason.split_once('"') else {
            reasons.push(String::new());
            continue;
        };
        let literal = literal.rsplit_once('"').map_or(literal, |(body, _)| body);
        let mut joined = String::new();
        let mut lines = literal.split('\n');
        if let Some(first) = lines.next() {
            joined.push_str(first);
        }
        for line in lines {
            // A `\` before the newline drops the newline and the next line's
            // leading whitespace.
            if joined.ends_with('\\') {
                joined.pop();
                joined.push_str(line.trim_start());
            } else {
                joined.push('\n');
                joined.push_str(line);
            }
        }
        reasons.push(joined);
    }
    reasons
}

/// The lines of `text` outside comments that name `clippy::disallowed_methods`,
/// however spaced, or its old name `clippy::disallowed_method`, which clippy
/// still answers to.
fn lint_mentions(text: &str) -> usize {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .filter(|line| compact(line).contains("clippy::disallowed_method"))
        .count()
}

/// `text` without its string literals, a `\"` inside one not ending it.
fn without_strings(text: &str) -> String {
    let (mut code, mut in_string, mut escaped) = (String::new(), false, false);
    for c in text.chars() {
        match (in_string, c) {
            (true, _) if escaped => escaped = false,
            (true, '\\') => escaped = true,
            (_, '"') => in_string = !in_string,
            (false, c) => code.push(c),
            (true, _) => {}
        }
    }
    code
}

/// `text` without its whitespace.
fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Whether `text` names `path` as a whole path, not as part of a longer one.
fn names_path(text: &str, path: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
    text.match_indices(path)
        .any(|(at, _)| !text[..at].ends_with(part) && !text[at + path.len()..].starts_with(part))
}

/// The attributes of `text`, outside comments, that `allow` or `expect` a
/// group in [`GROUPS_WITH_THE_LINT`], directly or under `cfg_attr`, each
/// with its whitespace dropped.
fn group_silencings(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find('#') {
        let start = from + at;
        from = start + 1;
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        if text[line_start..start].trim_start().starts_with("//") {
            continue;
        }
        let rest = text[from..].strip_prefix('!').unwrap_or(&text[from..]);
        let Some(body) = rest.strip_prefix('[') else {
            continue;
        };
        // The attribute's extent: its brackets balanced outside strings.
        let (mut depth, mut in_string, mut escaped, mut end) = (1, false, false, body.len());
        for (i, c) in body.char_indices() {
            match (in_string, c) {
                (true, _) if escaped => escaped = false,
                (true, '\\') => escaped = true,
                (_, '"') => in_string = !in_string,
                (false, '[') => depth += 1,
                (false, ']') => {
                    depth -= 1;
                    if depth == 0 {
                        end = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let attribute = compact(&body[..end]);
        // Its string literals dropped: a reason may say anything.
        let code = without_strings(&attribute);
        let silences = code.starts_with("allow(")
            || code.starts_with("expect(")
            || (code.starts_with("cfg_attr(")
                && (code.contains(",allow(") || code.contains(",expect(")));
        if silences
            && GROUPS_WITH_THE_LINT
                .iter()
                .any(|group| names_path(&code, group))
        {
            found.push(attribute);
        }
    }
    found
}

/// The lines of a `Cargo.toml`'s `[lints]` tables that allow or expect a
/// group in [`GROUPS_WITH_THE_LINT`], or, outside an exempt crate, the lint
/// itself (or its old name); an inline table over several lines is read as
/// one.
fn manifest_silencings(text: &str, exempt: bool) -> Vec<String> {
    let mut found = Vec::new();
    let mut in_lints = false;
    let mut pending = String::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        pending.push_str(line);
        if pending.matches('{').count() > pending.matches('}').count() {
            pending.push(' ');
            continue;
        }
        let line = std::mem::take(&mut pending);
        let line = line.as_str();
        if line.starts_with('[') {
            let table = line.trim_matches(|c| c == '[' || c == ']');
            in_lints = table == "lints"
                || table.starts_with("lints.")
                || table == "workspace.lints"
                || table.starts_with("workspace.lints.");
            continue;
        }
        if !in_lints || !(line.contains("allow") || line.contains("expect")) {
            continue;
        }
        let key = |name: &str| names_path(line, name);
        let group = GROUPS_WITH_THE_LINT
            .iter()
            .any(|group| key(group.trim_start_matches("clippy::")));
        if group || (!exempt && (key("disallowed_methods") || key("disallowed_method"))) {
            found.push(line.to_string());
        }
    }
    found
}

/// The tags `reason` opens with, each from [`REENTRY_TAGS`]; an error if it
/// has none, names one not there, or puts `may-collect` beside a deferral.
fn reason_tags(reason: &str) -> Result<Vec<&str>, String> {
    let mut tags = Vec::new();
    let mut rest = reason;
    while let Some(after) = rest.strip_prefix('[') {
        let (tag, tail) = after
            .split_once(']')
            .ok_or_else(|| "an unclosed tag".to_string())?;
        if !REENTRY_TAGS.iter().any(|&(known, _)| known == tag) {
            return Err(format!("`{tag}` is not a tag"));
        }
        tags.push(tag);
        rest = tail;
    }
    if tags.is_empty() {
        return Err("no tag".into());
    }
    if tags.contains(&"wrapper") && tags.len() > 1 {
        return Err("`wrapper` beside another tag".into());
    }
    if tags.contains(&"may-collect")
        && tags
            .iter()
            .any(|tag| ["guarded", "cx", "no-driver"].contains(tag))
    {
        return Err("`may-collect` beside a deferral".into());
    }
    if tags.contains(&"stub-lent") && !tags.contains(&"may-collect") {
        return Err("`stub-lent` without `may-collect`".into());
    }
    Ok(tags)
}

/// Each crate's directory under `crates/`, in order.
fn crate_dirs() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(crates)
        .expect("read the crates directory")
        .map(|entry| entry.expect("a crate directory").path())
        .filter(|dir| dir.join("src").is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read a source directory") {
        let path = entry.expect("a source entry").path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files
}

/// The statics declared by each `thread_local!` invocation in `text`. An
/// invocation is the macro name followed by its opening delimiter, outside a
/// line comment; a mention in prose or in a string is not one.
fn thread_local_statics(text: &str) -> Vec<String> {
    const MACRO: &str = "thread_local!";
    let mut statics = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(MACRO) {
        let at = from + found;
        from = at + MACRO.len();
        let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        if text[line_start..at].trim_start().starts_with("//") {
            continue;
        }
        let rest = text[from..].trim_start();
        let Some(open) = rest.chars().next().filter(|c| matches!(c, '{' | '(')) else {
            continue;
        };
        let close = if open == '{' { '}' } else { ')' };
        let mut depth = 0usize;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            }
        }
        for line in rest[..end].lines().map(str::trim) {
            if line.starts_with("//") {
                continue;
            }
            if let Some(after) = line
                .split_once("static ")
                .filter(|(before, _)| before.is_empty() || before.ends_with(' '))
                .map(|(_, after)| after)
            {
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                statics.push(name);
            }
        }
    }
    statics
}

/// The statics named in a crate root's `disallowed_macros` reason: each
/// backquoted span whose last path segment is a SCREAMING_CASE identifier.
fn listed_statics(root: &str) -> Vec<String> {
    let Some(at) = root.find("clippy::disallowed_macros") else {
        return Vec::new();
    };
    let reason = &root[at..];
    let start = reason.find("reason = \"").expect("the expect's reason") + "reason = \"".len();
    let end = reason[start..].find('"').expect("the reason's end");
    reason[start..start + end]
        .split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|span| span.rsplit("::").next())
        .filter(|name| {
            name.len() > 1
                && name.chars().any(|c| c.is_ascii_uppercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        })
        .map(str::to_string)
        .collect()
}

/// The lines of `text` that declare a `static mut` outside a line comment.
fn static_muts(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| {
            let code = line.split("//").next().unwrap_or("");
            let words: Vec<&str> = code.split_whitespace().collect();
            words.windows(2).any(|pair| pair == ["static", "mut"])
        })
        .map(str::to_string)
        .collect()
}

/// Each payload of the `HeapObjectData` enum in `text` whose type names
/// `Rc`, `RefCell` or `Cell`, or one of `wrappers`, as
/// `Variant.field`, or `Variant.0` and on for a tuple variant's, in order.
fn shared_payloads(text: &str, wrappers: &[&str]) -> Vec<String> {
    const HEAD: &str = "pub enum HeapObjectData {";
    let start = text.find(HEAD).expect("the HeapObjectData enum") + HEAD.len();
    // The rest of the text on one line, without comments or attributes, and
    // with no `->` to unbalance the brackets.
    let body = text[start..]
        .lines()
        .map(|line| line.split("//").next().unwrap_or("").trim())
        .filter(|line| !line.starts_with("#["))
        .collect::<Vec<_>>()
        .join(" ")
        .replace("->", "  ");
    // The enum's body ends at the brace that closes it.
    let mut depth = 0usize;
    let mut end = body.len();
    for (i, c) in body.char_indices() {
        match c {
            '{' | '(' | '[' | '<' => depth += 1,
            '}' if depth == 0 => {
                end = i;
                break;
            }
            '}' | ')' | ']' | '>' => depth -= 1,
            _ => {}
        }
    }
    let mut found = Vec::new();
    for variant in top_level_pieces(&body[..end]) {
        let name: String = variant
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let payload = variant[name.len()..].trim();
        if let Some(fields) = payload.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
            for (index, ty) in top_level_pieces(fields).into_iter().enumerate() {
                if names_shared_state(ty, wrappers) {
                    found.push(format!("{name}.{index}"));
                }
            }
        } else if let Some(fields) = payload.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
            for field in top_level_pieces(fields) {
                let (field, ty) = field.split_once(':').expect("a named field and its type");
                if names_shared_state(ty, wrappers) {
                    found.push(format!("{name}.{}", field.trim()));
                }
            }
        }
    }
    found
}

/// The pieces of `text` between its commas outside any bracket, trimmed,
/// with the empty one after a trailing comma left out.
fn top_level_pieces(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut from = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' | '(' | '[' | '<' => depth += 1,
            '}' | ')' | ']' | '>' => depth -= 1,
            ',' if depth == 0 => {
                pieces.push(text[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    pieces.push(text[from..].trim());
    pieces.retain(|piece| !piece.is_empty());
    pieces
}

/// Core's structs that hold an `Rc`, a `RefCell` or a `Cell` in a field of
/// their own, and that a payload names: the scan reads a
/// payload's type as written and not into the types it names, so each is
/// told to it here. None since 4g.8 (#1026): `CarriedRelink` (#837), which
/// holds two `Rc<str>` spellings, is a macro's host payload's, not a
/// payload's of `HeapObjectData`.
const SHARED_WRAPPERS: &[&str] = &[];

/// Whether a type, as written, names `Rc`, `RefCell` or `Cell`, or one of
/// `wrappers`: a whole word, so neither `Arc` nor `RefCellCount`
/// does.
fn names_shared_state(ty: &str, wrappers: &[&str]) -> bool {
    ty.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| matches!(word, "Rc" | "RefCell" | "Cell") || wrappers.contains(&word))
}
