//! A macro's template must denote what its names meant where the macro was
//! *defined*, not where it is used — R7RS referential transparency.
//!
//! Patina previously dropped the definition environment entirely. A free
//! identifier in a template was emitted as a bare name and resolved in the
//! importing program, so an exported macro could only reference bindings its
//! caller happened to have. Library-private helpers were the common casualty:
//!
//! ```scheme
//! (define-library (t proc)
//!   (import (scheme base))
//!   (export m)
//!   (begin
//!     (define (helper x) (* 5 x))
//!     (define-syntax m (syntax-rules () ((m x) (helper x))))))
//! ```
//! `(m 4)` from another module => "unbound variable: helper".
//!
//! This looked narrower than it was. Referencing an *imported* binding appeared
//! to work, but only because every Rust primitive is installed into globals
//! unconditionally — a Scheme-defined import failed exactly the same way. The
//! standard library escaped notice because its macro templates happen to expand
//! to primitives only (`parameterize` inlines `list`/`map`/`for-each` rather
//! than calling its own `%set-params!` helper).
//!
//! Found via `(chibi test)`, whose `test` macro expands into an internal
//! `test-vars` macro — the most-depended library in the ecosystem.

mod common;

use patina_tree_walker::Evaluator;
use std::fs;
use tempfile::TempDir;

/// Write a set of `(name, source)` libraries under `<tmp>/t/` and return an
/// evaluator that can find them.
fn eval_with_libs(libs: &[(&str, &str)]) -> (Evaluator, TempDir) {
    let temp = TempDir::new().unwrap();
    let dir = temp.path().join("t");
    fs::create_dir(&dir).unwrap();
    for (file, src) in libs {
        fs::write(dir.join(file), src).unwrap();
    }
    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());
    (eval, temp)
}

/// Load `(t <lib>)` and read one of its exported bindings as a fixnum.
fn exported_fixnum(eval: &Evaluator, lib: &str, name: &str) -> i64 {
    let library = eval
        .load_library(&["t".to_string(), lib.to_string()])
        .unwrap_or_else(|e| panic!("failed to load (t {lib}): {e}"));
    library
        .env
        .get(&eval.heap, name)
        .unwrap_or_else(|| panic!("(t {lib}) does not define {name}"))
        .as_fixnum()
        .unwrap_or_else(|| panic!("{name} is not a fixnum"))
}

#[test]
fn test_macro_reaches_library_private_procedure() {
    let (eval, _t) = eval_with_libs(&[
        (
            "proc.sld",
            r#"(define-library (t proc)
                 (import (scheme base))
                 (export m)
                 (begin
                   (define (helper x) (* 5 x))
                   (define-syntax m (syntax-rules () ((m x) (helper x))))))"#,
        ),
        (
            "useproc.sld",
            r#"(define-library (t useproc)
                 (import (scheme base) (t proc))
                 (export r)
                 (begin (define r (m 4))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "useproc", "r"), 20);
}

#[test]
fn test_macro_reaches_library_private_variable() {
    let (eval, _t) = eval_with_libs(&[
        (
            "var.sld",
            r#"(define-library (t var)
                 (import (scheme base))
                 (export mv)
                 (begin
                   (define secret 99)
                   (define-syntax mv (syntax-rules () ((mv) secret)))))"#,
        ),
        (
            "usevar.sld",
            r#"(define-library (t usevar)
                 (import (scheme base) (t var))
                 (export r)
                 (begin (define r (mv))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "usevar", "r"), 99);
}

/// The `(chibi test)` shape: an exported macro expanding into a *private* macro.
#[test]
fn test_macro_reaches_library_private_macro() {
    let (eval, _t) = eval_with_libs(&[
        (
            "mac.sld",
            r#"(define-library (t mac)
                 (import (scheme base))
                 (export outer)
                 (begin
                   (define-syntax outer (syntax-rules () ((outer x) (inner x))))
                   (define-syntax inner (syntax-rules () ((inner x) (* 2 x))))))"#,
        ),
        (
            "usemac.sld",
            r#"(define-library (t usemac)
                 (import (scheme base) (t mac))
                 (export r)
                 (begin (define r (outer 21))))"#,
        ),
    ]);
    // Also confirms a forward reference works: `inner` is defined after `outer`.
    assert_eq!(exported_fixnum(&eval, "usemac", "r"), 42);
}

/// A Scheme-defined import — the case that disproved "imports already work".
#[test]
fn test_macro_reaches_binding_imported_by_defining_library_only() {
    let (eval, _t) = eval_with_libs(&[
        (
            "dep.sld",
            r#"(define-library (t dep)
                 (import (scheme base))
                 (export dep-fn)
                 (begin (define (dep-fn x) (* 100 x))))"#,
        ),
        (
            "user.sld",
            r#"(define-library (t user)
                 (import (scheme base) (t dep))
                 (export md)
                 (begin (define-syntax md (syntax-rules () ((md x) (dep-fn x))))))"#,
        ),
        (
            // Deliberately does NOT import (t dep).
            "useuser.sld",
            r#"(define-library (t useuser)
                 (import (scheme base) (t user))
                 (export r)
                 (begin (define r (md 3))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "useuser", "r"), 300);
}

/// Relinking must apply only to names the *template* mentions. An identifier
/// arriving by pattern-variable substitution is the caller's code and must keep
/// resolving at the use site — even when the defining library happens to bind
/// the same name. Regression: `log` is a `(scheme base)` primitive, so a user's
/// own `log` was being hijacked and rewritten to the primitive.
#[test]
fn test_substituted_identifiers_still_resolve_at_the_use_site() {
    let (eval, _t) = eval_with_libs(&[
        (
            "wrap.sld",
            r#"(define-library (t wrap)
                 (import (scheme base))
                 (export capture)
                 (begin (define-syntax capture (syntax-rules () ((capture e) (list e))))))"#,
        ),
        (
            "uselog.sld",
            r#"(define-library (t uselog)
                 (import (scheme base) (t wrap))
                 (export r)
                 (begin
                   ;; `log` shadows the (scheme base) primitive here.
                   (define log 7)
                   (define r (car (capture log)))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "uselog", "r"), 7);
}

/// The definition binding wins over a same-named binding at the use site.
///
/// R7RS 4.3.2: a free identifier in a template refers to the binding in scope
/// where the macro was written. `(t amb)` and `(t useamb)` each define
/// `shared`; `pick` must reach the one it was written next to.
///
/// Patina briefly did the opposite — the first cut of the definition-environment
/// fix only relinked names the use site could not resolve at all, which left
/// this case silently capturing. Fixed while the cost of changing was still low.
#[test]
fn test_definition_binding_wins_over_use_site() {
    let (eval, _t) = eval_with_libs(&[
        (
            "amb.sld",
            r#"(define-library (t amb)
                 (import (scheme base))
                 (export pick)
                 (begin
                   (define (shared) 1)
                   (define-syntax pick (syntax-rules () ((pick) (shared))))))"#,
        ),
        (
            "useamb.sld",
            r#"(define-library (t useamb)
                 (import (scheme base) (t amb))
                 (export r)
                 (begin
                   (define (shared) 2)
                   (define r (pick))))"#,
        ),
    ]);
    assert_eq!(
        exported_fixnum(&eval, "useamb", "r"),
        1,
        "template's `shared` must be the one defined alongside the macro"
    );
}

// ─── Cases the first cut of the alias mechanism got wrong ────────────────────
//
// The rewrite that links template identifiers to the definition environment
// initially walked the raw expansion as a flat pair tree. That is the wrong
// shape for syntax in three ways, each of which corrupted working programs.

