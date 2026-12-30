//! Tests for loading all R7RS standard libraries

mod common;

use patina_tree_walker::Evaluator;

/// What each library of R7RS-small exports, as the tables of appendix A of
/// the report list it: the library's name after `scheme`, and its names. The
/// report calls `exact` and `inexact` by their R5RS names in `(scheme r5rs)`.
/// A library may export more, as `(scheme r5rs)` does `syntax-rules` and `else`.
const APPENDIX_A: &[(&str, &str)] = &[
    (
        "base",
        "* + - ... / < <= = => > >= _ abs and append apply assoc assq assv \
         begin binary-port? boolean=? boolean? bytevector bytevector-append \
         bytevector-copy bytevector-copy! bytevector-length bytevector-u8-ref \
         bytevector-u8-set! bytevector? caar cadr \
         call-with-current-continuation call-with-port call-with-values \
         call/cc car case cdar cddr cdr ceiling char->integer char-ready? \
         char<=? char<? char=? char>=? char>? char? close-input-port \
         close-output-port close-port complex? cond cond-expand cons \
         current-error-port current-input-port current-output-port define \
         define-record-type define-syntax define-values denominator do \
         dynamic-wind else eof-object eof-object? eq? equal? eqv? error \
         error-object-irritants error-object-message error-object? even? \
         exact exact-integer-sqrt exact-integer? exact? expt features \
         file-error? floor floor-quotient floor-remainder floor/ \
         flush-output-port for-each gcd get-output-bytevector \
         get-output-string guard if include include-ci inexact inexact? \
         input-port-open? input-port? integer->char integer? lambda lcm \
         length let let* let*-values let-syntax let-values letrec letrec* \
         letrec-syntax list list->string list->vector list-copy list-ref \
         list-set! list-tail list? make-bytevector make-list make-parameter \
         make-string make-vector map max member memq memv min modulo \
         negative? newline not null? number->string number? numerator odd? \
         open-input-bytevector open-input-string open-output-bytevector \
         open-output-string or output-port-open? output-port? pair? \
         parameterize peek-char peek-u8 port? positive? procedure? quasiquote \
         quote quotient raise raise-continuable rational? rationalize \
         read-bytevector read-bytevector! read-char read-error? read-line \
         read-string read-u8 real? remainder reverse round set! set-car! \
         set-cdr! square string string->list string->number string->symbol \
         string->utf8 string->vector string-append string-copy string-copy! \
         string-fill! string-for-each string-length string-map string-ref \
         string-set! string<=? string<? string=? string>=? string>? string? \
         substring symbol->string symbol=? symbol? syntax-error syntax-rules \
         textual-port? truncate truncate-quotient truncate-remainder \
         truncate/ u8-ready? unless unquote unquote-splicing utf8->string \
         values vector vector->list vector->string vector-append vector-copy \
         vector-copy! vector-fill! vector-for-each vector-length vector-map \
         vector-ref vector-set! vector? when with-exception-handler \
         write-bytevector write-char write-string write-u8 zero?",
    ),
    ("case-lambda", "case-lambda"),
    (
        "char",
        "char-alphabetic? char-ci<=? char-ci<? char-ci=? char-ci>=? char-ci>? \
         char-downcase char-foldcase char-lower-case? char-numeric? \
         char-upcase char-upper-case? char-whitespace? digit-value \
         string-ci<=? string-ci<? string-ci=? string-ci>=? string-ci>? \
         string-downcase string-foldcase string-upcase",
    ),
    (
        "complex",
        "angle imag-part magnitude make-polar make-rectangular real-part",
    ),
    (
        "cxr",
        "caaaar caaadr caaar caadar caaddr caadr cadaar cadadr cadar caddar \
         cadddr caddr cdaaar cdaadr cdaar cdadar cdaddr cdadr cddaar cddadr \
         cddar cdddar cddddr cdddr",
    ),
    ("eval", "environment eval"),
    (
        "file",
        "call-with-input-file call-with-output-file delete-file file-exists? \
         open-binary-input-file open-binary-output-file open-input-file \
         open-output-file with-input-from-file with-output-to-file",
    ),
    (
        "inexact",
        "acos asin atan cos exp finite? infinite? log nan? sin sqrt tan",
    ),
    ("lazy", "delay delay-force force make-promise promise?"),
    ("load", "load"),
    (
        "process-context",
        "command-line emergency-exit exit get-environment-variable \
         get-environment-variables",
    ),
    ("read", "read"),
    ("repl", "interaction-environment"),
    ("time", "current-jiffy current-second jiffies-per-second"),
    ("write", "display write write-shared write-simple"),
    (
        "r5rs",
        "* + - / < <= = > >= abs acos and angle append apply asin assoc assq \
         assv atan begin boolean? caaaar caaadr caaar caadar caaddr caadr \
         caar cadaar cadadr cadar caddar cadddr caddr cadr \
         call-with-current-continuation call-with-input-file \
         call-with-output-file call-with-values car case cdaaar cdaadr cdaar \
         cdadar cdaddr cdadr cdar cddaar cddadr cddar cdddar cddddr cdddr \
         cddr cdr ceiling char->integer char-alphabetic? char-ci<=? char-ci<? \
         char-ci=? char-ci>=? char-ci>? char-downcase char-lower-case? \
         char-numeric? char-ready? char-upcase char-upper-case? \
         char-whitespace? char<=? char<? char=? char>=? char>? char? \
         close-input-port close-output-port complex? cond cons cos \
         current-input-port current-output-port define define-syntax delay \
         denominator display do dynamic-wind eof-object? eq? equal? eqv? eval \
         even? exact->inexact exact? exp expt floor for-each force gcd if \
         imag-part inexact->exact inexact? input-port? integer->char integer? \
         interaction-environment lambda lcm length let let* let-syntax letrec \
         letrec-syntax list list->string list->vector list-ref list-tail \
         list? load log magnitude make-polar make-rectangular make-string \
         make-vector map max member memq memv min modulo negative? newline \
         not null-environment null? number->string number? numerator odd? \
         open-input-file open-output-file or output-port? pair? peek-char \
         positive? procedure? quasiquote quote quotient rational? rationalize \
         read read-char real-part real? remainder reverse round \
         scheme-report-environment set! set-car! set-cdr! sin sqrt string \
         string->list string->number string->symbol string-append \
         string-ci<=? string-ci<? string-ci=? string-ci>=? string-ci>? \
         string-copy string-fill! string-length string-ref string-set! \
         string<=? string<? string=? string>=? string>? string? substring \
         symbol->string symbol? tan truncate values vector vector->list \
         vector-fill! vector-length vector-ref vector-set! vector? \
         with-input-from-file with-output-to-file write write-char zero?",
    ),
];