/// Quoted data denotes itself. A name inside a `quote` is relinked like any
/// other, and as data it is the name the template wrote (#887): `'(helper x)`
/// was once `'(helper.0 x)`, a corrupted datum.
#[test]
fn test_quoted_data_is_as_written() {
    let (eval, _t) = eval_with_libs(&[
        (
            "q.sld",
            r#"(define-library (t q)
                 (import (scheme base))
                 (export mq)
                 (begin
                   (define (helper x) x)
                   (define-syntax mq (syntax-rules () ((mq x) '(helper x))))))"#,
        ),
        (
            "useq.sld",
            r#"(define-library (t useq)
                 (import (scheme base) (t q))
                 (export r)
                 (begin
                   (define r (if (equal? (mq 1) '(helper 1)) (length (mq 1)) 0))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "useq", "r"), 2);
}

/// What a library's macro is handed is walked with its template, inside a
/// quote too, and can be data of any shape (#459, #617): nested deeper than
/// code may be, sharing its parts so often that a walk of every path does not
/// end, or circular. A vector literal needs no quote. Until #1394 the
/// walk skipped what stood in a quote, a deep vector literal overflowed the
/// native stack, and a shared one took time exponential in its levels.
///
/// The program has no loop over the data: under the stress lane each turn
/// would poll with all of it live.
#[test]
fn a_librarys_macro_takes_deep_shared_and_circular_data() {
    let deep = |open: &str| format!("{}a{}", open.repeat(20_000), ")".repeat(20_000));
    // Labels number from `first`: they are one datum's, the whole form's.
    let shared = |open: &str, first: usize| {
        let levels: String = (first + 1..first + 40)
            .map(|i| format!(" #{i}={open}#{0}# #{0}#)", i - 1))
            .collect();
        format!("#(#{first}={open}x){levels})")
    };
    let program = format!(
        "(define-library (t walked)
  (export tagged)
  (import (scheme base))
  (begin
    (define item 'the-librarys)
    (define-syntax tagged (syntax-rules () ((_ x) (list 'item item x))))))
(import (scheme base) (t walked))
(define (measured v measure) (list (car v) (cadr v) (measure (car (cddr v)))))
(list (measured (tagged '{list}) (lambda (d) (equal? d '{list})))
      (measured (tagged {vector}) (lambda (d) (equal? d '{vector})))
      (measured (tagged '{}) vector-length)
      (measured (tagged {}) vector-length)
      (measured (tagged '#0=(a #0# #(#0#) . #0#))
                (lambda (c)
                  (and (eq? c (cadr c)) (eq? c (vector-ref (car (cddr c)) 0))
                       (eq? c (cdr (cddr c)))))))",
        shared("(", 100),
        shared("#(", 200),
        list = deep("("),
        vector = deep("#("),
    );
    let expected = "((item the-librarys #t) (item the-librarys #t) \
                    (item the-librarys 40) (item the-librarys 40) \
                    (item the-librarys #t))"
        .to_string();
    assert_eq!(on_both_backends(&program), [expected.clone(), expected]);
}

/// Vector elements are evaluated inside quasiquote, so the walk has to descend
/// into vectors. A pair-only walk silently left the reference unlinked.
#[test]
fn test_quasiquoted_vector_elements_are_rewritten() {
    let (eval, _t) = eval_with_libs(&[
        (
            "v.sld",
            r#"(define-library (t v)
                 (import (scheme base))
                 (export mvec)
                 (begin
                   (define (secret x) (* x 2))
                   (define-syntax mvec (syntax-rules () ((mvec e) `#(,(secret e)))))))"#,
        ),
        (
            "usev.sld",
            r#"(define-library (t usev)
                 (import (scheme base) (t v))
                 (export r)
                 (begin (define r (vector-ref (mvec 5) 0))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "usev", "r"), 10);
}

/// Writes must follow the alias as reads do. `get` was taught to and `set` was
/// not, so a template that mutated a library-private binding failed — while the
/// field documentation claimed the opposite.
#[test]
fn test_set_through_a_template_reference_is_live() {
    let (eval, _t) = eval_with_libs(&[
        (
            "c.sld",
            r#"(define-library (t c)
                 (import (scheme base))
                 (export bump)
                 (begin
                   (define counter 0)
                   (define-syntax bump
                     (syntax-rules () ((bump) (begin (set! counter (+ counter 1)) counter))))))"#,
        ),
        (
            "usec.sld",
            r#"(define-library (t usec)
                 (import (scheme base) (t c))
                 (export r)
                 (begin
                   (bump)
                   (bump)
                   (define r (bump))))"#,
        ),
    ]);
    // 3, not 1: the alias resolves afresh each time rather than snapshotting.
    assert_eq!(exported_fixnum(&eval, "usec", "r"), 3);
}

/// Aliases must land in the environment the code is resolved in. `self.env` at
/// desugar time can be a transient child made for a `let-syntax` body, which is
/// dropped before the program runs — so the alias went with it.
#[test]
fn test_expansion_inside_a_let_syntax_body_resolves() {
    let (eval, _t) = eval_with_libs(&[
        (
            "p.sld",
            r#"(define-library (t p)
                 (import (scheme base))
                 (export mp)
                 (begin
                   (define (helper x) (* 5 x))
                   (define-syntax mp (syntax-rules () ((mp x) (helper x))))))"#,
        ),
        (
            "usep.sld",
            r#"(define-library (t usep)
                 (import (scheme base) (t p))
                 (export r)
                 (begin
                   (define r
                     (let-syntax ((ignore (syntax-rules () ((ignore) 0))))
                       (mp 5)))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "usep", "r"), 25);
}

/// A tail is not a form. `rewrite_refs` used to recurse on each cdr as though
/// it were, so in `(pass quote (helper 1 2))` the tail `(quote (helper 1 2))`
/// read as a quote form and everything after the argument `quote` was left
/// unrelinked — `helper` stayed a bare name and was resolved, unsuccessfully,
/// at the use site.
///
/// Nothing about `quote` as an *argument* is exotic: `(chibi match)` reaches it
/// for any pattern with a quoted tail, since `(x . 'bad)` reads as
/// `(x quote bad)` and is threaded through `match-two` as three arguments.
#[test]
fn test_quote_as_an_argument_does_not_stop_relinking() {
    let (eval, _t) = eval_with_libs(&[
        (
            "q.sld",
            r#"(define-library (t q)
                 (import (scheme base))
                 (export mq)
                 (begin
                   (define (helper x) (* 5 x))
                   (define-syntax pass (syntax-rules () ((pass a b) b)))
                   (define-syntax mq
                     (syntax-rules () ((mq x) (pass quote (helper x)))))))"#,
        ),
        (
            "useq.sld",
            r#"(define-library (t useq)
                 (import (scheme base) (t q))
                 (export r)
                 (begin (define r (mq 6))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "useq", "r"), 30);
}

/// The same defect one layer down, which is the shape `(chibi match)` actually
/// hits: the identifier is substituted into the *pattern* of a macro that a
/// template defines with `let-syntax`, and the relinked reference rides along
/// as another argument. This is `match-check-ellipsis`'s trick in miniature.
#[test]
fn test_quote_substituted_into_a_nested_macro_pattern() {
    let (eval, _t) = eval_with_libs(&[
        (
            "n.sld",
            r#"(define-library (t n)
                 (import (scheme base))
                 (export mn)
                 (begin
                   (define (helper x) (* 5 x))
                   (define-syntax check
                     (syntax-rules ()
                       ((check id sk fk)
                        (let-syntax ((inner (syntax-rules ()
                                              ((inner (foo id) s f) s)
                                              ((inner other s f) f))))
                          (inner (a b c) sk fk)))))
                   (define-syntax mn
                     (syntax-rules ()
                       ((mn id x) (check id 0 (helper x)))))))"#,
        ),
        (
            "usen.sld",
            r#"(define-library (t usen)
                 (import (scheme base) (t n))
                 (export r s)
                 (begin
                   (define r (mn quote 7))
                   (define s (mn zzz 7))))"#,
        ),
    ]);
    // Both spellings must relink; only the `quote` one used to fail.
    assert_eq!(exported_fixnum(&eval, "usen", "r"), 35);
    assert_eq!(exported_fixnum(&eval, "usen", "s"), 35);
}

/// `` `(a . ,e) `` reads as `(quasiquote (a unquote e))`: the unquote sits in
/// the spine's *interior*, in cdr position. The spine walk that fixed
/// `(f quote x)` treated it as an ordinary argument and rewrote `e` a level
/// too deep, so the helper inside it was never relinked — the dual of the case
/// that walk was written for (audit C1).
#[test]
fn test_dotted_quasiquote_relinks_its_unquoted_expression() {
    let (eval, _t) = eval_with_libs(&[
        (
            "d.sld",
            r#"(define-library (t d)
                 (import (scheme base))
                 (export mq-dotted mq-nested mq-proper)
                 (begin
                   (define (helper x) (* 5 x))
                   (define-syntax mq-proper
                     (syntax-rules () ((mq-proper x) `(a ,(helper x)))))
                   (define-syntax mq-dotted
                     (syntax-rules () ((mq-dotted x) `(a . ,(helper x)))))
                   (define-syntax mq-nested
                     (syntax-rules () ((mq-nested x) `((b . ,(helper x)) c))))))"#,
        ),
        (
            "used.sld",
            r#"(define-library (t used)
                 (import (scheme base) (t d))
                 (export proper dotted nested)
                 (begin
                   (define proper (car (cdr (mq-proper 2))))
                   (define dotted (cdr (mq-dotted 2)))
                   (define nested (cdr (car (mq-nested 2))))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "used", "proper"), 10);
    assert_eq!(exported_fixnum(&eval, "used", "dotted"), 10);
    assert_eq!(exported_fixnum(&eval, "used", "nested"), 10);
}

/// The guard that makes the above safe: outside a template, `(f unquote x)` is
/// an ordinary call whose second argument is spelled `unquote`, and its third
/// must still be relinked at depth 0. Symmetric with
/// `test_quote_as_an_argument_does_not_stop_relinking`.
#[test]
fn test_unquote_as_an_argument_does_not_change_depth() {
    let (eval, _t) = eval_with_libs(&[
        (
            "u.sld",
            r#"(define-library (t u)
                 (import (scheme base))
                 (export mu)
                 (begin
                   (define (helper x) (* 5 x))
                   (define-syntax pass (syntax-rules () ((pass a b) b)))
                   (define-syntax mu
                     (syntax-rules () ((mu x) (pass unquote (helper x)))))))"#,
        ),
        (
            "useu.sld",
            r#"(define-library (t useu)
                 (import (scheme base) (t u))
                 (export r)
                 (begin (define r (mu 6))))"#,
        ),
    ]);
    assert_eq!(exported_fixnum(&eval, "useu", "r"), 30);
}

/// A macro's definition environment outlives a collection: an exported
/// macro expanded by a program after the heap has been collected still
/// reaches the library-private procedure its template names, on both
/// backends.
///
/// Every other test here works inside library loads, from
/// `Evaluator::load_library` outside any loop, which deferred collection for
/// as long as the library's unevaluated body existed (`ParsedLibrary`'s
/// `GcDeferGuard::holding`), so under the per-PR stress lane this was the one
/// that collected (`scripts/run_gc_stress_tests.sh`, #626). Since #677 those
/// loads collect inside their bodies under stress as well. `(gc)` makes this
/// one collect without stress too.
#[test]
fn test_macro_reaches_its_library_after_a_collection() {
    let program = r#"(define-library (t collected)
                       (import (scheme base))
                       (export m)
                       (begin
                         (define (helper x) (* 5 x))
                         (define-syntax m (syntax-rules () ((m x) (helper x))))))
                     (import (scheme base) (t collected) (patina debug))
                     (define (churn n acc)
                       (if (= n 0) (length acc) (churn (- n 1) (cons n acc))))
                     (churn 1000 '())
                     (gc)
                     (churn 1000 '())
                     (list (m 4) (m 5))"#;
    assert_eq!(common::eval_program(program), "(20 25)");
}

// ─── No symbol per expansion (#611) ─────────────────────────────────────────
//
// Relinking gave a template's reference to a private helper an alias in the
// program. It minted one per expansion, which nothing removed, so each
// top-level `guard` — whose helper `%guard-aux` is private — left three
// aliases and their symbols behind; then one per target, until #837's
// second PR, since which it installs nothing and deleted the alias tables.
// These hold that repeated expansions add no symbol.

/// A library whose macros name one exported helper and one private one.
const PRIVATE_HELPER: &str = "(define-library (t m)
  (export via-public public-helper via-private)
  (import (scheme base))
  (begin
    (define (public-helper x) x)
    (define (private-helper x) x)
    (define-syntax via-public (syntax-rules () ((_ x) (public-helper x))))
    (define-syntax via-private (syntax-rules () ((_ x) (private-helper x))))))
";

/// The interned symbols after `forms` (top-level forms, `n` times), on each
/// backend, with nothing collected. The intern table is weak (5c.6, #1055),
/// so once collections run, the count has the dead names in it that the last
/// one came too early to drop: 76 or 79 by where it fell, at the intervals
/// stress counts in polls (5e.4, #1057). Without one the count is of every
/// name made.
fn symbols_after(prelude: &str, form: &str, n: usize) -> [String; 2] {
    let program = format!(
        "{prelude}{}(cdr (assq 'symbols (gc-stats)))",
        format!("{form}\n").repeat(n)
    );
    [
        common::eval_program_vm_gc_off(&program),
        common::eval_program_tree_walker_gc_off(&program),
    ]
}

#[test]
fn repeated_top_level_expansions_add_no_symbols() {
    let prelude =
        format!("{PRIVATE_HELPER}(import (scheme base) (scheme write) (patina debug) (t m))\n");
    for form in [
        "(guard (e (#t 0)) (raise 'x))",
        "(guard (e ((string? e) 1) ((number? e) 2) (#t 0)) (raise 'x))",
        "(via-private 1)",
        "(via-public 1)",
    ] {
        assert_eq!(
            symbols_after(&prelude, form, 1000),
            symbols_after(&prelude, form, 3000),
            "{form}: [VM, tree-walker] after 1,000 and 3,000 forms"
        );
    }
}

#[test]
fn repeated_evals_of_a_guard_form_add_no_symbols() {
    let prelude = "(import (scheme base) (scheme eval) (scheme repl) (patina debug))\n";
    let symbols = |n: usize| {
        symbols_after(
            prelude,
            &format!(
                "(let loop ((i 0)) (when (< i {n}) \
                 (eval '(guard (e (#t 0)) (raise 'x)) (interaction-environment)) \
                 (loop (+ i 1))))"
            ),
            1,
        )
    };
    assert_eq!(symbols(1000), symbols(3000), "[VM, tree-walker]");
}

/// The spelling relinking gives `written`, a private name of a library
/// whose generator `keep` makes a macro of the program's that mentions it:
/// read from what that macro carries (`common::carried_spelling`), and never
/// computed. The macro is let go again, since it holds the binding of the
/// library's that `written` means.
fn spelling_given<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
    keep: &str,
    written: &str,
) -> String {
    interp
        .eval_program(&format!("({keep} kept)"))
        .expect("the generator");
    let spelling = common::carried_spelling(interp, &common::global_env(interp), "kept", written);
    interp
        .eval_program("(define kept #f)")
        .expect("the program's own `kept`");
    spelling
}

/// A library whose macros read and assign its private `secret`, use its
/// private keyword `priv` as a value, and make a macro that keeps the
/// identifier `secret` ([`spelling_given`]).
const LEAK: &str = "(define-library (t leak)
  (export get-secret bump-secret! keep-secret priv-as-a-value)
  (import (scheme base))
  (begin
    (define secret 42)
    (define-syntax keep-secret
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))
    (define-syntax get-secret (syntax-rules () ((_) secret)))
    (define-syntax bump-secret! (syntax-rules () ((_) (set! secret (+ secret 1)))))
    (define-syntax priv (syntax-rules () ((_ x) x)))
    (define-syntax priv-as-a-value (syntax-rules () ((_) (list priv))))))
(import (scheme base) (t leak))
";

/// The spelling relinking gives a template's `secret` is no name the code
/// already compiled reads: `h` and `b` expanded `get-secret` and
/// `bump-secret!` before the program defined that spelling, and still read
/// and assign the library's variable, as does an expansion after the
/// definition; the program's definition is the program's own. chibi 0.12
/// and Gauche 0.9.15 answer the same for a name the program defines.
/// Before #837's second PR `h` read by name, and answered `mine`.
fn defining_the_relinked_spelling<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> [String; 2] {
    interp
        .eval_program(&format!(
            "{LEAK}(define (h) (get-secret)) (define (b) (bump-secret!))"
        ))
        .unwrap();
    let spelling = spelling_given(&interp, "keep-secret", "secret");
    interp
        .eval_program(&format!("(define {spelling} 'mine)"))
        .unwrap();
    // Each answer is shown before the next evaluation, which may collect.
    let after = interp.display_tagged(
        interp
            .eval_str("(let* ((bumped (b)) (read (h))) (list read (get-secret)))")
            .unwrap(),
    );
    let own = interp.display_tagged(interp.eval_str(&spelling).unwrap());
    [after, own]
}

#[test]
fn a_definition_of_a_relinked_spelling_captures_nothing() {
    let expected = ["(43 43)".to_string(), "mine".to_string()];
    assert_eq!(
        defining_the_relinked_spelling(common::vm_interpreter()),
        expected,
        "VM"
    );
    assert_eq!(
        defining_the_relinked_spelling(common::tree_walker_interpreter()),
        expected,
        "tree-walker"
    );
}

/// A library whose macros read its private `secret`, expand its private
/// keyword `priv`, and make a macro that keeps the identifier `secret` or
/// `priv` ([`spelling_given`]).
const NO_NAME: &str = "(define-library (t noname)
  (export get-secret keep-secret use-priv keep-priv)
  (import (scheme base))
  (begin
    (define secret 42)
    (define-syntax priv (syntax-rules () ((_ x) (list 'priv x))))
    (define-syntax get-secret (syntax-rules () ((_) secret)))
    (define-syntax keep-secret
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))
    (define-syntax use-priv (syntax-rules () ((_ x) (priv x))))
    (define-syntax keep-priv
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_ x) (priv x)))))))))
(import (scheme base) (t noname))
";

/// Expansions of `(t noname)`'s macros at top level and in a procedure.
const NO_NAME_EXPANSIONS: &str = "(define (h) (get-secret))
(use-priv 1)
(get-secret)
(define (k) (use-priv 2))
";

/// What `source` answers, or `error` with its message.
fn answer_or_error<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
    source: &str,
) -> Result<String, String>
where
    B::Error: std::fmt::Display,
{
    match interp.eval_str(source) {
        Ok(value) => Ok(interp.display_tagged(&value)),
        Err(e) => Err(e.to_string()),
    }
}

/// The spelling relinking gives a template identifier is no name in a
/// program's text (#837, #873). The program writes each spelling, as only a
/// test that read it can: as a reference, as an assignment's target, as
/// the head of a form, for the library's private variable and for its
/// private keyword. Each is an error about a name that is not defined, and
/// the library's variable and keyword are what they were. chibi 0.12 and
/// Gauche 0.9.15 answer the same for a name the program wrote and bound
/// nowhere. Until the switch the spelling was an alias in the program's
/// namespace: the reference read 42, the assignment wrote the library's
/// variable, the form expanded the library's private macro, and assigning
/// the keyword's spelling was refused as an assignment to a macro.
fn writing_the_relinked_spellings<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> Vec<String>
where
    B::Error: std::fmt::Display,
{
    interp
        .eval_program(&format!("{NO_NAME}{NO_NAME_EXPANSIONS}"))
        .expect("the library and the expansions");
    let secret = spelling_given(&interp, "keep-secret", "secret");
    let keyword = spelling_given(&interp, "keep-priv", "priv");
    let refused = |source: String| match answer_or_error(&interp, &source) {
        Ok(answer) => format!("answered {answer}"),
        Err(message) => {
            assert!(
                !message.contains("is a macro"),
                "{source} was refused as a keyword: {message}"
            );
            "refused".to_string()
        }
    };
    vec![
        refused(secret.clone()),
        refused(format!("(set! {secret} 'hacked)")),
        answer_or_error(&interp, "(list (h) (get-secret))").expect("reads"),
        refused(format!("({keyword} 2)")),
        refused(format!("(set! {keyword} 0)")),
        answer_or_error(&interp, "(use-priv 3)").expect("expands"),
    ]
}

#[test]
fn a_relinked_spelling_is_no_name_in_the_programs_text() {
    let expected = [
        "refused", "refused", "(42 42)", "refused", "refused", "(priv 3)",
    ];
    assert_eq!(
        writing_the_relinked_spellings(common::vm_interpreter()),
        expected,
        "VM"
    );
    assert_eq!(
        writing_the_relinked_spellings(common::tree_walker_interpreter()),
        expected,
        "tree-walker"
    );
}

/// After expansions of `(t noname)`'s macros, at top level and in a
/// procedure: whether the spelling relinking gave the private `secret` or
/// the private `priv` is a name of the program's, and every name the
/// program's namespace lists that starts as one of them would.
fn names_relinking_left<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> (bool, bool, Vec<String>)
where
    B::Error: std::fmt::Display,
{
    interp
        .eval_program(&format!("{NO_NAME}{NO_NAME_EXPANSIONS}"))
        .expect("the library and the expansions");
    let secret = spelling_given(&interp, "keep-secret", "secret");
    let keyword = spelling_given(&interp, "keep-priv", "priv");
    let env = common::global_env(&interp);
    let heap = interp.backend().heap();
    let mut listed: Vec<String> = env
        .local_names(heap)
        .into_iter()
        .chain(env.get_all_names(heap))
        .chain(env.weak_entry_names_for_tests())
        .filter(|name| name.starts_with("secret.") || name.starts_with("priv."))
        .collect();
    listed.sort();
    listed.dedup();
    (
        is_a_name(&interp, &secret),
        is_a_name(&interp, &keyword),
        listed,
    )
}

/// A relinked reference mints no spelling in the program (#837's
/// acceptance): after expansions at top level and in a procedure, the
/// spelling the expansions gave the library's private variable and its
/// private keyword is nothing `get` answers and no slot, and the program's
/// namespace lists no name that starts `secret.` or `priv.`. Before the
/// switch each spelling was an alias, which `get` answered.
#[test]
fn a_relinked_reference_mints_no_spelling() {
    let none = (false, false, Vec::<String>::new());
    assert_eq!(names_relinking_left(common::vm_interpreter()), none, "VM");
    assert_eq!(
        names_relinking_left(common::tree_walker_interpreter()),
        none,
        "tree-walker"
    );
}

/// A relinked expansion leaves the program's names as they were: the
/// namespace's `local_names`, `bindings` and `get_all_names`, its
/// placeholders, the count of binding records and what the namespace has
/// charged for its tables, before the first expansions of `(t noname)`'s
/// macros, which define nothing, and after them. Before the switch the
/// expansions installed two aliases, and the namespace charged for the
/// table that held them.
fn a_relinked_expansion_leaves<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> [(NamesAndRecords, Option<usize>); 2] {
    interp.eval_program(NO_NAME).expect("the library");
    let read = |interp: &patina_interpreter::Interpreter<B>| {
        interp.eval_program("(gc)").expect("collects");
        (
            names_and_records(interp),
            common::global_env(interp).charged_bytes(),
        )
    };
    // `(patina debug)`'s import is part of the baseline.
    interp
        .eval_program("(import (patina debug))")
        .expect("the import");
    let before = read(&interp);
    interp
        .eval_program(
            "(get-secret) (list (use-priv 1)) ((lambda () (list (get-secret) (use-priv 2))))",
        )
        .expect("the expansions");
    [before, read(&interp)]
}

#[test]
fn a_relinked_expansion_leaves_the_programs_names_alone() {
    let [vm_before, vm_after] = a_relinked_expansion_leaves(common::vm_interpreter());
    let [tw_before, tw_after] = a_relinked_expansion_leaves(common::tree_walker_interpreter());
    assert_eq!(
        [vm_after, tw_after],
        [vm_before, tw_before],
        "[VM, tree-walker]"
    );
}

/// Only an identifier of the expansion is the relinked one. The program
/// defines a macro of its own whose template writes the very spelling an
/// expansion gave the library's private `secret`, and uses it in the same
/// form as the library's macro, whose expansion's entry for that spelling
/// is then in the form's table. The table answers an identifier only if it
/// carries the scope of the expansion that relinked it, and the program's
/// macro's does not: its reference is unbound, and after the program
/// defines the spelling, the program's own, while the library's macro
/// reads 42 throughout. Before the switch the spelling was an alias in the
/// program's namespace, and the program's macro read 42 through it.
fn a_programs_template_writing_the_spelling<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> [String; 2]
where
    B::Error: std::fmt::Display,
{
    interp
        .eval_program(&format!("{NO_NAME}{NO_NAME_EXPANSIONS}"))
        .expect("the library and the expansions");
    let spelling = spelling_given(&interp, "keep-secret", "secret");
    interp
        .eval_program(&format!(
            "(define-syntax mine (syntax-rules () ((_) {spelling})))"
        ))
        .expect("the program's macro");
    let unbound = answer_or_error(
        &interp,
        "(list (get-secret) (guard (e (#t 'unbound)) (mine)) (get-secret))",
    )
    .expect("one form");
    interp
        .eval_program(&format!("(define {spelling} 'own)"))
        .expect("the program's definition");
    let own =
        answer_or_error(&interp, "(list (get-secret) (mine) (get-secret) (h))").expect("one form");
    [unbound, own]
}

#[test]
fn only_an_identifier_of_the_expansion_is_the_relinked_one() {
    let expected = ["(42 unbound 42)".to_string(), "(42 own 42 42)".to_string()];
    assert_eq!(
        a_programs_template_writing_the_spelling(common::vm_interpreter()),
        expected,
        "VM"
    );
    assert_eq!(
        a_programs_template_writing_the_spelling(common::tree_walker_interpreter()),
        expected,
        "tree-walker"
    );
}

/// How many names a collision library's template writes that are spelled
/// as relinking might spell its private `secret`.
const COLLISION_RANGE: usize = 400;

/// What the names a collision library's template writes are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WrittenNames {
    /// Bound nowhere.
    Unbound,
    /// The library's own variables, which the program does not import: each
    /// is relinked, as the private `secret` is.
    Private,
    /// The library's variables, which the program imports: each is one
    /// binding on both sides, and is left as the template wrote it.
    Shared,
}

/// Set in the child [`alone_in_a_process`] runs.
const ALONE: &str = "PATINA_MDE_ALONE_IN_A_PROCESS";

/// Whether this process is the one the test `test` has to itself. If it is
/// not, the test is run in a child that is, alone and on one thread, the
/// child must pass, and the caller has nothing left to do.
///
/// For a test that writes a range of names around a number it read and
/// needs the next library's number to fall in the range: the numbers come
/// from counters the whole process shares, and the other tests of this
/// file, on their threads, take thousands between two forms of one test.
fn alone_in_a_process(test: &str) -> bool {
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .env(ALONE, "1")
        .args(["--exact", test, "--test-threads=1"])
        .output()
        .expect("run the child");
    assert!(
        child.status.success(),
        "{test}, alone in a process: {}\n{}{}",
        child.status,
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    false
}

/// The number a relinked spelling of `secret` starts with after its dot: the
/// part that tells one library's spelling from another's. Read only to
/// write a range of names around it and to check the range was wide enough;
/// what follows it is not read.
fn number_after_secret(spelling: &str) -> usize {
    let digits: String = spelling
        .strip_prefix("secret.")
        .unwrap_or_else(|| panic!("{spelling} is no spelling of `secret`"))
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .parse()
        .unwrap_or_else(|_| panic!("{spelling} has no number after `secret.`"))
}

/// A library whose one template writes its private `secret` beside every
/// name `secret.k` for `k` in a range that starts where a library defined
/// just before it had its spelling, so that one of them is the spelling
/// relinking would give the private `secret` if nothing kept it clear of
/// the template's own names. `names` says what those names are to the
/// library and to the program. The program reads each `secret.k` in a
/// procedure of its own, under a `guard`. Answers what the template's
/// `secret` read and what each `secret.k` read, having checked from the
/// library's own relinked spelling that its number fell in the range and
/// that it is one of the names the template writes.
fn a_template_writing_the_relinked_spelling<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
    names_are: WrittenNames,
) -> (String, Vec<String>)
where
    B::Error: std::fmt::Display,
{
    interp
        .eval_program(
            "(define-library (t first)
  (export keep-first)
  (import (scheme base))
  (begin
    (define secret 'first)
    (define-syntax keep-first
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(import (scheme base) (t first))",
        )
        .expect("the first library");
    let first = number_after_secret(&spelling_given(interp, "keep-first", "secret"));
    let names: Vec<String> = (first..=first + COLLISION_RANGE)
        .map(|k| format!("secret.{k}"))
        .collect();
    let (exports, definitions) = if names_are == WrittenNames::Unbound {
        (String::new(), String::new())
    } else {
        (
            names.join(" "),
            names
                .iter()
                .map(|name| format!("(define {name} '{name})"))
                .collect::<Vec<_>>()
                .join("\n    "),
        )
    };
    let import = if names_are == WrittenNames::Shared {
        "(t collide)"
    } else {
        "(only (t collide) both keep-second)"
    };
    let thunks = names
        .iter()
        .map(|name| format!("(lambda () {name})"))
        .collect::<Vec<_>>()
        .join(" ");
    interp
        .eval_program(&format!(
            "(define-library (t collide)
  (export both keep-second {exports})
  (import (scheme base))
  (begin
    (define secret 42)
    {definitions}
    (define-syntax keep-second
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))
    (define-syntax both (syntax-rules () ((_) (list secret (list {thunks})))))))
(import {import})
(define read (both))"
        ))
        .expect("the collision library");
    let second_spelling = spelling_given(interp, "keep-second", "secret");
    let second = number_after_secret(&second_spelling);
    assert!(
        (first..=first + COLLISION_RANGE).contains(&second),
        "the range missed the library's spelling: {second} is not in {first}..={}",
        first + COLLISION_RANGE
    );
    // The number alone falling in the range is not enough: were the
    // spelling to gain anything after it, no name the template writes
    // would meet it, and the test would pass for that reason.
    assert!(
        names.contains(&second_spelling),
        "the library's spelling {second_spelling} is none of the names the template writes"
    );
    let private = answer_or_error(interp, "(car read)").expect("the template's secret");
    let written = (0..names.len())
        .map(|k| {
            answer_or_error(
                interp,
                &format!("(guard (e (#t 'unbound)) ((list-ref (cadr read) {k})))"),
            )
            .expect("a guarded read")
        })
        .collect();
    (private, written)
}

/// A template that writes a name spelled as relinking would spell its
/// private `secret`, a name bound nowhere, reads nothing by it: the private
/// `secret` reads the library's 42 and every `secret.k` is unbound, as
/// chibi 0.12 and Gauche 0.9.15 answer for a template's unbound name. The
/// template's own text carries its expansion's scope as the relinked
/// identifier does, so relinking spells the private one clear of the names
/// the template writes (`relink_spelling`'s `taken`). Until the switch the
/// spelling was an alias, a name, and the `secret.k` that met it read 42.
#[test]
fn a_template_that_writes_the_relinked_spelling_unbound_reads_nothing() {
    if !alone_in_a_process("a_template_that_writes_the_relinked_spelling_unbound_reads_nothing") {
        return;
    }
    fn check<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>, backend: &str)
    where
        B::Error: std::fmt::Display,
    {
        let (private, written) =
            a_template_writing_the_relinked_spelling(&interp, WrittenNames::Unbound);
        assert_eq!(private, "42", "{backend}");
        let bound: Vec<(usize, &String)> = written
            .iter()
            .enumerate()
            .filter(|(_, read)| *read != "unbound")
            .collect();
        assert!(
            bound.is_empty(),
            "{backend}: names the template wrote, by their place in the range, read {bound:?}"
        );
        assert_eq!(written.len(), COLLISION_RANGE + 1, "{backend}");
    }
    check(common::vm_interpreter(), "VM");
    check(common::tree_walker_interpreter(), "tree-walker");
}

/// A template that writes names spelled as relinking would spell its
/// private `secret`, each a variable of the library's own, reads its own
/// value by each and the library's 42 by `secret`, as chibi 0.12 and
/// Gauche 0.9.15 answer (`expansion/relinked-names.scm`'s first row is the
/// same over forty names, which meet the spelling only by chance). Twice:
/// with the names imported by the program, so that each is one binding on
/// both sides and is left as written, where relinking has to spell the
/// private `secret` clear of what the template writes; and with the names
/// private to the library, so that each is relinked too, where it also has
/// to spell each mention clear of what it has given another in the same
/// expansion. Before the switch the alias's mint skipped a spelling the
/// use site bound, and the first passed for that reason.
#[test]
fn a_template_that_writes_the_relinked_spelling_reads_its_own() {
    if !alone_in_a_process("a_template_that_writes_the_relinked_spelling_reads_its_own") {
        return;
    }
    fn check<B: patina_runtime::Backend>(
        interp: patina_interpreter::Interpreter<B>,
        names_are: WrittenNames,
        backend: &str,
    ) where
        B::Error: std::fmt::Display,
    {
        let (private, written) = a_template_writing_the_relinked_spelling(&interp, names_are);
        assert_eq!(private, "42", "{backend}, {names_are:?}");
        assert_eq!(written.len(), COLLISION_RANGE + 1, "{backend}");
        let wrong: Vec<(usize, &String)> = written
            .iter()
            .enumerate()
            .filter(|(_, read)| !read.starts_with("secret."))
            .collect();
        assert!(
            wrong.is_empty(),
            "{backend}, {names_are:?}: names that did not read their own value, by their place \
             in the range: {wrong:?}"
        );
        let mut distinct = written.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            written.len(),
            "{backend}, {names_are:?}: two names read one value"
        );
    }
    for names_are in [WrittenNames::Shared, WrittenNames::Private] {
        check(common::vm_interpreter(), names_are, "VM");
        check(common::tree_walker_interpreter(), names_are, "tree-walker");
    }
}

/// A generator whose template writes every name `secret.k` for `k` in a
/// range that starts where a library defined just before it had its
/// spelling, and a library, `(t gen-mid)`, defined just after it, that
/// runs the generator at its top level and hands it its own private
/// `secret`, then exports the macro it made. The made macro's template
/// holds each `secret.k` as an identifier its generator's expansion
/// introduced, and the middle library's `secret` as a name written where
/// the macro was made. Expanded in the program, the made macro relinks
/// that `secret`, which the program cannot name, and the spelling it gives
/// it is one of the `secret.k` if nothing keeps it clear of the names the
/// macro inherited from its generator (`relink_spelling`'s `taken`, its
/// second clause). The program reads each `secret.k` in a procedure of
/// the made macro's template, under a `guard`. Answers what the handed
/// `secret` read and what each `secret.k` read, having checked from the
/// middle library's own relinked spelling that its number fell in the range
/// and that it is one of the names the generator wrote.
fn a_generator_writing_the_relinked_spelling<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
) -> (String, Vec<String>)
where
    B::Error: std::fmt::Display,
{
    interp
        .eval_program(
            "(define-library (t gen-first)
  (export keep-gen-first)
  (import (scheme base))
  (begin
    (define secret 'first)
    (define-syntax keep-gen-first
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(import (scheme base) (t gen-first))",
        )
        .expect("the first library");
    let first = number_after_secret(&spelling_given(interp, "keep-gen-first", "secret"));
    let names: Vec<String> = (first..=first + COLLISION_RANGE)
        .map(|k| format!("secret.{k}"))
        .collect();
    let thunks = names
        .iter()
        .map(|name| format!("(lambda () {name})"))
        .collect::<Vec<_>>()
        .join(" ");
    interp
        .eval_program(&format!(
            "(define-library (t gen-writes)
  (export gen)
  (import (scheme base))
  (begin
    (define-syntax gen
      (syntax-rules ()
        ((_ name s)
         (define-syntax name (syntax-rules () ((_) (list s (list {thunks}))))))))))
(define-library (t gen-mid)
  (export made keep-mid)
  (import (scheme base) (t gen-writes))
  (begin
    (define secret 42)
    (define-syntax keep-mid
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))
    (gen made secret)))
(import (t gen-mid))
(define read (made))"
        ))
        .expect("the generator and the middle library");
    let mid_spelling = spelling_given(interp, "keep-mid", "secret");
    let mid = number_after_secret(&mid_spelling);
    assert!(
        (first..=first + COLLISION_RANGE).contains(&mid),
        "the range missed the middle library's spelling: {mid} is not in {first}..={}",
        first + COLLISION_RANGE
    );
    assert!(
        names.contains(&mid_spelling),
        "the middle library's spelling {mid_spelling} is none of the names the generator writes"
    );
    let handed = answer_or_error(interp, "(car read)").expect("the handed secret");
    let written = (0..names.len())
        .map(|k| {
            answer_or_error(
                interp,
                &format!("(guard (e (#t 'unbound)) ((list-ref (cadr read) {k})))"),
            )
            .expect("a guarded read")
        })
        .collect();
    (handed, written)
}

/// A made macro relinks a name written where it was made, spelled clear of
/// the names its generator wrote into it: the middle library's private
/// `secret`, handed in, reads its 42, and every `secret.k` the generator
/// wrote, bound nowhere, is unbound, one of them the very spelling the
/// relinked `secret` would have had. chibi 0.12 and Gauche 0.9.15 answer
/// so (`(42 unbound …)`, measured 2026-11-20 over a fixed range of six
/// names, the libraries as files for chibi). Without the clause the
/// expansion's own `secret.k` of that spelling read 42 (#837's mutation
/// stage, M33).
#[test]
fn a_generators_written_name_spelled_as_a_relinked_one_reads_nothing() {
    if !alone_in_a_process("a_generators_written_name_spelled_as_a_relinked_one_reads_nothing") {
        return;
    }
    fn check<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>, backend: &str)
    where
        B::Error: std::fmt::Display,
    {
        let (handed, written) = a_generator_writing_the_relinked_spelling(&interp);
        assert_eq!(handed, "42", "{backend}");
        assert_eq!(written.len(), COLLISION_RANGE + 1, "{backend}");
        let bound: Vec<(usize, &String)> = written
            .iter()
            .enumerate()
            .filter(|(_, read)| *read != "unbound")
            .collect();
        assert!(
            bound.is_empty(),
            "{backend}: names the generator wrote, by their place in the range, read {bound:?}"
        );
    }
    check(common::vm_interpreter(), "VM");
    check(common::tree_walker_interpreter(), "tree-walker");
}

/// A generated macro carries the spelling relinking gave its template's
/// `secret`, and the program then defines that spelling. A procedure that
/// expanded the macro before the definition, an expansion after it and a
/// procedure compiled after it all read the library's variable: the
/// generated macro carries the record with the identifier, and nothing
/// reads the spelling by name. chibi 0.12 and Gauche 0.9.15 answer
/// `(42 42 42)` for a name the program defines. Before #837's second PR a
/// carried identifier was read by name, and all three answered `mine`.
fn defining_a_carried_spelling<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> [String; 2] {
    interp
        .eval_program(
            "(define-library (t gm)
  (export def-getter)
  (import (scheme base))
  (begin
    (define secret 42)
    (define-syntax def-getter
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(import (scheme base) (t gm))
(def-getter get)
(define (early) (get))",
        )
        .unwrap();
    let spelling = common::carried_spelling(&interp, &common::global_env(&interp), "get", "secret");
    interp
        .eval_program(&format!("(define {spelling} 'mine) (define (late) (get))"))
        .unwrap();
    // Each answer is shown before the next evaluation, which may collect.
    let read = interp.display_tagged(interp.eval_str("(list (early) (get) (late))").unwrap());
    let own = interp.display_tagged(interp.eval_str(&spelling).unwrap());
    [read, own]
}

#[test]
fn a_definition_of_a_carried_spelling_captures_no_later_expansion() {
    let expected = ["(42 42 42)".to_string(), "mine".to_string()];
    assert_eq!(
        defining_a_carried_spelling(common::vm_interpreter()),
        expected,
        "VM"
    );
    assert_eq!(
        defining_a_carried_spelling(common::tree_walker_interpreter()),
        expected,
        "tree-walker"
    );
}

/// A generated definer run twice keeps two keywords. `(t defdef)`'s
/// `def-definer` makes a definer in the program whose template defines a
/// keyword spelled as the library's private `priv`, at top level, and a
/// macro that uses it. The binder was relinked with its references when
/// the definer was generated, so each run of the definer binds it at its
/// own scopes, and each generated macro expands the keyword of its own
/// run: `(one 3)` and `(two 4)`, with the library's own macro still
/// `lib-priv`. Gauche 0.9.15 answers the same. chibi 0.12 answers
/// `((one 1) (one 2))` and `((two 3) (two 4) (two 5))`: its top-level
/// `define-syntax` lands on the library's own keyword, so every user of
/// the spelling expands the newest definition. Before #837's second PR
/// the carried binder was bound by name, the second run redefined the
/// first's keyword, and Patina answered `(two 3)` too.
#[test]
fn a_generated_definer_run_twice_keeps_two_keywords() {
    let program = "(define-library (t defdef)
  (export def-definer use-priv)
  (import (scheme base))
  (begin
    (define-syntax priv (syntax-rules () ((_ x) (list 'lib-priv x))))
    (define-syntax use-priv (syntax-rules () ((_ x) (priv x))))
    (define-syntax def-definer
      (syntax-rules ()
        ((_ d)
         (define-syntax d
           (syntax-rules ()
             ((_ n tag)
              (begin (define-syntax priv (syntax-rules () ((_ y) (list 'tag y))))
                     (define-syntax n (syntax-rules () ((_ y) (priv y)))))))))))))
(import (scheme base) (t defdef))
(def-definer d)
(d g one)
(define first (list (g 1) (use-priv 2)))
(d g2 two)
(define (later) (list (g 3) (g2 4) (use-priv 5)))
(list first (later))";
    let expected = "(((one 1) (lib-priv 2)) ((one 3) (two 4) (lib-priv 5)))".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A generated macro that carries three relinks, one of each kind of
/// target: `read`, which `(t three)`'s `make-reader` makes in the program,
/// mentions the library's private variable `secret` (a namespace's slot),
/// the `count` the library's definer introduced beside the plain `count`
/// (an introduced definition), and `helper`, a keyword private to a
/// splice (a scoped keyword). The program has a `secret`, a `count` and a
/// `helper` of its own. `read` is expanded in forms after the one that
/// made it, at top level and in a procedure, past collections and an
/// assignment by the library, and reads all three of the library's. Its
/// macro object holds the three records, each under the spelling its
/// template wrote. chibi 0.12 answers the same with the library as a file
/// and without the collections (2026-11-17); Gauche 0.9.15 has no `(srfi
/// 188)`. Run in a release `gc-check` build too, where a record no link
/// may name is refused at every one of the three. With the new expander
/// (#1640) a macro's identifiers know where they are from, and it carries
/// nothing beside them.
fn three_carried_relinks<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> (String, Vec<String>) {
    let answer = interp
        .eval_program(
            "(define-library (t three)
  (import (scheme base) (srfi 188))
  (export make-reader bump! plain-count)
  (begin
    (define secret 42)
    (define count 100)
    (define (plain-count) count)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax def-state
      (syntax-rules ()
        ((_ maker)
         (begin
           (define count 0)
           (splicing-let-syntax ((helper (syntax-rules () ((_ x) (list 'helped x)))))
             (define-syntax maker
               (syntax-rules ()
                 ((_ name)
                  (define-syntax name
                    (syntax-rules ()
                      ((_) (begin (set! count (+ count 1))
                                  (helper (list secret count))))))))))))))
    (def-state make-reader)))
(import (scheme base) (patina debug) (t three))
(define secret 'program)
(define count 'program)
(define-syntax helper (syntax-rules () ((_ x) 'the-programs)))
(make-reader read)
(gc) (gc)
(define first (read))
(define (later) (read))
(bump!)
(gc)
(let* ((second (later)) (third (read)))
  (list first second third (plain-count) secret count (helper 0)))",
        )
        .unwrap();
    let answer = interp.display_tagged(answer);
    let global = common::global_env(&interp);
    let mut written = patina_core::NoGcScope::with_cx(interp.backend().heap(), |cx| {
        let read = cx.lookup(&global, "read").expect("the generated macro");
        cx.macro_relinks(read)
            .iter()
            .map(|carried| carried.written.to_string())
            .collect::<Vec<_>>()
    });
    written.sort();
    (answer, written)
}

#[test]
fn a_generated_macro_carries_a_relink_of_each_kind() {
    let expected = (
        "((helped (42 1)) (helped (43 2)) (helped (43 3)) 100 program program the-programs)"
            .to_string(),
        match common::new_expander() {
            true => vec![],
            false => vec![
                "count".to_string(),
                "helper".to_string(),
                "secret".to_string(),
            ],
        },
    );
    assert_eq!(
        three_carried_relinks(common::vm_interpreter()),
        expected,
        "VM"
    );
    assert_eq!(
        three_carried_relinks(common::tree_walker_interpreter()),
        expected,
        "tree-walker"
    );
}

/// A generated macro can hold two identifiers of one spelling that two
/// expansions relinked, each under its own guard (#837): `(t two-guards)`'s
/// `outer` hands its own mention of the private `secret` to the private
/// `inner`, whose template writes `secret` too, so the macro `inner` makes
/// holds `inner`'s `secret` and `outer`'s, both given the spelling
/// relinking gives the library's `secret` and both meaning it. The made
/// macro carries a relink for each, by guard and spelling, and expanded in
/// later forms, at top level and in a procedure, after the library has
/// assigned the variable and the program has defined a `secret` of its
/// own, both read the library's. chibi 0.12 and Gauche 0.9.15 answer the
/// same (2026-11-20). Carried by spelling alone, one of the two was read
/// by name and was unbound (#837's mutation stage).
#[test]
fn a_generated_macro_carries_two_expansions_relinks_of_one_spelling() {
    let program = "(define-library (t two-guards)
  (export outer bump!)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax inner
      (syntax-rules ()
        ((_ name passed) (define-syntax name (syntax-rules () ((_) (list secret passed)))))))
    (define-syntax outer (syntax-rules () ((_ name) (inner name secret))))))
(import (scheme base) (t two-guards))
(define secret 'program)
(outer g)
(bump!)
(define (h) (g))
(list (g) (h) secret)";
    let expected = "((43 43) (43 43) program)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A template's `quote` that is its library's own macro stays that macro
/// at a use site whose `quote` is the standard one (#837): `(t own-quote)`
/// defines a `quote` of its own, which its macros' templates write as
/// `(quote x)` and as `'x`, and the program imports the standard `quote`.
/// The use site resolves such a head to its own `quote`, so relinking
/// renames the head as it renames any other occurrence, keeping its
/// scopes, and the form's table answers it with the library's macro; the
/// datum is left alone. At top level and in a procedure. chibi 0.12 and
/// Gauche 0.9.15 answer the same (2026-11-20). Left as the template wrote
/// it, the head was the program's `quote`, and each use answered its datum
/// (#837's mutation stage).
#[test]
fn a_templates_quote_that_is_its_librarys_own_macro_stays_that_macro() {
    let program = "(define-library (t own-quote)
  (export q-of q-short)
  (import (except (scheme base) quote) (rename (only (scheme base) quote) (quote core-quote)))
  (begin
    (define-syntax quote
      (syntax-rules () ((_ x) (list (core-quote lib-quoted) (core-quote x)))))
    (define-syntax q-of (syntax-rules () ((_ x) (quote x))))
    (define-syntax q-short (syntax-rules () ((_ x) 'x)))))
(import (scheme base) (t own-quote))
(define (h) (list (q-of there) (q-short again)))
(list (q-of hello) (q-short world) (h) 'plain)";
    let expected =
        "((lib-quoted hello) (lib-quoted world) ((lib-quoted there) (lib-quoted again)) plain)"
            .to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A desugar-time error that names a relinked identifier names it as its
/// template wrote it: the library's private keyword `priv` used as a
/// value is refused as `priv`, where the message read `priv.N`, the
/// spelling relinking gave it.
#[test]
fn a_relinked_keyword_used_as_a_value_is_named_as_written() {
    let program = format!("{LEAK}(priv-as-a-value)");
    for (backend, message) in [
        ("VM", common::try_eval_program_vm(&program).unwrap_err()),
        (
            "tree-walker",
            common::try_eval_program_tree_walker(&program).unwrap_err(),
        ),
    ] {
        assert!(
            message.contains("invalid use of syntax as a value: `priv` is a macro"),
            "{backend}: {message}"
        );
    }
}

/// A template of a library binds the word it is given, and mentions a name of
/// the library's. Where the use gives that very name, the reference is still
/// the library's, at top level as in a procedure (#888). A program can also
/// give the spelling that relinking gave the reference, which it reads out of
/// a macro that carries it. chibi 0.12 and Gauche 0.9.15 answer alike for the
/// words that a program can write.
#[test]
fn a_word_from_the_use_does_not_capture_a_library_templates_name() {
    fn check<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>, backend: &str)
    where
        B::Error: std::fmt::Display,
    {
        interp
            .eval_program(
                "(define-library (t pv)
  (export with-word keep-secret)
  (import (scheme base))
  (begin
    (define secret 42)
    (define-syntax with-word
      (syntax-rules () ((_ v) (let ((v 1)) (list v secret (procedure? car))))))
    (define-syntax keep-secret
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(import (scheme base) (t pv))",
            )
            .expect("the library");
        let spelling = spelling_given(&interp, "keep-secret", "secret");
        for given in ["x", "car", "secret", spelling.as_str()] {
            for (place, code) in [
                ("at top level", format!("(with-word {given})")),
                (
                    "in a procedure",
                    format!("((lambda () (with-word {given})))"),
                ),
            ] {
                assert_eq!(
                    answer_or_error(&interp, &code),
                    Ok("(1 42 #t)".to_string()),
                    "{backend}, {place}: {given}"
                );
            }
        }
    }
    check(common::vm_interpreter(), "VM");
    check(common::tree_walker_interpreter(), "tree-walker");
}

/// A definition of the very spelling that relinking gave a template's name,
/// made by a name that the macro's use passed in, does not capture it. `(t
/// amb)`'s `gen` defines its private `x` at top level, at its expansion's
/// scopes, and a macro `g` whose template reads `x` and defines the name that
/// `gen`'s use handed it. The program reads the spelling relinking gives `x`
/// and hands it to `gen`, so `(g)` defines that spelling at its own scopes,
/// and the template's `x` carries the scopes of both expansions. It means
/// `gen`'s, as in chibi 0.12 and Gauche 0.9.15 for a use that hands `x`
/// itself. Until #1447 the reference was ambiguous.
#[test]
fn a_definition_of_a_relinked_spelling_does_not_capture_the_templates_name() {
    fn check<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>, backend: &str)
    where
        B::Error: std::fmt::Display,
    {
        interp
            .eval_program(
                "(define-library (t amb)
  (export gen keep-x)
  (import (scheme base))
  (begin
    (define x 'lib-x)
    (define-syntax keep-x
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) x))))))
    (define-syntax gen
      (syntax-rules ()
        ((_ g u)
         (begin
           (define x 1)
           (define-syntax g
             (syntax-rules () ((_) (begin (define u 2) x))))))))))
(import (scheme base) (t amb))",
            )
            .expect("the library");
        let spelling = spelling_given(&interp, "keep-x", "x");
        for given in [spelling.as_str(), "x"] {
            answer_or_error(&interp, &format!("(gen g {given})")).expect("gen");
            assert_eq!(
                answer_or_error(&interp, "(g)"),
                Ok("1".to_string()),
                "{backend}: {given}"
            );
        }
    }
    check(common::vm_interpreter(), "VM");
    check(common::tree_walker_interpreter(), "tree-walker");
}

/// Two expansions of a macro are given one spelling for its private name
/// (the spelling is a function of the macro's environment, the name and
/// the mention), so the spelling cannot keep them apart: here the outer
/// expansion's `let` binds `helper` and the inner expansion, nested in its
/// body, mentions the library's `helper` free. The renamed occurrences keep
/// their scopes, which do keep them apart. chibi 0.12 and Gauche 0.9.15 both
/// answer `(lib (lib 0))` and `(lib (lib (lib 0)))`, measured 2026-10-08;
/// with the spelling alone, both backends answered `(lib (local 0))`.
#[test]
fn nested_expansions_sharing_a_spelling_do_not_capture_each_other() {
    let program = "(define-library (t n)
  (export m)
  (import (scheme base))
  (begin
    (define helper 'lib)
    (define-syntax m
      (syntax-rules ()
        ((_ e) (list helper (let ((helper 'local)) e)))))))
(import (scheme base) (t n))
(list (m (m 0)) (m (m (m 0))))";
    let expected = "((lib (lib 0)) (lib (lib (lib 0))))";
    assert_eq!(common::eval_program_vm(program), expected, "VM");
    assert_eq!(
        common::eval_program_tree_walker(program),
        expected,
        "tree-walker"
    );
}

// ─── Early and relinked references across forms (#837) ──────────────────────
//
// 4b.10 replaced the spelling an early-bound template reference was renamed
// to (`f.0`, an import alias) with a link to the binding's record, and its
// second PR does the same for relinked references. These pin what programs
// answer through both, before and after each step.

/// Run `program` on each backend: `[VM, tree-walker]`.
fn on_both_backends(program: &str) -> [String; 2] {
    [
        common::eval_program_vm(program),
        common::eval_program_tree_walker(program),
    ]
}

/// #837's `def-getter-maker`: a library macro defines a macro in the
/// program whose template names the library's private `secret`. The
/// generated macro is expanded two collections and a program definition of
/// `secret` later, in another form, and still reads the library's binding,
/// which `bump!` has assigned since. Run under the stress lane and in a
/// release `gc-check` build too, where a freed record or cell panics.
#[test]
fn a_generated_macros_private_reference_survives_a_collection_and_a_program_definition() {
    let program = "(define-library (t getter)
  (export def-getter-maker bump!)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax def-getter-maker
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(import (scheme base) (patina debug) (t getter))
(def-getter-maker get)
(gc) (gc)
(define secret 'program)
(bump!)
(list (get) secret)";
    let expected = "(43 program)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// Three levels: a library macro generates a macro that generates a macro
/// whose template names the library's private `secret`. The innermost is
/// made in a later form than the middle one, after the program has defined
/// a `secret` of its own, and again inside a body; each reads the library's
/// binding, at top level, in a procedure under a local `secret`, and in the
/// body. chibi 0.12 (the library as a file) and Gauche 0.9.15 answer the
/// same (2026-11-16). One of #837's scoreboard rows, which the suite file
/// `expansion/relinked-names.scm` holds the rest of: it passed before the
/// second PR and must after.
#[test]
fn a_macro_generated_through_three_levels_reaches_the_private_variable() {
    let program = "(define-library (t nest)
  (export gen3 bump!)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax gen3
      (syntax-rules ()
        ((_ g2)
         (define-syntax g2
           (syntax-rules ()
             ((_ g1)
              (define-syntax g1
                (syntax-rules () ((_) secret)))))))))))
(import (scheme base) (t nest))
(gen3 mid)
(define secret 'program)
(mid inner)
(bump!)
(define first (list (inner) secret))
(define (later) (let ((secret 'local)) (inner)))
(bump!)
(list first (later) (let () (mid local-inner) (local-inner)))";
    let expected = "((43 program) 44 44)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// Two libraries: `(t genb)` runs `(t gena)`'s generator and exports the
/// macro it made, and has a private `secret` of its own. The exported
/// macro reads the first library's `secret`, from a third root that
/// defines another, before and after the first library assigns it, as a
/// macro the program makes with the same generator does. chibi 0.12 (the
/// libraries as files) and Gauche 0.9.15 answer the same (2026-11-16). A
/// scoreboard row of #837's second PR.
#[test]
fn a_macro_generated_across_two_libraries_reaches_the_first() {
    let program = "(define-library (t gena)
  (export mk bump!)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax mk
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(define-library (t genb)
  (export get-b)
  (import (scheme base) (t gena))
  (begin
    (define secret 'genb-own)
    (mk get-b)))
(import (scheme base) (t genb) (t gena))
(define secret 'program)
(define first (list (get-b) secret))
(bump!)
(mk get-p)
(list first (list (get-b) (get-p)))";
    let expected = "((42 program) (43 43))".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
    assert_eq!(
        [
            a_middle_library_defining_the_carried_spelling(common::vm_interpreter()),
            a_middle_library_defining_the_carried_spelling(common::tree_walker_interpreter()),
        ],
        ["(42 middle)", "(42 middle)"],
        "[VM, tree-walker]"
    );
}

/// The same where the middle library itself defines the spelling the
/// generated macro carries. `get-b` is made in `(t genb2)` by `(t gena2)`'s
/// generator, so its template's `secret` was relinked there and the macro
/// carries the identifier with `(t gena2)`'s record. `(t genb2)` also
/// defines a variable under that very spelling, which the test reads from
/// a macro `mk` made and writes into the library's text. Expanded in the
/// program, `get-b` reads `(t gena2)`'s 42: the carried identifier means
/// its record, and its spelling being a name of the macro's own
/// environment is a definition of that library's, which `get-own` reads.
/// Relinked by that name it would read `middle`.
fn a_middle_library_defining_the_carried_spelling<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> String
where
    B::Error: std::fmt::Display,
{
    interp
        .eval_program(
            "(define-library (t gena2)
  (export mk)
  (import (scheme base))
  (begin
    (define secret 42)
    (define-syntax mk
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(import (scheme base) (t gena2))",
        )
        .expect("the first library");
    let spelling = spelling_given(&interp, "mk", "secret");
    interp
        .eval_program(&format!(
            "(define-library (t genb2)
  (export get-b get-own)
  (import (scheme base) (t gena2))
  (begin
    (define {spelling} 'middle)
    (define (get-own) {spelling})
    (mk get-b)))
(import (t genb2))"
        ))
        .expect("the middle library");
    answer_or_error(&interp, "(list (get-b) (get-own))").expect("reads")
}

/// A macro a library makes with another library's generator, expanded in
/// that library's later forms (#837): `(t lib-user)` runs `(t lib-gen)`'s
/// `mk` at its top level, so the made macro's template names
/// `(t lib-gen)`'s private `secret`, relinked in that form, and the next
/// two forms of the same library expand it, a definition run as the
/// library loads and a procedure's. A library's forms are desugared one
/// after another by one desugarer, each with a table of its own, into
/// which each later form puts back the relink the macro carries. Both
/// read the generator's library's `secret`, before and after it assigns
/// it, past a `secret` of the library's own and the program's. chibi 0.12
/// and Gauche 0.9.15 answer the same (2026-11-20). A form that left its
/// table to the next had the next form's put-back find the old entry and
/// skip it, and the reference was read by its spelling, which is bound
/// nowhere (#837's mutation stage).
#[test]
fn a_macro_a_library_makes_is_expanded_in_its_later_forms() {
    let program = "(define-library (t lib-gen)
  (export mk bump!)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax mk
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
(define-library (t lib-user)
  (export read-it first-read)
  (import (scheme base) (t lib-gen))
  (begin
    (define secret 'user-own)
    (mk get)
    (define first-read (get))
    (define (read-it) (list (get) secret))))
(import (scheme base) (t lib-gen) (t lib-user))
(define secret 'program)
(bump!)
(list first-read (read-it) secret)";
    let expected = "(42 (43 user-own) program)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A redefinition: `get-old`, a macro the first `(t redef)`'s generator
/// made, and `h-old`, a procedure that expanded its `m`, each name the
/// first library's private `secret`, and still read it after the library
/// is redefined, imported again and two collections run, while a macro
/// made then and a fresh expansion of `m` read the new one's, which the
/// new `bump!` has assigned. Neither oracle redefines a library so (Gauche
/// 0.9.15 keeps the one module and answers the new library's value
/// throughout, `new` and then `(bumped new)` for all four; chibi 0.12
/// takes no `define-library` in a script), so it is a Rust test and not a
/// suite row. A scoreboard row of #837's second PR, run under the stress
/// lane and in a release `gc-check` build too, where a freed record or
/// cell panics.
#[test]
fn generated_macros_keep_the_library_they_were_made_from_across_a_redefinition() {
    let library = |value: &str| {
        format!(
            "(define-library (t redef-gen)
  (export mk m bump!)
  (import (scheme base))
  (begin
    (define secret '{value})
    (define (bump!) (set! secret (list 'bumped secret)))
    (define-syntax m (syntax-rules () ((_) secret)))
    (define-syntax mk
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))
"
        )
    };
    let program = format!(
        "{}(import (scheme base) (patina debug) (t redef-gen))
(mk get-old)
(define (h-old) (m))
{}(define before (list (get-old) (h-old) (m)))
(import (t redef-gen))
(gc) (gc)
(mk get-new)
(bump!)
(list before (list (get-old) (h-old) (get-new) (m)))",
        library("old"),
        library("new")
    );
    let expected = "((old old old) (old old (bumped new) (bumped new)))".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A definer of introduced state, across forms and collections: each run
/// of `(t intro)`'s `def-counter` introduces a `count` of its own beside
/// the library's plain `count`, and the getter and bumper it generates
/// name that one. The program has a `count` too. A procedure compiled
/// before the program's definition, and procedures compiled after it and
/// after collections, read and assign each run's own state; a run of the
/// definer in the program has another. Every write and the reads after it
/// are sequenced. chibi 0.12 (the library as a file) and Gauche 0.9.15
/// answer the same without the collections (2026-11-17). A scoreboard row
/// of #837's second PR, the second target that holds a relinked reference
/// to an introduced definition (`expansion/relinked-names.scm` has the
/// first): it passed before the switch and must after.
#[test]
fn a_definers_introduced_state_is_read_and_assigned_from_procedures_compiled_later() {
    let program = "(define-library (t intro)
  (export get1 bump1! get2 bump2! plain-count def-counter)
  (import (scheme base))
  (begin
    (define count 100)
    (define (plain-count) count)
    (define-syntax def-counter
      (syntax-rules ()
        ((_ getter bumper)
         (begin
           (define count 0)
           (define-syntax getter (syntax-rules () ((_) count)))
           (define-syntax bumper (syntax-rules () ((_) (set! count (+ count 1)))))))))
    (def-counter get1 bump1!)
    (def-counter get2 bump2!)))
(import (scheme base) (patina debug) (t intro))
(define (early) (bump1!) (get1))
(define count 'program)
(gc) (gc)
(define (later) (bump2!) (list (get1) (get2)))
(gc)
(define first (let* ((a (early)) (b (later))) (list a b)))
(def-counter get3 bump3!)
(gc) (gc)
(define (later3) (bump3!) (bump1!) (list (get1) (get2) (get3) (plain-count) count))
(let* ((c (later3)) (d (early))) (list first c d))";
    let expected = "((1 (1 1)) (2 1 1 100 program) 3)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// Private keywords of a splice, across forms and collections: `(t
/// splice)` keeps `helper` under a `splicing-let-syntax` and the recursive
/// `step` under a `splicing-letrec-syntax`, each bound at the splice's
/// scopes in the library's namespace and named by nothing a program can
/// write. Its own macro `answer` and the macros its generators make in the
/// program expand them, in the form after two collections and in a
/// procedure under a `let-syntax` of the spelling, past the program's own
/// `helper`. chibi 0.12 answers the same with the library as a file and
/// without the collections (2026-11-17); Gauche 0.9.15 has no `(srfi
/// 188)`. A scoreboard row of #837's second PR, the second target that
/// holds a relinked scoped keyword (`expansion/splicing-libraries.scm` has
/// the first): it passed before the switch and must after.
#[test]
fn a_splices_private_keywords_are_expanded_from_later_forms() {
    let program = "(define-library (t splice)
  (import (scheme base) (srfi 188))
  (export answer make-answer make-countdown)
  (begin
    (splicing-let-syntax ((helper (syntax-rules () ((_ x) (list 'helped x)))))
      (define-syntax answer (syntax-rules () ((_ x) (helper x))))
      (define-syntax make-answer
        (syntax-rules ()
          ((_ name) (define-syntax name (syntax-rules () ((_ x) (helper x))))))))
    (splicing-letrec-syntax
        ((step (syntax-rules () ((_ 0) 70) ((_ n) (step 0)))))
      (define-syntax make-countdown
        (syntax-rules ()
          ((_ name) (define-syntax name (syntax-rules () ((_) (step 1))))))))))
(import (scheme base) (patina debug) (t splice))
(define-syntax helper (syntax-rules () ((_ x) 'the-programs)))
(make-answer generated)
(make-countdown countdown)
(gc) (gc)
(define first (list (answer 1) (generated 2) (countdown) (helper 3)))
(define (later)
  (let-syntax ((step (syntax-rules () ((_ n) 'local))))
    (list (answer 4) (generated 5) (countdown) (step 6))))
(gc)
(list first (later))";
    let expected =
        "(((helped 1) (helped 2) 70 the-programs) ((helped 4) (helped 5) 70 local))".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A keyword of a splice an expansion wrote carries what that expansion
/// relinked into later forms (#837): `(t spl)`'s `def-spliced` writes a
/// `splicing-let-syntax` whose `helper` names the library's private
/// `secret`, relinked in the form that runs it, and a macro the splice's
/// body defines, which uses `helper`. Expanded in later forms, at top
/// level and in a procedure, `helper`'s expansion reads the library's
/// `secret`, past the program's: a splice's macro carries its relinked
/// identifiers as any generated macro does. chibi 0.12 answers the same
/// (2026-11-20; Gauche 0.9.15 has no `(srfi 188)`). Allocated without
/// them, `helper`'s `secret` was read by its spelling, bound nowhere
/// (#837's mutation stage).
#[test]
fn a_splice_an_expansion_wrote_carries_its_keywords_relinks() {
    let program = "(define-library (t spl)
  (export def-spliced)
  (import (scheme base) (srfi 188))
  (begin
    (define secret 42)
    (define-syntax def-spliced
      (syntax-rules ()
        ((_ name)
         (splicing-let-syntax ((helper (syntax-rules () ((_) secret))))
           (define-syntax name (syntax-rules () ((_) (helper))))))))))
(import (scheme base) (t spl))
(define secret 'program)
(def-spliced get)
(define (h) (get))
(list (get) (h) secret)";
    let expected = "(42 42 program)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// The library `call-f` comes from: an exported `f` its template calls.
const CALL_F: &str = "(define-library (t lib-f)
  (export call-f f)
  (import (scheme base))
  (begin
    (define (f) 'lib-f)
    (define-syntax call-f (syntax-rules () ((_) (f))))))
";

/// A use-site binding of the template reference's spelling never captures
/// it (Larceny triage family 36): inside `(let ((f …)) (call-f))` the
/// expansion's `f` is the library's, at top level and inside a procedure.
#[test]
fn a_template_reference_reads_the_library_inside_a_frame_binding_of_its_spelling() {
    let program = format!(
        "{CALL_F}(import (scheme base) (t lib-f))
(define (h) (let ((f (lambda () 'local))) (call-f)))
(list (let ((f 'local)) (call-f)) (h))"
    );
    let expected = "(lib-f lib-f)".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// An unquoted expression of a template is ordinary code, early-bound like
/// the rest (#445): `h`, compiled before the program defines `f`, still
/// calls the library's. It guards the desugarer's emission of an unquoted
/// expression and the quasiquote lowering's copy of it (`quasiquote_lower`):
/// either dropping what the reference was bound to would bring back #438's
/// capture there. Settling does not walk this form, which introduces no
/// definition; the next test's does.
#[test]
fn an_unquoted_template_reference_stays_linked() {
    let program = "(define-library (t lib-q)
  (export quasi-f f)
  (import (scheme base))
  (begin
    (define (f) 'lib-f)
    (define-syntax quasi-f (syntax-rules () ((_) `(,(f)))))))
(import (scheme base) (t lib-q))
(define (h) (quasi-f))
(define (f) 'mine)
(list (h) (f))";
    let expected = "((lib-f) mine)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// The same, in a form whose expansion also introduces a definition
/// (`tmp`) and binds `f` early, so that settling rebuilds it node by node
/// (`Desugarer::settle_early_bindings`), the quasiquote's unquoted parts
/// through `QuasiTemplate::map_unquoted`: a rebuild there that dropped
/// what the reference was bound to would bring back #438's capture.
#[test]
fn an_unquoted_template_reference_in_a_form_settling_rebuilds_stays_linked() {
    let program = "(define-library (t lib-qd)
  (export quasi-def f)
  (import (scheme base))
  (begin
    (define (f) 'lib-f)
    (define-syntax quasi-def
      (syntax-rules ()
        ((_ name) (begin (define tmp 0) (define (name) `(,(f) ,tmp))))))))
(import (scheme base) (t lib-qd))
(quasi-def h)
(define (f) 'mine)
(list (h) (f))";
    let expected = "((lib-f 0) mine)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A procedure that expanded a library macro keeps the binding it was
/// expanded against when the library is redefined and imported again and
/// two collections run (4b's start decision 12): `h` answers the old `f`,
/// a fresh expansion the new one. Run under the stress lane and in a
/// release `gc-check` build too, where a freed record or cell panics.
#[test]
fn an_early_link_keeps_the_old_library_binding_across_a_redefinition() {
    let library = |answer: &str| {
        format!(
            "(define-library (t redef)
  (export m f)
  (import (scheme base))
  (begin
    (define (f) '{answer})
    (define-syntax m (syntax-rules () ((_ x) (list (f) x))))))
"
        )
    };
    let program = format!(
        "{}(import (scheme base) (patina debug) (t redef))
(define (h) (m 1))
{}(import (t redef))
(gc) (gc)
(list (h) (m 2) (f))",
        library("old-f"),
        library("new-f")
    );
    let expected = "((old-f 1) (new-f 2) new-f)".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

// ─── The same four, for a relinked reference (#837) ─────────────────────────
//
// The tests above are of a template reference to a name both sides import,
// which is bound early. These are their twins for a reference to a name
// private to the library, which is relinked: the identifier is renamed in
// the expansion and means its record in the form's table. Each passed
// before the switch too, through the alias.

/// The library `call-f` and its kin come from here: `f` is private.
const PRIVATE_F: &str = "(define-library (t priv-f)
  (export call-f quasi-f quasi-def)
  (import (scheme base))
  (begin
    (define (f) 'lib-f)
    (define-syntax call-f (syntax-rules () ((_) (f))))
    (define-syntax quasi-f (syntax-rules () ((_) `(,(f)))))
    (define-syntax quasi-def
      (syntax-rules ()
        ((_ name) (begin (define tmp 0) (define (name) `(,(f) ,tmp))))))))
(import (scheme base) (t priv-f))
(define (f) 'mine)
";

/// A use-site binding of the relinked reference's written spelling never
/// captures it: inside `(let ((f …)) (call-f))` the expansion's `f` is the
/// library's, at top level and inside a procedure.
#[test]
fn a_relinked_reference_reads_the_library_inside_a_frame_binding_of_its_spelling() {
    let program = format!(
        "{PRIVATE_F}(define (h) (let ((f (lambda () 'local))) (call-f)))
(list (let ((f 'local)) (call-f)) (h))"
    );
    let expected = "(lib-f lib-f)".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// An unquoted expression of a template is ordinary code, relinked like
/// the rest: the desugarer's emission of an unquoted expression and the
/// quasiquote lowering's copy of it both keep the link.
#[test]
fn an_unquoted_relinked_reference_stays_linked() {
    let program = format!("{PRIVATE_F}(define (h) (quasi-f))\n(list (h) (f))");
    let expected = "((lib-f) mine)".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// The same, in a form whose expansion also introduces a definition
/// (`tmp`), so that settling walks it and rebuilds it node by node: the
/// relinked reference in the unquote, which is no reference to a
/// definition the form introduced, keeps its link through the rebuild.
#[test]
fn an_unquoted_relinked_reference_in_a_form_settling_rebuilds_stays_linked() {
    let program = format!("{PRIVATE_F}(quasi-def h)\n(list (h) (f))");
    let expected = "((lib-f 0) mine)".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A procedure that expanded a library macro over a private procedure
/// keeps the record it was relinked to when the library is redefined and
/// imported again and two collections run: `h` answers the old `f`, a
/// fresh expansion the new one. Under the stress lane and in a release
/// `gc-check` build a freed record or cell panics.
#[test]
fn a_relinked_link_keeps_the_old_library_binding_across_a_redefinition() {
    let library = |answer: &str| {
        format!(
            "(define-library (t redef-priv)
  (export m)
  (import (scheme base))
  (begin
    (define (f) '{answer})
    (define-syntax m (syntax-rules () ((_ x) (list (f) x))))))
"
        )
    };
    let program = format!(
        "{}(import (scheme base) (patina debug) (t redef-priv))
(define (h) (m 1))
{}(import (t redef-priv))
(gc) (gc)
(list (h) (m 2))",
        library("old-f"),
        library("new-f")
    );
    let expected = "((old-f 1) (new-f 2))".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A library with a private `settled`, a getter of it, and macros that
/// expand to a definition of that spelling beside references to it, or below
/// them (`-below`).
const SETTLE: &str = "(define-library (t settle)
  (export beside beside-two two-below get-settled m-produced produced-below)
  (import (scheme base))
  (begin
    (define settled 42)
    (define-syntax get-settled (syntax-rules () ((_) settled)))
    (define-syntax beside
      (syntax-rules ()
        ((_ v) (begin (define settled 'introduced) (define v settled)))))
    (define-syntax beside-two
      (syntax-rules ()
        ((_ v) (begin (define settled 'introduced)
                      (define v (list settled (get-settled) settled))))))
    (define-syntax two-below
      (syntax-rules ()
        ((_ v) (begin (define (v) (list settled (get-settled) settled))
                      (define settled 'introduced)))))
    (define (ev? n) 'lib-ev)
    (define (od? n) 'lib-od)
    (define-syntax m-produced
      (syntax-rules ()
        ((_ x)
         (begin
           (define (ev? n) (if (= n 0) 'even (od? (- n 1))))
           (define (od? n) (if (= n 0) 'odd (ev? (- n 1))))
           (ev? x)))))
    (define-syntax produced-below
      (syntax-rules ()
        ((_ v x)
         (begin
           (define (ev? n) (if (= n 0) 'even (od? (- n 1))))
           (define (od? n) (if (= n 0) 'odd (ev? (- n 1))))
           (define v (ev? x))))))))
(import (scheme base) (t settle))
";

/// A relinked reference beside a definition its own expansion produces
/// into a body means that definition. What a body defines is bound before
/// any reference in it is resolved, so the reference is selected by its
/// scopes and the table is never asked, whether the definition is above it
/// or below. (Until #889 nothing selected it: the table answered, it was
/// emitted as a link to the *library's* binding, and settling took the link
/// back at the form's end.) chibi 0.12 and Gauche 0.9.15 answer each
/// program the same.
///
/// - beside a reference, with the library's own getter after it;
/// - a forward reference between two produced procedures, in a `let` body
///   and in a procedure's;
/// - in a `lambda` body;
/// - two expansions' mentions of one written name in one produced form:
///   `beside-two`'s own `settled`, twice, which are the definition's, and
///   the `settled` its use of `get-settled` expands to, which is given the
///   same spelling by another expansion and is the library's. The scopes
///   that each carries tell them apart.
/// - two mentions of one written name in one expansion, which relinking
///   gives two spellings: a macro `(t settle-two)`'s generator made in the
///   library writes `tmp` as the definition it produces and reads that
///   `tmp` beside the library's own, which the generator was handed:
///   `(lib local)`, as for the same template's `let` (`hygiene_matrix.rs`'s
///   `one_spelling_mentioned_as_two_bindings_is_relinked_as_two`).
#[test]
fn a_relinked_reference_beside_a_definition_its_expansion_produces_into_a_body() {
    for (program, expected) in [
        (
            "(define (f) (beside w) (list w (get-settled)))\n(f)",
            "(introduced 42)",
        ),
        (
            "(define (g) (m-produced 4))\n(list (let () (m-produced 5)) (g))",
            "(odd even)",
        ),
        ("((lambda (k) (m-produced k)) 3)", "odd"),
        (
            "(define (f) (beside-two w) (list w (get-settled)))\n(f)",
            "((introduced 42 introduced) 42)",
        ),
        (
            "(define (f) (two-below w) (list (w) (get-settled)))
(define (g) (produced-below w 4) w)
(list (f) (g))",
            "(((introduced 42 introduced) 42) even)",
        ),
        (
            "(define-library (t settle-two)
  (export m)
  (import (scheme base))
  (begin
    (define tmp 'lib)
    (define-syntax def-m
      (syntax-rules ()
        ((_ name arg)
         (define-syntax name
           (syntax-rules ()
             ((_ v) (begin (define tmp 'local) (define v (list arg tmp)))))))))
    (def-m m tmp)))
(import (t settle-two))
(define (f) (m w) w)
(list (f) (let () (m u) u))",
            "((lib local) (lib local))",
        ),
    ] {
        let program = format!("{SETTLE}{program}");
        assert_eq!(
            on_both_backends(&program),
            [expected.to_string(), expected.to_string()],
            "[VM, tree-walker] {program}"
        );
    }
}

/// The same templates at top level, where a definition is bound when it is
/// reached. A reference below the produced definition is selected by its
/// scopes, as in a body. One *above* it is not: the form's table answers it
/// and it is emitted as a link to the *library's* binding. Settling takes the
/// link back at the form's end, where the form is known to have introduced a
/// definition of that spelling at scopes the reference carries, and gives the
/// node the spelling the definition has.
///
/// It finds each node's emit by its written name and its scopes, and takes
/// back only the produced definition's: in the last program relinking gives
/// one written `tmp` two spellings, and by the written name alone the
/// produced definition's reference met the library's emit first and read
/// `lib` (#837's mutation stage). Gauche 0.9.15 answers each program the same.
#[test]
fn a_relinked_reference_beside_a_definition_its_expansion_produces_at_top_level() {
    for (program, expected) in [
        ("(beside v)\n(list v (get-settled))", "(introduced 42)"),
        (
            "(beside-two v)\n(list v (get-settled))",
            "((introduced 42 introduced) 42)",
        ),
        (
            "(two-below v)\n(list (v) (get-settled))",
            "((introduced 42 introduced) 42)",
        ),
        (
            "(produced-below v 5)\n(produced-below w 4)\n(list v w)",
            "(odd even)",
        ),
        (
            "(define-library (t settle-two-below)
  (export m)
  (import (scheme base))
  (begin
    (define tmp 'lib)
    (define-syntax def-m
      (syntax-rules ()
        ((_ name arg)
         (define-syntax name
           (syntax-rules ()
             ((_ v) (begin (define (v) (list arg tmp)) (define tmp 'local))))))))
    (def-m m tmp)))
(import (t settle-two-below))
(m w)
(w)",
            "(lib local)",
        ),
    ] {
        let program = format!("{SETTLE}{program}");
        assert_eq!(
            on_both_backends(&program),
            [expected.to_string(), expected.to_string()],
            "[VM, tree-walker] {program}"
        );
    }
}

/// A template's reference to its library's private name, and an
/// assignment to it, where its own expansion produces a definition of that
/// name into a body and runs them before the definition: each means the
/// body's definition, not yet run, and the library's binding is untouched.
/// Both backends read and write the body's variable before its definition
/// has run, `#<unspecified>`, as chibi 0.12 answers `#<undef>`; until #1539
/// the tree-walker, whose frame had no such variable yet, raised its
/// undefined-variable error for each. Gauche 0.9.15 answers `(1
/// written-by-body lib-hidden)`. Before #837's switch the tree-walker
/// reached the library's binding by the alias's name: the read answered
/// `lib-hidden`, and the assignment wrote the library's variable, which
/// then read `written-by-body`.
#[test]
fn an_expansions_own_definition_reached_before_it_runs_is_not_the_librarys() {
    let program = "(define-library (t early)
  (export read-before set-before lib-hidden)
  (import (scheme base))
  (begin
    (define hidden 'lib-hidden)
    (define (lib-hidden) hidden)
    (define-syntax read-before
      (syntax-rules ()
        ((_ v) (begin (define (get) hidden) (define x (get)) (define hidden v) x))))
    (define-syntax set-before
      (syntax-rules ()
        ((_ v)
         (begin (define (put!) (set! hidden v)) (define x (put!)) (define hidden v) x))))))
(import (scheme base) (t early))
(define (f) (read-before 1))
(define (g) (set-before 'written-by-body))
(let* ((read (guard (e (#t 'error)) (f)))
       (assigned (guard (e (#t 'error)) (g)))
       (library (lib-hidden)))
  (list read assigned library))";
    assert_eq!(
        on_both_backends(program),
        [
            "(#<unspecified> #<unspecified> lib-hidden)".to_string(),
            "(#<unspecified> #<unspecified> lib-hidden)".to_string()
        ],
        "[VM, tree-walker]"
    );
}

/// A library definer whose template defines its library's private name,
/// run twice where a definition is an expression (a `when` at top level),
/// keeps two bindings, and the spelling relinking gave the name is no name
/// to the program. Gauche 0.9.15 answers as asserted; chibi 0.12 refuses a
/// definition in an expression context. Before #837's switch the VM
/// answered `(a b lib-hidden)` too: each run defined the alias it was
/// given by name, and the alias was minted again after each definition.
/// The switch gives both runs one spelling, which the VM bound by name in
/// that position until #884 bound such a definition at its scopes: the
/// switch's commits alone answered `(b b lib-hidden)` on the VM, where the
/// spelling read `b`.
#[test]
fn a_definer_run_twice_in_an_expression_keeps_two_bindings() {
    fn check<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>, backend: &str)
    where
        B::Error: std::fmt::Display,
    {
        let answer = interp
            .eval_program(
                "(define-library (t pair)
  (export def-pair lib-hidden keep-hidden)
  (import (scheme base))
  (begin
    (define hidden 'lib-hidden)
    (define (lib-hidden) hidden)
    (define-syntax keep-hidden
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) hidden))))))
    (define-syntax def-pair
      (syntax-rules () ((_ getter v) (begin (define hidden v) (define (getter) hidden)))))))
(import (scheme base) (t pair))
(when #t (def-pair get-a 'a))
(when #t (def-pair get-b 'b))
(list (get-a) (get-b) (lib-hidden))",
            )
            .expect("the definer, twice");
        assert_eq!(
            interp.display_tagged(answer),
            "(a b lib-hidden)",
            "{backend}"
        );
        let spelling = spelling_given(&interp, "keep-hidden", "hidden");
        assert!(
            answer_or_error(&interp, &spelling).is_err(),
            "{backend}: {spelling} is a name"
        );
    }
    check(common::vm_interpreter(), "VM");
    check(common::tree_walker_interpreter(), "tree-walker");
}

/// A library whose macro expands to a body headed by a private definer,
/// a keyword the program cannot name and has a procedure of its own
/// spelled like.
const PRIVATE_DEFINER: &str = "(define-library (t private-definer)
  (export with-private get-shown keep-definer)
  (import (scheme base))
  (begin
    (define shown 'lib-shown)
    (define-syntax get-shown (syntax-rules () ((_) shown)))
    (define-syntax keep-definer
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_ x) (def-private x 0)))))))
    (define-syntax def-private
      (syntax-rules () ((_ name value) (define name value))))
    (define-syntax with-private
      (syntax-rules ()
        ((_ name value body)
         (let () (def-private name value) body))))))
(import (scheme base) (t private-definer))
(define (shown) 'the-programs)
(define (def-private . args) 'the-programs)
";

/// A body is read for what it defines before an expression of it is
/// desugared, and its macro uses are expanded for that. Here the body is one
/// a library macro's expansion wrote, and its first form is headed by a
/// keyword private to the library, which that expansion relinked. The form's
/// table has it, so it is expanded, and the body's reference
/// to the defined name is bound to the definition. At top level and in a
/// procedure.
/// Where the defined name is a keyword at the use site (`when`, `unless`),
/// the body's variable is what the body's reference reads: without the
/// private definer's expansion the reference was refused as syntax used as a
/// value (#837's mutation stage). chibi 0.12 and Gauche 0.9.15 answer the same
/// (2026-11-20).
#[test]
fn a_body_reads_the_enclosing_expansions_relinked_keywords() {
    let program = format!(
        "{PRIVATE_DEFINER}(list (with-private x 1 (list x (get-shown)))
      ((lambda () (with-private y 2 (+ y 1))))
      (def-private 1 2)
      (with-private when 4 (list when))
      ((lambda () (with-private unless 5 (list unless)))))"
    );
    let expected = "((1 lib-shown) 3 the-programs (4) (5))".to_string();
    assert_eq!(
        on_both_backends(&program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A body is read with what a generated macro carries put back (#837):
/// `my-def`, which `(t carried-definer)`'s `def-with` made a form earlier,
/// carries the library's private definer, relinked there, and a
/// procedure's body and a `let` body use `my-def` to define `when` and
/// `unless`, keywords at the use site, and read them. The macro's carried
/// relinks are put back before it is expanded, so the definitions are found,
/// and the reads are the body's
/// variables. chibi 0.12 and Gauche 0.9.15 answer the same (2026-11-20).
/// Without the put-back the private definer was no macro there, the names
/// were not the body's, and each read was refused as
/// syntax used as a value (#837's mutation stage).
#[test]
fn a_body_puts_back_a_generated_macros_carried_keywords() {
    let program = "(define-library (t carried-definer)
  (export def-with)
  (import (scheme base))
  (begin
    (define-syntax def-private (syntax-rules () ((_ name value) (define name value))))
    (define-syntax def-with
      (syntax-rules ()
        ((_ m) (define-syntax m (syntax-rules () ((_ name value) (def-private name value)))))))))
(import (scheme base) (t carried-definer))
(define (def-private . args) 'the-programs)
(def-with my-def)
(define (f) (my-def when 1) (list when))
(list (f) (let () (my-def unless 2) (list unless)) (def-private 0))";
    let expected = "((1) (2) the-programs)".to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// What the expansions in a body relink goes in the table of its form and is
/// dropped with it: afterwards the
/// spelling the private definer was given is no name of the program's, and
/// the program's names and records are what they were. Until the switch
/// relinking installed its aliases in the program's namespace, which
/// kept them.
#[test]
fn a_body_leaves_no_relinked_name_behind() {
    fn check<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>, backend: &str)
    where
        B::Error: std::fmt::Display,
    {
        interp.eval_program(PRIVATE_DEFINER).expect("the library");
        let before = names_and_records(&interp);
        let answer = answer_or_error(
            &interp,
            "(list (with-private x 1 x) ((lambda () (with-private y 2 (+ y 1)))))",
        )
        .expect("the bodies");
        assert_eq!(answer, "(1 3)", "{backend}");
        assert_eq!(names_and_records(&interp), before, "{backend}");
        let spelling = spelling_given(&interp, "keep-definer", "def-private");
        // The new expander leaves the name as it is, which is the program's.
        assert_eq!(
            is_a_name(&interp, &spelling),
            spelling == "def-private",
            "{backend}: {spelling}"
        );
    }
    check(common::vm_interpreter(), "VM");
    check(common::tree_walker_interpreter(), "tree-walker");
}

// ─── The switch: an early-bound reference links, and mints nothing (#837) ───
//
// Until 4b.10 an early-bound template reference was renamed to an alias,
// `f.N`, a second record over the import's cell in a slot of the use
// site's namespace: a name a program could read, and define over to change
// code compiled before it. It links the binding's record now and leaves no
// name behind (#837's question 3), as chibi 0.12 and Gauche 0.9.15 leave
// none. Each test below failed before the switch.

/// `CALL_F` imported, then a procedure and a bare form that expand
/// `call-f`, each binding its `f` early.
fn expand_call_f<B: patina_runtime::Backend>(interp: &patina_interpreter::Interpreter<B>) {
    interp
        .eval_program(&format!(
            "{CALL_F}(import (scheme base) (t lib-f))\n(define (h) (call-f))\n(call-f)\n(h)"
        ))
        .expect("the library, the import and the expansions");
}

/// Every `f.k`, `k` below 100,000, that the use site's namespace answers by
/// name or holds a slot for.
fn spellings_of_f<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
) -> Vec<String> {
    let env = common::global_env(interp);
    let heap = interp.backend().heap();
    (0..100_000)
        .map(|k| format!("f.{k}"))
        .filter(|spelling| env.get(heap, spelling).is_some() || env.local_slot(spelling).is_some())
        .collect()
}

/// After the expansions, no `f.k` is a name of the program's namespace: no
/// slot, and nothing `get` answers. The spelling's number comes from one
/// counter every alias in the process shares, so the scan is wide rather
/// than a guess at it. Before the switch the alias was there, on both
/// backends.
#[test]
fn an_early_bound_reference_mints_no_spelling() {
    let vm = common::vm_interpreter();
    expand_call_f(&vm);
    let tree_walker = common::tree_walker_interpreter();
    expand_call_f(&tree_walker);
    assert_eq!(
        [spellings_of_f(&vm), spellings_of_f(&tree_walker)],
        [Vec::<String>::new(), Vec::new()],
        "[VM, tree-walker]"
    );
}

/// What the program's namespace lists and counts: its names three ways, its
/// placeholders, and the binding records the live namespaces hold.
type NamesAndRecords = (
    Vec<String>,
    Vec<(String, patina_core::TaggedValue)>,
    Vec<String>,
    Vec<String>,
    usize,
);

fn names_and_records<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
) -> NamesAndRecords {
    let env = common::global_env(interp);
    let heap = interp.backend().heap();
    (
        env.local_names(heap),
        env.bindings(heap),
        env.get_all_names(heap),
        env.weak_entry_names_for_tests(),
        heap.borrow().binding_records(),
    )
}

/// An early-bound expansion leaves the program's names as they were: the
/// namespace's `local_names`, `bindings` and `get_all_names`, its
/// placeholders, and the count of binding records, before and after a form
/// that expands `call-f` and defines nothing. The enumerations hid the alias
/// before the switch (`visible_slots`' filter, deleted with it), so what
/// failed there is the count: the alias was a record more, in a slot.
fn an_expansion_leaves<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> (NamesAndRecords, NamesAndRecords) {
    interp
        .eval_program(&format!("{CALL_F}(import (scheme base) (t lib-f))"))
        .expect("the library and the import");
    let before = names_and_records(&interp);
    interp
        .eval_program("(call-f) (list (call-f))")
        .expect("the expansions");
    (before, names_and_records(&interp))
}

#[test]
fn an_early_bound_expansion_leaves_the_programs_names_alone() {
    let (vm_before, vm_after) = an_expansion_leaves(common::vm_interpreter());
    let (tw_before, tw_after) = an_expansion_leaves(common::tree_walker_interpreter());
    assert_eq!(
        [vm_after, tw_after],
        [vm_before, tw_before],
        "[VM, tree-walker]"
    );
}

/// A program's definition of a spelling an alias once had leaves code
/// compiled before it alone (§9.1): `h`, compiled before, still calls the
/// library's `f`. The definitions cover each spelling the namespace answers
/// (before the switch, the alias `h` was compiled against) and `f.0` to
/// `f.9`; before the switch the definition re-pointed the alias's record
/// under `h`, and `h` answered `mine`, where chibi 0.12 and Gauche 0.9.15
/// answer `lib-f`. The suite file's last two rows
/// (`expansion/template-references.scm`) are the same in Scheme.
fn defining_a_minted_spelling<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> String {
    expand_call_f(&interp);
    let spellings: Vec<String> = spellings_of_f(&interp)
        .into_iter()
        .chain((0..10).map(|k| format!("f.{k}")))
        .collect();
    for spelling in &spellings {
        interp
            .eval_program(&format!("(define ({spelling}) 'mine)"))
            .expect("a definition");
    }
    let answer = interp.eval_str("(h)").expect("calls h");
    interp.display_tagged(&answer)
}

#[test]
fn a_minted_spelling_defined_by_the_program_leaves_earlier_code_alone() {
    assert_eq!(
        [
            defining_a_minted_spelling(common::vm_interpreter()),
            defining_a_minted_spelling(common::tree_walker_interpreter()),
        ],
        ["lib-f", "lib-f"],
        "[VM, tree-walker]"
    );
}

// ─── A relinked keyword leaves nothing behind (#837, question 4 (a)) ────────
//
// A library macro whose template names a private macro (`priv`) relinks it:
// the identifier travels with its target's record in the form's table, and
// in a generated macro's relinks. Until #837's second PR the expansion left
// an alias in the program, `priv.N`, over the private keyword's record,
// which kept the keyword's macro and so the library's namespace for good.
// Nothing is installed now, and each test below failed before the switch.

/// A library whose exported `m` expands to its private macro `priv`, and
/// whose `keep-priv` makes a macro that keeps the identifier `priv`
/// ([`spelling_given`]).
const KEYWORD_LIB: &str = "(define-library (t kw)
  (export m keep-priv)
  (import (scheme base))
  (begin
    (define-syntax priv (syntax-rules () ((_ x) (+ x 1))))
    (define-syntax keep-priv
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_ x) (priv x)))))))
    (define-syntax m (syntax-rules () ((_ x) (priv x))))))
";

/// Whether `spelling` is a name of the program's namespace: something
/// `get` answers, or a slot.
fn is_a_name<B: patina_runtime::Backend>(
    interp: &patina_interpreter::Interpreter<B>,
    spelling: &str,
) -> bool {
    let env = common::global_env(interp);
    env.get(interp.backend().heap(), spelling).is_some() || env.local_slot(spelling).is_some()
}

/// `(m 1)`'s answer, whether the spelling its `priv` was given is a name of
/// the program's afterwards, and the program's names and records before the
/// expansion and after it.
fn a_relinked_keyword_after_an_expansion<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
) -> (String, bool, NamesAndRecords, NamesAndRecords) {
    interp
        .eval_program(&format!("{KEYWORD_LIB}(import (scheme base) (t kw))"))
        .expect("the library and the import");
    let before = names_and_records(&interp);
    let answer = interp.eval_program("(m 1)").expect("the expansion");
    let answer = interp.display_tagged(&answer);
    let after = names_and_records(&interp);
    let spelling = spelling_given(&interp, "keep-priv", "priv");
    (answer, is_a_name(&interp, &spelling), before, after)
}

/// An expansion of `m` leaves no alias for `priv` in the program: the
/// spelling the expansion gave it is nothing `get` answers and no slot, and
/// the namespace's names, its placeholders and the count of binding records
/// are what they were before the expansion. Before the switch the spelling
/// was an alias, which `get` answered with the private macro.
#[test]
fn a_relinked_keyword_leaves_no_alias() {
    for (backend, (answer, named, before, after)) in [
        (
            "VM",
            a_relinked_keyword_after_an_expansion(common::vm_interpreter()),
        ),
        (
            "tree-walker",
            a_relinked_keyword_after_an_expansion(common::tree_walker_interpreter()),
        ),
    ] {
        assert_eq!(answer, "2", "{backend}");
        assert!(!named, "{backend}: the relinked spelling is a name");
        assert_eq!(after, before, "{backend}: the program's names and records");
    }
}

/// Whether the library namespace `m` was defined in is alive after the
/// library `lib` (`(t kw)`) is redefined and imported again and two
/// collections run, with `(m 1)` expanded before the redefinition or not,
/// and whether the spelling that expansion gave `priv` is a name of the
/// program's then. `setup` is what the first program defines before `lib`,
/// and is not redefined. The heap counts its namespaces: there is one more
/// afterwards if the old one is alive.
///
/// The expansion, the redefinition and the reading are separate top-level
/// forms: a form's pool roots the records it pooled, a relinked keyword's
/// among them, until the form is loaded (the VM) or has run (the
/// tree-walker), so a reading inside the expanding form would say nothing
/// of what is kept afterwards.
fn the_old_library_namespace_after_a_redefinition<B: patina_runtime::Backend>(
    interp: patina_interpreter::Interpreter<B>,
    setup: &str,
    lib: &str,
    expand: bool,
) -> (bool, bool) {
    interp
        .eval_program(&format!(
            "{setup}{lib}(import (scheme base) (patina debug) (t kw))\n{}",
            if expand { "(m 1)" } else { "" }
        ))
        .expect("the library and the import");
    let spelling = expand.then(|| spelling_given(&interp, "keep-priv", "priv"));
    interp.eval_program("(gc) (gc)").expect("the collections");
    let namespaces = || interp.backend().heap().borrow().namespaces();
    let before = namespaces();
    interp
        .eval_program(&format!("{lib}(import (t kw))\n(gc) (gc)"))
        .expect("the redefinition, the import and the collections");
    let named = spelling.is_some_and(|spelling| is_a_name(&interp, &spelling));
    (namespaces() != before, named)
}

/// A replaced library's namespace whose own keyword an expansion relinked
/// is released (#837's question 4 (a), #614's keyword variant, R-B): the
/// keyword's record was in the expanding form's pool only, the emitted code
/// names nothing of it, and nothing is left in the program under the
/// spelling. With the expansion or without, the namespace goes. Until the
/// switch the program's alias kept the record, its cell, the private macro
/// and the macro's `definition_env`, the old namespace, for good.
#[test]
fn a_relinked_keyword_keeps_no_definition_namespace() {
    let released = (false, false);
    assert_eq!(
        [
            the_old_library_namespace_after_a_redefinition(
                common::vm_interpreter(),
                "",
                KEYWORD_LIB,
                true
            ),
            the_old_library_namespace_after_a_redefinition(
                common::tree_walker_interpreter(),
                "",
                KEYWORD_LIB,
                true
            ),
            the_old_library_namespace_after_a_redefinition(
                common::vm_interpreter(),
                "",
                KEYWORD_LIB,
                false
            ),
            the_old_library_namespace_after_a_redefinition(
                common::tree_walker_interpreter(),
                "",
                KEYWORD_LIB,
                false
            ),
        ],
        [released; 4],
        "[VM and tree-walker with the expansion, VM and tree-walker without]"
    );
}

/// A library like [`KEYWORD_LIB`] whose `priv` is imported from another
/// library, [`PRIV_LIB`], which is defined once.
const IMPORTED_KEYWORD_LIB: &str = "(define-library (t kw)
  (export m keep-priv)
  (import (scheme base) (t kw-priv))
  (begin
    (define-syntax keep-priv
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_ x) (priv x)))))))
    (define-syntax m (syntax-rules () ((_ x) (priv x))))))
";

/// The library [`IMPORTED_KEYWORD_LIB`] imports `priv` from.
const PRIV_LIB: &str = "(define-library (t kw-priv)
  (export priv)
  (import (scheme base))
  (begin
    (define-syntax priv (syntax-rules () ((_ x) (+ x 1))))))
";

/// A replaced library whose relinked keyword it imports is released too,
/// and nothing stays in the program for it. The expansion's table entry
/// was `(t kw)`'s record for `priv`, an import record over `(t kw-priv)`'s
/// cell, whose macro's definition environment is `(t kw-priv)`; nothing it
/// reached led back to the old `(t kw)`, and nothing holds it now. Until
/// the switch the old `(t kw)` went and the alias stayed, with a symbol, a
/// pair and two table entries for each redefinition (#614's `relinkki`).
#[test]
fn a_relinked_imported_keyword_leaves_nothing_of_the_replaced_library() {
    let released = (false, false);
    assert_eq!(
        [
            the_old_library_namespace_after_a_redefinition(
                common::vm_interpreter(),
                PRIV_LIB,
                IMPORTED_KEYWORD_LIB,
                true
            ),
            the_old_library_namespace_after_a_redefinition(
                common::tree_walker_interpreter(),
                PRIV_LIB,
                IMPORTED_KEYWORD_LIB,
                true
            ),
        ],
        [released; 2],
        "[VM, tree-walker]"
    );
}

/// A private name of a library is a plain symbol where one of its templates
/// uses it as data (#887): the shapes the suite file leaves out
/// (`expansion/relinked-names.scm`, "A template's name used as data"), since
/// chibi 0.12 and Gauche 0.9.15 differ on them. Until #887 each had the
/// spelling relinking gave the name: in the answer, or in a requirement or
/// an import set, which then named nothing. The references, measured
/// 2026-12-25 with chibi's libraries as files:
///
/// - A vector literal: chibi answers the names, Gauche leaves its identifier
///   objects in the vector.
/// - The name of a definition a definer introduced in a second library,
///   which is relinked twice: where that library runs the definer, and where
///   the program uses a macro the definer made there. chibi answers the
///   name, Gauche an uninterned symbol of its own.
/// - A compound `cond-expand` requirement: Gauche answers as asserted, but
///   for `(library …)`; chibi refuses a compound requirement of any
///   template's.
/// - A library's own `and`, `or`, `not`, `library` and `else` in one, where
///   the grammar has names and no references: Gauche answers as asserted for
///   the first three, chibi for `else`.
/// - An import set. The program hands in the `import`: a library's macro that
///   writes it itself names something its library does not bind (#1598), here
///   as in both references. Gauche answers as asserted; chibi does not take
///   the declaration from a template.
#[test]
fn a_templates_name_is_data_past_what_the_references_agree_on() {
    let program = "(define-library (t data)
  (export literal def-counter requirements def-requirement)
  (import (scheme base))
  (begin
    (define secret 1)
    (define count 100)
    (define full-unicode 2)
    (define r7rs 3)
    (define nonesuch 4)
    (define scheme 5)
    (define base 6)
    (define-syntax quote-it (syntax-rules () ((_ x) 'x)))
    (define-syntax literal (syntax-rules () ((_) #(secret (secret) b))))
    (define-syntax def-counter
      (syntax-rules ()
        ((_ next! name sort)
         (begin
           (define count 0)
           (define-syntax next!
             (syntax-rules () ((_) (begin (set! count (+ count 1)) count))))
           (define-syntax name (syntax-rules () ((_) (quote-it count))))
           (define-syntax sort
             (syntax-rules () ((_ v) (case v ((count) 'hit) (else 'miss)))))))))
    (define-syntax requirements
      (syntax-rules ()
        ((_)
         (list (cond-expand ((and full-unicode r7rs) 'and) (else 'no))
               (cond-expand ((or nonesuch r7rs) 'or) (else 'no))
               (cond-expand ((not full-unicode) 'no) (else 'not))
               (cond-expand ((library (scheme base)) 'library) (else 'no))))))
    (define-syntax def-requirement
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules ()
             ((_)
              (cond-expand
                ((and r7rs (not nonesuch) (library (scheme base))) #(secret))
                (else 'no))))))))))
(define-library (t datacount)
  (export next! name sort)
  (import (scheme base) (t data))
  (begin (def-counter next! name sort)))
(define-library (t dataops)
  (export operators)
  (import (except (scheme base) and or not else))
  (begin
    (define and 1)
    (define or 2)
    (define not 3)
    (define library 4)
    (define else 5)
    (define-syntax operators
      (syntax-rules ()
        ((_)
         (list (cond-expand ((and r7rs full-unicode) 'and) (r7rs 'no))
               (cond-expand ((or nonesuch r7rs) 'or) (r7rs 'no))
               (cond-expand ((not nonesuch) 'not) (r7rs 'no))
               (cond-expand ((library (scheme base)) 'library) (r7rs 'no))
               (cond-expand (nonesuch 'no) (else 'else))))))))
(define-library (t dataimport)
  (export import-it)
  (import (scheme base))
  (begin
    (define only 1)
    (define scheme 2)
    (define char 3)
    (define char-upcase 4)
    (define char-downcase 5)
    (define prefix 6)
    (define rename 7)
    (define down 8)
    (define-syntax import-it
      (syntax-rules ()
        ((_ import)
         (import (only (scheme char) char-upcase)
                 (rename (prefix (only (scheme char) char-downcase) a-)
                         (a-char-downcase down))))))))
(import (scheme base) (t data) (t datacount) (t dataops) (t dataimport))
(import-it import)
(def-requirement made)
(next!)
(list (literal) (next!) (name) (sort 'count) (requirements) (made) (operators)
      (char->integer (char-upcase #\\a)) (char->integer (down #\\A)))";
    let expected = "(#(secret (secret) b) 2 count hit (and or not library) #(secret) \
                    (and or not library else) 65 97)"
        .to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// Two fields of a record type can be different identifiers of one spelling,
/// a library's and the program's, and each is a field of its own (#887).
/// `define-record-type` found a field by its name's symbol, and here the
/// symbols differed by the spelling relinking gave a name the library binds.
/// Now that such a name is data as it was written, a field is found by its
/// identifier (`%identifier-position`), and by less only where no field is
/// that identifier (the two tests after this one).
///
/// chibi 0.12 answers as asserted, measured 2026-12-25 with the libraries as
/// files, but for how a record prints, which is each implementation's own.
/// Gauche 0.9.15 finds a field by its symbol, and an accessor of a repeated
/// name answers `#<undef>`.
///
/// - `node`: a hidden field of a name the library binds, `name`, and the
///   program's field `name`, which the constructor names in another order.
/// - `file`: a hidden field that the constructor does not name.
/// - `point`: two libraries add a field `id` each, and each binds the name.
/// - `made`: a hidden field, through a macro the library's macro generates.
/// - `triple`: three fields, each a temporary of one step of expansion, whose
///   name no library binds. Patina answered `(3 3 3)` before #887.
/// - A record type whose name the library binds prints by the name as written.
#[test]
fn a_records_fields_are_told_apart_by_identifier_not_by_name() {
    let program = "(define-library (t counted)
  (export define-counted)
  (import (scheme base))
  (begin
    (define id 0)
    (define-syntax define-counted
      (syntax-rules ()
        ((_ type (make arg ...) pred count-ref field ...)
         (define-record-type type (make id arg ...) pred (id count-ref) field ...))))))
(define-library (t records)
  (export define-node define-cached define-named def-definer define-triple new-point)
  (import (scheme base) (t counted))
  (begin
    (define (name x) x)
    (define cache 'the-librarys)
    (define id 'the-librarys)
    (define point 'the-librarys)
    (define-syntax define-node
      (syntax-rules ()
        ((_ type make pred label (field get) ...)
         (define-record-type type (make field ... name) pred (name label) (field get) ...))))
    (define-syntax define-cached
      (syntax-rules ()
        ((_ type make pred slot-ref slot-set! field ...)
         (define-record-type type make pred (cache slot-ref slot-set!) field ...))))
    (define-syntax define-named
      (syntax-rules ()
        ((_ type (make arg ...) pred count-ref name-ref field ...)
         (define-counted type (make id arg ...) pred count-ref (id name-ref) field ...))))
    (define-syntax def-definer
      (syntax-rules ()
        ((_ definer)
         (define-syntax definer
           (syntax-rules ()
             ((_ type make label (field get))
              (define-record-type type (make name field) pred (name label) (field get))))))))
    (define-syntax define-triple
      (syntax-rules ()
        ((_ type make pred ref ...) (triple-fields type make pred (ref ...) ()))))
    (define-syntax triple-fields
      (syntax-rules ()
        ((_ type make pred () ((field ref) ...))
         (define-record-type type (make field ...) pred (field ref) ...))
        ((_ type make pred (ref . refs) (done ...))
         (triple-fields type make pred refs (done ... (field ref))))))
    (define-syntax new-point
      (syntax-rules ()
        ((_) (let () (define-record-type point (make) point?) (make)))))))
(import (scheme base) (scheme write) (t records))
(define-node node make-node node? node-label (name node-name) (age node-age))
(define-cached file (make-file name cache) file? file-slot set-file-slot!
  (name file-name) (cache file-cache))
(define-named point (make-point x) point? point-count point-name (x point-x))
(def-definer define-made)
(define-made made make-made made-label (name made-name))
(define-triple triple make-triple triple? one two three)
(define (written x)
  (let ((port (open-output-string))) (write x port) (get-output-string port)))
(let ((n (make-node 'mine 36 'hidden)) (f (make-file 'a 'mine)) (p (make-point 1 2 3))
      (m (make-made 'hidden 'mine)) (t (make-triple 1 2 3)))
  (set-file-slot! f 'hidden)
  (list (list (node-label n) (node-name n) (node-age n))
        (list (file-name f) (file-cache f) (file-slot f))
        (list (point-count p) (point-name p) (point-x p))
        (list (made-label m) (made-name m))
        (list (one t) (two t) (three t))
        (written (new-point))))";
    let expected = "((hidden mine 36) (a mine hidden) (1 2 3) (hidden mine) (1 2 3) \
                    \"#<record point>\")"
        .to_string();
    assert_eq!(
        on_both_backends(program),
        [expected.clone(), expected],
        "[VM, tree-walker]"
    );
}

/// A constructor can name a field by another identifier of the field's name:
/// the constructor's field is the template's and the field the program's, or
/// the reverse. No field is that identifier or has its spelling, so the field
/// is found by its written name (`%identifier-position`), as Gauche 0.9.15
/// finds it, whether or not the library binds the name. Until #887 Patina
/// answered so only where the library does not: where it does, the record's
/// constructor was refused when it ran ("index 0 names no field of record
/// type crate"). chibi 0.12 refuses all four definitions ("unknown record
/// field in constructor"). Measured 2026-12-26.
#[test]
fn a_constructors_field_is_found_by_name_where_no_field_is_that_identifier() {
    for definition in ["", "(define label 'the-librarys)"] {
        let program = format!(
            "(define-library (t boxes)
  (export define-boxed define-labelled)
  (import (scheme base))
  (begin
    {definition}
    (define-syntax define-boxed
      (syntax-rules ()
        ((_ type make pred field ...)
         (define-record-type type (make label) pred field ...))))
    (define-syntax define-labelled
      (syntax-rules ()
        ((_ type (make arg ...) pred get)
         (define-record-type type (make arg ...) pred (label get)))))))
(import (scheme base) (t boxes))
(define-boxed crate make-crate crate? (weight crate-weight) (label crate-label))
(define-labelled tin (make-tin label) tin? tin-label)
(list (crate-label (make-crate 'fragile)) (tin-label (make-tin 'light)))"
        );
        assert_eq!(
            on_both_backends(&program),
            ["(fragile light)", "(fragile light)"],
            "[VM, tree-walker], the library's definition: `{definition}`"
        );
    }
}

/// Where two fields have the name of a constructor's field, it is the one
/// most like it: of its scopes, or else of its spelling, or else one that is
/// no other field of the constructor and is not from outside the macro that
/// names it (`%identifier-position`). In each program one field `tag` is the
/// library's and one the program's, and the one that is not meant stands
/// first.
///
/// - `stepped`: the library writes the constructor's `tag` in one macro and
///   the field's in the next. If it binds `tag`, relinking gives both one
///   spelling. If not, the program's field has that spelling too.
/// - `passed`: the program does so, and the library adds a field in front.
///   Where the library does not bind `tag`, all four mentions have one
///   spelling, and the library's field is its own mention in the constructor.
/// - `quoted`: a helper of the library's takes the field's `tag` out of a
///   quote. The two mentions are one identifier. They had two spellings while
///   relinking left a name inside a quote alone.
/// - `made`: as `stepped`, but another macro of the library makes the second
///   one, so that relinking gives the two mentions two spellings.
///
/// Where the library binds `tag`, `stepped` and `passed` answered as asserted
/// before #887 too, and the constructors of `quoted` and `made` were refused
/// when they ran. Where it does not, both accessors read one field. No reference arbitrates but for `quoted`, which chibi 0.12
/// answers as asserted: it refuses the others ("unknown record field in
/// constructor"), and Gauche 0.9.15 finds a field by its symbol. Measured
/// 2026-12-26.
#[test]
fn a_constructors_field_is_the_one_most_like_it_where_two_have_its_name() {
    for definition in ["", "(define tag 'the-librarys)"] {
        let program = format!(
            "(define-library (t tagged)
  (export define-stepped define-fronted define-quoted define-made add-made)
  (import (scheme base))
  (begin
    {definition}
    (define-syntax define-stepped
      (syntax-rules ()
        ((_ type (make arg ...) pred own field ...)
         (add-last type (make tag arg ...) pred own field ...))))
    (define-syntax add-last
      (syntax-rules ()
        ((_ type maker pred own field ...)
         (define-record-type type maker pred field ... (tag own)))))
    (define-syntax define-fronted
      (syntax-rules ()
        ((_ type (make arg ...) pred own field ...)
         (define-record-type type (make tag arg ...) pred (tag own) field ...))))
    (define-syntax define-quoted
      (syntax-rules ()
        ((_ type (make arg ...) pred own field ...)
         (add-opened 'tag type (make tag arg ...) pred own field ...))))
    (define-syntax add-opened
      (syntax-rules ()
        ((_ (quo name) type maker pred own field ...)
         (define-record-type type maker pred field ... (name own)))))
    (define-syntax make-adder
      (syntax-rules ()
        ((_ adder)
         (define-syntax adder
           (syntax-rules ()
             ((_ type maker pred own field)
              (define-record-type type maker pred field (tag own))))))))
    (make-adder add-made)
    (define-syntax define-made
      (syntax-rules ()
        ((_ type (make arg) pred own field)
         (add-made type (make tag arg) pred own field))))))
(import (scheme base) (t tagged))
(define-syntax define-passed
  (syntax-rules ()
    ((_ type make pred own mine) (pass-field type (make tag) pred own mine))))
(define-syntax pass-field
  (syntax-rules ()
    ((_ type maker pred own mine) (define-fronted type maker pred own (tag mine)))))
(define-stepped stepped (make-stepped tag) stepped? stepped-own (tag stepped-mine))
(define-passed passed make-passed passed? passed-own passed-mine)
(define-quoted quoted (make-quoted tag) quoted? quoted-own (tag quoted-mine))
(define-made made (make-made tag) made? made-own (tag made-mine))
(let ((s (make-stepped 'own 'mine)) (p (make-passed 'own 'mine))
      (q (make-quoted 'own 'mine)) (m (make-made 'own 'mine)))
  (list (list (stepped-own s) (stepped-mine s))
        (list (passed-own p) (passed-mine p))
        (list (quoted-own q) (quoted-mine q))
        (list (made-own m) (made-mine m))))"
        );
        let expected = "((own mine) (own mine) (own mine) (own mine))".to_string();
        assert_eq!(
            on_both_backends(&program),
            [expected.clone(), expected],
            "[VM, tree-walker], the library's definition: `{definition}`"
        );
    }
}

/// `syntax-error` prints the name its template wrote (#887), as Gauche 0.9.15
/// does, where the message had the spelling relinking gave it.
#[test]
fn a_syntax_error_prints_a_templates_name_as_written() {
    let program = "(define-library (t refusing)
  (export refuse)
  (import (scheme base))
  (begin
    (define secret 1)
    (define-syntax refuse
      (syntax-rules () ((_ x) (syntax-error \"bad use of\" secret (secret x)))))))
(import (t refusing))
(refuse 7)";
    for (backend, answer) in [
        ("VM", common::try_eval_program_vm(program)),
        ("tree-walker", common::try_eval_program_tree_walker(program)),
    ] {
        let message = answer.expect_err("a syntax error");
        assert!(
            message.contains("syntax-error: bad use of secret (secret 7)"),
            "{backend}: {message}"
        );
    }
}

/// A library defined again and again, whose macro quotes its private name,
/// leaves no symbol behind for each definition (#887). Each definition has
/// an environment of its own, whose id is in the spelling relinking gives
/// the name, so until then each quote made a symbol. Nothing is collected
/// here: the intern table is weak (5c.6, #1055) and let the symbols go at a
/// collection, but one was made each time.
#[test]
fn a_private_name_quoted_by_a_library_defined_again_makes_no_symbol() {
    let prelude = "(import (scheme base) (patina debug))\n";
    let form = "(define-library (t again)
  (export show)
  (import (scheme base))
  (begin
    (define secret 1)
    (define-syntax quote-it (syntax-rules () ((_ x) 'x)))
    (define-syntax show (syntax-rules () ((_) (quote-it secret))))))
(import (t again))
(show)";
    assert_eq!(
        symbols_after(prelude, form, 10),
        symbols_after(prelude, form, 40),
        "[VM, tree-walker] after 10 and 40 definitions"
    );
}

/// `%identifier-marks` (#1434): a datum whose identifiers from templates are
/// numbers, one for each identifier, behind the pairs that say which of them
/// have one binding where the form stands. `(patina typed)` tells two
/// variables of one name apart by it.
///
/// - `x` of the template and `x` of the use are two identifiers, and outside
///   of the form both are unbound; its inner `let` does not count.
/// - `h` of both is the program's variable, unless a `let` around the use
///   gives the use one of its own.
/// - `u` hands its `x` to `v`, which adds one and gets the program's.
/// - `m` is of a library that binds `hidden`, and that is relinked (#837).
#[test]
fn identifier_marks_tell_two_variables_of_one_name_apart() {
    let program = "(define-library (t marks)
  (export m)
  (import (scheme base) (only (patina internal syntax) %identifier-marks))
  (begin
    (define hidden 1)
    (define-syntax m (syntax-rules () ((_ e) (%identifier-marks (hidden car hidden e)))))))
(import (scheme base) (t marks) (only (patina internal syntax) %identifier-marks))
(define h 1)
(define hidden 2)
(define-syntax t (syntax-rules () ((_ e) (%identifier-marks (x (let ((x h)) e) \"s\" . h)))))
(define-syntax u (syntax-rules () ((_ e) (v x e))))
(define-syntax v (syntax-rules () ((_ a b) (%identifier-marks (a x b)))))
(list (cdr (t (x h)))
      (assv (cdddr (cdr (t (x h)))) (car (t (x h))))
      (let ((h 2)) (assv (cdddr (cdr (t (x h)))) (car (t (x h)))))
      (u x)
      (let ((x 1)) (u x))
      (m (hidden car)))";
    for (backend, answer) in ["vm", "tree-walker"].iter().zip(on_both_backends(program)) {
        assert_eq!(
            answer,
            "((1 (2 ((1 0)) (x h)) \"s\" . 0) (0 . h) #f \
             (((0 . x) (1 . x)) 1 0 x) (((1 . 0)) 1 0 x) \
             (((1 . car)) 0 1 0 (hidden car)))",
            "{backend}"
        );
    }
}

/// A datum that contains itself goes through `%identifier-marks` as it is.
#[test]
fn identifier_marks_keep_a_circle() {
    let program = "(import (scheme base) (only (patina internal syntax) %identifier-marks))
(define-syntax t (syntax-rules () ((_ e) (%identifier-marks (y . e)))))
(define circle (cddr (t #0=(1 2 . #0#))))
(list (car circle) (cadr circle) (eq? circle (cddr circle)))";
    for (backend, answer) in ["vm", "tree-walker"].iter().zip(on_both_backends(program)) {
        assert_eq!(answer, "(1 2 #t)", "{backend}");
    }
}

/// `%begin-first` (#1640): what it holds, in what a macro makes at top level,
/// is expanded before the definitions that follow it are read. The new
/// expander files all that one step of a macro defines before it expands any
/// of it, so a name means what the step defines in all of its forms, as with
/// the `begin` of `c`. The other expands the forms one after the other, and
/// `%begin-first` is its `begin`. In a body it is `begin` to both.
#[test]
fn begin_first_is_expanded_before_what_follows_it() {
    let program = "(import (scheme base) (only (patina internal syntax) %begin-first))
(define-syntax is-car (syntax-rules (car) ((_ car) 'yes) ((_ x) 'no)))
(define-syntax define-around
  (syntax-rules ()
    ((_ (begin-with ...) before after)
     (begin (begin-with ... (define before (is-car car)))
            (define car 'mine)
            (define after (is-car car))))))
(define-around (%begin-first) a b)
(define-around (begin) c d)
(list a b c d (car '(3)) (let () (%begin-first (define x 4)) x))";
    let expected = match common::new_expander() {
        true => "(yes no no no 3 4)",
        false => "(yes no yes no 3 4)",
    };
    for (backend, answer) in ["vm", "tree-walker"].iter().zip(on_both_backends(program)) {
        assert_eq!(answer, expected, "{backend}");
    }
}