/// Every name of appendix A can be imported from its library, on both
/// backends. `(scheme r5rs)` had no `eq?`, `eqv?` or `equal?` (#1375), and
/// nothing told: a program finds them without the import, being names of
/// `(scheme base)`.
#[test]
fn every_library_exports_the_names_of_appendix_a() {
    assert_eq!(APPENDIX_A.len(), 16);
    for (library, names) in APPENDIX_A {
        let name = vec!["scheme".to_string(), library.to_string()];
        let loaded = Evaluator::new()
            .load_library(&name)
            .unwrap_or_else(|e| panic!("(scheme {library}) should load: {e}"));
        let missing: Vec<&str> = names
            .split_whitespace()
            .filter(|name| !loaded.exports_identifier(name))
            .collect();
        assert!(missing.is_empty(), "(scheme {library}) lacks {missing:?}");
        common::assert_program_eval_to(
            &format!("(import (only (scheme {library}) {names})) 'imported"),
            "imported",
        );
    }
}

/// A library body has only what it imports, so this is where a name that
/// `(scheme r5rs)` lacks is unbound (#1375).
#[test]
fn a_library_over_r5rs_alone_has_the_equivalence_predicates() {
    common::assert_program_eval_to(
        "(define-library (over r5rs)
           (import (scheme r5rs))
           (export same)
           (begin (define (same a b) (list (eq? a b) (eqv? a b) (equal? a b)))))
         (import (scheme base) (scheme eval) (over r5rs))
         (list (same '() '())
               (eval '(eq? 1 2) (environment '(scheme r5rs))))",
        "((#t #t #t) #f)",
    );
}

#[test]
fn test_can_load_all_r7rs_libraries() {
    let eval = Evaluator::new();

    // All R7RS libraries that chibi tests require
    let libraries = vec![
        vec!["scheme", "base"],
        vec!["scheme", "char"],
        vec!["scheme", "lazy"],
        vec!["scheme", "inexact"],
        vec!["scheme", "complex"],
        vec!["scheme", "cxr"],
        vec!["scheme", "time"],
        vec!["scheme", "file"],
        vec!["scheme", "read"],
        vec!["scheme", "write"],
        vec!["scheme", "eval"],
        vec!["scheme", "process-context"],
        vec!["scheme", "case-lambda"],
        vec!["scheme", "load"],
        vec!["scheme", "repl"],
        vec!["scheme", "r5rs"],
    ];

    for lib_name in libraries {
        let lib_name_str: Vec<String> = lib_name.iter().map(|s| s.to_string()).collect();
        let lib = eval
            .load_library(&lib_name_str)
            .unwrap_or_else(|e| panic!("Failed to load ({}) library: {}", lib_name.join(" "), e));

        assert_eq!(lib.name, lib_name_str);
        println!("✓ ({}) loaded successfully", lib_name.join(" "));
    }
}
