//! A generated matrix of control-transfer shapes, scored against reference
//! implementations.
//!
//! Every defect this area has had was found one at a time, by hand-writing a
//! program that turned out to answer wrong — issues #157, #159, #160, #162,
//! #163, #165 and #167, closed by PRs #158, #161, #164, #166 and #172 — while the
//! chibi suite read 1226/1226 on both backends throughout. Twice a fix for one
//! shape broke another that nothing enumerated, and once a fix shipped a
//! regression a review caught rather than a test.
//!
//! So this file does not test a defect. It enumerates a **space**: the cross
//! product of how a `dynamic-wind` is written, whether it sits in tail
//! position, and how control leaves or re-enters it. A fix that improves one
//! point and breaks another cannot pass. It is `hygiene_matrix.rs`'s idea, one
//! layer down.
//!
//! # The oracle
//!
//! Measured 2026-09-03 against **chibi 0.12, Gauche 0.9.15, Guile 3.0.11 and
//! Racket 9.3** — external implementations only. Patina's own backends are the
//! system under test and are not counted among them.
//!
//! How many of the four back a given row is recorded **per row**, in
//! [`Shape::oracles`], because it varies from four down to one and a single
//! headline number would let the thinnest rows borrow the confidence of the
//! thickest:
//!
//! | Transfer family | Supporting oracles |
//! |---|---|
//! | none, escape | chibi, gauche, guile, racket |
//! | reenter, reenter-before, reenter-after, jump+before-reenter | chibi, gauche, guile |
//! | escape+after-reenter | gauche, guile (Chibi differs; see below) |
//! | abort/resume from body, before, or after | guile, racket |
//! | abort+after-reenter, resume+thunk-reenter, resume+after-reenter | guile |
//! | resume+outer-handler | none run; Racket's and Guile's documented semantics (below) |
//! | escape+handler-tail, reenter+handler-tail | chibi, gauche |
//! | resume+handler-tail, raise-in-prompt | gauche, through a shim (below), but on `value/tail` of the first none run |
//!
//! The ordinary before/after rows and the remaining #171 capture-site rows
//! were measured 2026-09-11 with `dump_programs`, using the versions above.
//!
//! **The value extent's text changed on 2026-09-23 (#442)**: its operator is
//! `(as-value dynamic-wind)`, where it was a variable, `dw`, bound to the
//! procedure — which Patina compiles to head position's sequence since then,
//! so the value column had become a copy of the head one. chibi and Gauche
//! were re-run on its 14 programs and answer each as before, and as the head
//! extent's. Guile and Racket were not re-run: not installed where the change
//! was made. Their rows rest on the change being unobservable — the operator
//! is the same procedure either way, and neither expression has an effect.
//! Racket rejects full re-entry through a module-level `define` (assignment
//! to a constant); that is an unusable oracle for these programs, not an
//! answer about wind traversal. Chibi has no tagged prompt API, and
//! Gauche's lacks the composable capture, so no prompt programs are emitted
//! for them, except the two transfers Gauche is an oracle of (below).
//!
//! Chibi **does answer differently** on all four `escape+after-reenter` rows:
//! `(escaped (in out-1 out-2 in out-2))`. Gauche and Guile answer
//! `(escaped (in out-1 out-2 out-2))`, which is the recorded expectation:
//! the exiting record was already popped when its after-thunk captured, so
//! resuming that thunk's remainder does not re-enter the extent. Chibi is
//! deliberately excluded from those rows' `oracles`, not counted as agreement.
//!
//! Every oracle runs the **same program text**. What differs is a prelude: an
//! import line, a `write` around the final expression, for Patina, Guile and
//! Racket a definition of `abort/k`, and for Guile a shim spelling Patina's
//! prompt API in terms of its own. `abort/k` is the abort of a row whose
//! handler takes the continuation, `(lambda (v k) …)`; it delivers `(v k)` to
//! the handler whichever protocol the implementation's prompts follow, so the
//! program does not depend on that (#1029). A row whose handler ignores the
//! continuation aborts with `abort-current-continuation` and takes
//! `(lambda (v . _) …)`, which every protocol here accepts. Racket's prelude is
//! the shim its answers were measured with (2026-09-03 and 2026-09-11): its
//! `abort-current-continuation` captures and aborts with `v` and the
//! continuation, and its `abort/k` is that procedure, so Racket runs the same
//! program it ran then. Guile's `abort/k` is `abort-to-prompt`, which its
//! shimmed `abort-current-continuation` already was. Neither was re-run for the
//! rename (not installed where #1029's PR 1 was made). chibi and Gauche get no
//! definition of `abort/k`: they run no prompt program. A matrix whose oracle
//! ran a *different* program would be measuring the transcription, so where a
//! construct is not portable the generator changes — `when` rather than a
//! one-armed `if`, because Racket rejects the latter.
//!
//! **The `resume+outer-handler` rows (2026-11-30, #944)** pin decision 18's
//! second condition (D7 on #782) before 4e.5 changes the continuation object:
//! a delimited continuation captured under a handler installed *outside* its
//! prompt, and resumed under another, does not reinstate the outer one, so
//! the resumed body's `raise-continuable` reaches the invoke site's handler.
//! Both backends answered so before the extents became heap data, and still
//! do. Unlike every other row, these are not measured: no oracle that
//! answers them was run, since neither Guile nor Racket was installed where
//! the rows were added, and Chez and chibi have no delimited control. The
//! answer recorded is today's, and agrees with the semantics of Flatt et
//! al., ICFP 2007 §3.3, which Racket implements, and with the bug Guile
//! 2.2.0's NEWS records fixing (its delimited continuations had captured the
//! whole handler stack); re-run [`dump_programs`]'s Guile files under Guile 3
//! to measure them. The rows cover a raise in the resumed body only; the wind
//! thunks of a resumed region, which #945 asked about, have rows in
//! `prompts.scm`. Gauche 0.9.15, run through a shim spelling the prompt API with
//! `(gauche partcont)`'s `reset` and `shift`, answers `outer` on three
//! spellings — its partial continuations carry the whole handler stack, as
//! Guile's did before 2.2 — and `((out in out in) (in out in out))` on
//! `value/tail`, so it is not counted. [`dump_programs`] writes no Racket file
//! for these rows: `racket/base` has no `with-exception-handler` or
//! `raise-continuable`.
//!
//! **The handler rows (2026-12-23, #1200 and #1201)** ask which handler
//! answers a `raise-continuable` made right after a transfer has landed, with
//! no call returning between: on the VM such a return closes a finished
//! handler, and hid both defects. All sixteen were wrong on the VM, and right
//! on the tree-walker, when they were written. In the three `handler-tail`
//! transfers the continuation is captured in the tail of a handler's thunk, so
//! its arrival is the thunk's return, and the handler, `inner`, is done; the
//! VM left it installed (#1200). In `raise-in-prompt` the handler, `outer`, is
//! installed outside a prompt and answers a raise inside it, and a second
//! after the prompt has returned; the VM had dropped it with the prompt
//! (#1201). Measured against chibi 0.12 and Gauche 0.9.15; Guile and Racket
//! were not installed. Gauche runs the two that need prompts under a shim, as
//! Guile does ([`GAUCHE_PROMPT_SHIM`]), spelled with `(gauche partcont)`'s
//! `reset` and `shift`. Its partial continuations carry the handlers they were
//! captured under, which is why `resume+handler-tail` captures and resumes
//! under one outer handler: the row asks about the handler inside the region,
//! and a second outer one would make it `resume+outer-handler`'s question. On
//! `value/tail` of that transfer Gauche answers `((out in out in) (in out in
//! out))`, its after-thunk's value in place of the extent's, as it does for
//! `resume+outer-handler`, so that row rests on Racket's and Guile's
//! documented semantics: a handler is installed for the extent of its thunk.
//! Every program written for chibi and Gauche was run again that day, and
//! answers as its row records.
//!
//! **The `abort-from-handler` and `abort+after-inner-abort` rows (2026-12-28,
//! #922 and #1273)** ask what an abort leaves behind. In the first a handler
//! outside a prompt aborts to it, and is still installed: in the prompt's
//! handler and after the prompt. Both backends had lost it. In the second the
//! `after` thunk that an abort runs aborts to a prompt inside the extent, which
//! has been left, so that there is no such prompt. Both backends found it, and
//! the body they had left went on. These programs only escape to their prompts,
//! so chibi 0.12 and Gauche 0.9.15 ran them with prompts spelled by `call/cc`
//! and `dynamic-wind` ([`ESCAPE_PROMPT_SHIM`]). Both answer the first as here,
//! and Gauche the second; there chibi runs the `after` thunk again, as in its
//! other escapes out of one. Gauche has these procedures in `(gauche base)` as
//! well: with those it answers the second as here, and the first with an error
//! of its own, `attempt to return from a ghost continuation`.
//!
//! # Re-measuring
//!
//! [`dump_programs`] writes every program out per oracle, ready to run. That
//! is the only thing guaranteeing the text an oracle is fed is the text this
//! test runs.
//!
//! # Reading a row
//!
//! Each row records `correct` and what each backend answers **today**. A row
//! where an actual differs from `correct` is a live defect, pinned so it
//! cannot drift silently, and named in `issue`.
//!
//! - **fix a defect** → its row goes red with the new (correct) answer. Update
//!   `vm`/`tw` and the count in [`the_defect_count_is_what_it_says`].
//! - **break a working shape** → its row goes red too. That is the direction
//!   that has cost this area the most.
//!
//! The observable is always `(list r (reverse log))` — the value the transfer
//! produced *and* the thunks it ran, in order. Both halves are needed: the
//! defects here show up as a lost value with a correct log (#157, #160) at
//! least as often as a wrong log.
//!
//! # What the matrix has found
//!
//! On its first run, the four `resume+thunk-reenter` rows. That was issue
//! #167, already filed from a single repro — so the enumeration found no *new*
//! defect. What it added is that no spelling of the program avoided it: both
//! extent forms and both positions failed identically, which the one repro
//! could not say and which is what the fix had to hold against. All four went
//! green together when it landed, and the test reported them as `FIXED` rather
//! than as a failure to be explained — which is the half of "fails in both
//! directions" that only gets exercised on a good day.
//!
//! # The tree-walker
//!
//! It had no prompt API until 2026-09-04, and the twelve prompt rows recorded
//! an `UNSUPPORTED` classification instead of an answer — an absent feature,
//! kept apart from a wrong one. They went red together when the API landed
//! (issue #169), each reporting `FIXED` with the reference answer, which is
//! the "request to measure them" this header used to promise; now every row
//! records an answer on both backends. The two backends reach those answers
//! by different mechanisms — the VM's prompt is a depth in three stacks, the
//! tree-walker's a boundary value in the continuation (`cps_eval/prompts.rs`)
//! — which is what makes their agreement here worth something.
//!
//! No row records a wrong answer today, on either backend, and none records
//! an absent feature. `common/mod.rs` names this file as one of the two
//! matrices the backend-scoped-expectation grep does not see; the inventory
//! here is empty, and the file is what keeps it that way.
//!
//! # Capture-site coverage (#171)
//!
//! The 64 rows are 2 extent forms × 2 positions × 16 transfers; with
//! `resume+outer-handler` (#944), 68 and 17, and with the four handler
//! transfers (#1200, #1201), 84 and 21. Capture site
//! is expressed by transfer variants, avoiding meaningless combinations such
//! as a capture site for `None` or a before-thunk run by abort's exit travel.
//!
//! | Context | Body | Before | After |
//! |---|---|---|---|
//! | Ordinary full capture and later re-entry | Reenter | ReenterBefore | ReenterAfter |
//! | Abort (its composable capture, by `abort/k`) | Abort | AbortFromBefore | AbortFromAfter |
//! | Resume that composable capture | Resume | ResumeFromBefore | ResumeFromAfter |
//! | Full capture during a full jump's travel | — | JumpThenReenterBefore | EscapeThenReenterAfter |
//! | Full capture during abort travel | — | — | AbortThenReenterAfter |
//! | Full capture while running a resumed region | — | ResumeThenReenterThunk | ResumeThenReenterAfter |
//! | Full capture in the tail of a handler's thunk, left or re-entered | EscapeHandlerTail, ReenterHandlerTail | — | — |
//! | Resume a composable capture in the tail of a handler's thunk | ResumeHandlerTail | — | — |
//!
//! `JumpThenReenterBefore` and `ResumeThenReenterAfter` use a phase counter
//! to capture only during the second entry. `ResumeThenReenterThunk` refreshes
//! its saved continuation on re-entry. Thunks log before and after capture,
//! so restarting
//! the thunk cannot masquerade as resuming its remainder. The jump/abort value
//! is separate from the value delivered to the thunk continuation.
//!
//! No new Patina divergence was found in the 32 rows that completed #171.
//!
//! # Adding axes
//!
//! Further axes worth adding:
//!
//! - **an exception crossing the extent** — `raise` and `guard` interacting
//!   with the thunks, which is Track L §6's `finally` rule and has its own
//!   tests but no enumeration.
//! - **nested extents**, where the common-prefix rule is what is being tested
//!   rather than a single extent's bookkeeping.
//! - **invoking a captured continuation more than once**, which is where a
//!   composable continuation differs from a full one.
//!
//! An axis must move one thing. [`Position`] calls a thunk either
//! way, differing only in whether the extent is the tail expression — a
//! version that made the non-tail case a different *form* would have measured
//! the form axis twice.

mod common;

use common::{try_eval_program_tree_walker, try_eval_program_vm};

/// How a rejection is rendered, so a row that starts failing says which.
/// Composed into messages rather than repeated as a literal.
///
/// The message is kept rather than collapsed to a token, and never compared
/// against a recorded value: `common/mod.rs` says why text is never compared
/// — "pinning prose would turn every message improvement into a test break".
const ERROR: &str = "<error>";

/// How the `dynamic-wind` call is reached.
#[derive(Clone, Copy, PartialEq)]
enum Extent {
    /// Written in head position, so pass 5 compiles it to
    /// `PushWind`/`PopWind` with the thunks as ordinary `Call`s.
    Head,
    /// Reached as a *value*, so the runtime runs the same instructions in a
    /// stub frame (`value_wind_stub`). Issue #157 lived on this axis alone.
    Value,
}

/// Whether the extent is in tail position of the body it sits in.
#[derive(Clone, Copy, PartialEq)]
enum Position {
    Tail,
    NonTail,
}

/// How control leaves, or re-enters, the extent's body.
#[derive(Clone, Copy, PartialEq)]
enum Transfer {
    /// No transfer: the body returns normally.
    ///
    /// The baseline the other rows are read against. Without it every cell
    /// entangles the extent's own bookkeeping with a transfer crossing it, and
    /// a regression in ordinary result delivery — `PopWind` running before the
    /// after-thunk, `value_wind_stub`'s `Return` clobbering its destination —
    /// would move every other row at once with nothing to say which half
    /// broke.
    None,
    /// Jump *out* to a continuation captured outside the extent.
    Escape,
    /// Jump back *in* to a continuation captured inside the body.
    Reenter,
    /// Re-enter a full continuation captured during ordinary entry.
    ReenterBefore,
    /// Re-enter a full continuation captured during ordinary exit.
    ReenterAfter,
    /// Abort to a prompt established outside the extent.
    Abort,
    /// Invoke the composable continuation that abort handed the handler.
    Resume,
    /// Invoke it, having also captured a continuation in the extent's
    /// `before` thunk, and re-enter that.
    ResumeThenReenterThunk,
    /// Capture in a before thunk only when a full jump re-enters the extent.
    JumpThenReenterBefore,
    /// Capture in the after thunk run by an escaping full continuation.
    EscapeThenReenterAfter,
    /// Capture in the after thunk run by abort travel, then replay its remainder.
    AbortThenReenterAfter,
    /// Capture in the after thunk of a resumed composable region.
    ResumeThenReenterAfter,
    /// Abort inside the before thunk.
    AbortFromBefore,
    /// Abort inside the after thunk.
    AbortFromAfter,
    /// Resume the composable continuation captured inside the before thunk.
    ResumeFromBefore,
    /// Resume the composable continuation captured inside the after thunk.
    ResumeFromAfter,
    /// Resume the composable continuation `abort/k` captured under a handler
    /// installed *outside* its prompt, from under another handler, and raise
    /// continuably in the resumed body (D7 on #782, #944): a delimited
    /// capture carries only the handlers inside its own extent, so the
    /// raise reaches the invoke site's handler, not the capture site's.
    ResumeUnderOtherHandler,
    /// [`Transfer::Escape`], to a `call/cc` that is the tail of a handler's
    /// thunk, then a raise: arriving is the thunk's return, so the handler
    /// outside answers (#1200).
    EscapeHandlerTail,
    /// Re-enter a full continuation captured in the tail of the thunk of a
    /// handler the body installs, after the thunk and the extent have
    /// returned; the body then raises (#1200).
    ReenterHandlerTail,
    /// Resume the composable continuation `abort/k` captured there; the body
    /// then raises (#1200).
    ResumeHandlerTail,
    /// Raise continuably in the body, inside a prompt, to a handler installed
    /// outside it, then again once the prompt has returned (#1201).
    RaiseInPrompt,
    /// Raise in the body to a handler installed outside the prompt, which
    /// aborts to it; then raise continuably in the prompt's handler and once
    /// the prompt has returned (#922).
    AbortFromHandler,
    /// [`Transfer::Abort`], from inside a second prompt in the body, to which
    /// the after thunk then aborts (#1273).
    AbortThenAbortInside,
}

impl Extent {
    fn name(self) -> &'static str {
        match self {
            Extent::Head => "head",
            Extent::Value => "value",
        }
    }
    /// The operator: the name, or an expression whose value is the procedure.
    ///
    /// Computed rather than a variable since #442. Pass 5 compiles a call
    /// through a global *bound* to `dynamic-wind` to head position's
    /// sequence, as it does the name, so the `(define dw dynamic-wind)` this
    /// used to be tested the head form twice. Nothing can tell the two
    /// spellings apart but a compiler that looks at bindings: the operand is
    /// the same procedure, and neither expression has an effect.
    fn operator(self) -> &'static str {
        match self {
            Extent::Head => "dynamic-wind",
            Extent::Value => "(as-value dynamic-wind)",
        }
    }
}

impl Position {
    fn name(self) -> &'static str {
        match self {
            Position::Tail => "tail",
            Position::NonTail => "non-tail",
        }
    }
}

impl Transfer {
    fn name(self) -> &'static str {
        match self {
            Transfer::None => "none",
            Transfer::Escape => "escape",
            Transfer::Reenter => "reenter",
            Transfer::ReenterBefore => "reenter-before",
            Transfer::ReenterAfter => "reenter-after",
            Transfer::Abort => "abort",
            Transfer::Resume => "resume",
            Transfer::ResumeThenReenterThunk => "resume+thunk-reenter",
            Transfer::JumpThenReenterBefore => "jump+before-reenter",
            Transfer::EscapeThenReenterAfter => "escape+after-reenter",
            Transfer::AbortThenReenterAfter => "abort+after-reenter",
            Transfer::ResumeThenReenterAfter => "resume+after-reenter",
            Transfer::AbortFromBefore => "abort-from-before",
            Transfer::AbortFromAfter => "abort-from-after",
            Transfer::ResumeFromBefore => "resume-from-before",
            Transfer::ResumeFromAfter => "resume-from-after",
            Transfer::ResumeUnderOtherHandler => "resume+outer-handler",
            Transfer::EscapeHandlerTail => "escape+handler-tail",
            Transfer::ReenterHandlerTail => "reenter+handler-tail",
            Transfer::ResumeHandlerTail => "resume+handler-tail",
            Transfer::RaiseInPrompt => "raise-in-prompt",
            Transfer::AbortFromHandler => "abort-from-handler",
            Transfer::AbortThenAbortInside => "abort+after-inner-abort",
        }
    }
    /// Whether the shape needs the prompt API — which chibi does not have,
    /// nor Gauche in full, so [`dump_programs`] writes no file for them but
    /// those of [`Transfer::prompt_shim`], and which the tree-walker
    /// did not have until 2026-09-04.
    fn needs_prompts(self) -> bool {
        matches!(
            self,
            Transfer::Abort
                | Transfer::Resume
                | Transfer::ResumeThenReenterThunk
                | Transfer::AbortThenReenterAfter
                | Transfer::ResumeThenReenterAfter
                | Transfer::AbortFromBefore
                | Transfer::AbortFromAfter
                | Transfer::ResumeFromBefore
                | Transfer::ResumeFromAfter
                | Transfer::ResumeUnderOtherHandler
                | Transfer::ResumeHandlerTail
                | Transfer::RaiseInPrompt
                | Transfer::AbortFromHandler
                | Transfer::AbortThenAbortInside
        )
    }
    /// What `oracle` needs in front of a prompt shape to be asked it at all.
    fn prompt_shim(self, oracle: &str) -> Option<&'static str> {
        match (self, oracle) {
            (Transfer::ResumeHandlerTail | Transfer::RaiseInPrompt, "gauche") => {
                Some(GAUCHE_PROMPT_SHIM)
            }
            (Transfer::AbortFromHandler | Transfer::AbortThenAbortInside, "chibi" | "gauche") => {
                Some(ESCAPE_PROMPT_SHIM)
            }
            _ => None,
        }
    }
    /// Whether the program installs a handler, for which `racket/base` has no
    /// `with-exception-handler`.
    fn installs_a_handler(self) -> bool {
        matches!(
            self,
            Transfer::ResumeUnderOtherHandler
                | Transfer::EscapeHandlerTail
                | Transfer::ReenterHandlerTail
                | Transfer::ResumeHandlerTail
                | Transfer::RaiseInPrompt
                | Transfer::AbortFromHandler
                | Transfer::AbortThenAbortInside
        )
    }
}

/// Every variant of each axis, so the completeness check is derived from the
/// enums rather than from a number a reader has to keep in step. Adding a
/// `Transfer` and forgetting to list it here is caught by the exhaustive
/// `match` in [`Transfer::name`], and forgetting to add its rows is caught by
/// [`the_matrix_is_a_complete_cross_product`].
const EXTENTS: &[Extent] = &[Extent::Head, Extent::Value];
const POSITIONS: &[Position] = &[Position::Tail, Position::NonTail];
const TRANSFERS: &[Transfer] = &[
    Transfer::None,
    Transfer::Escape,
    Transfer::Reenter,
    Transfer::ReenterBefore,
    Transfer::ReenterAfter,
    Transfer::Abort,
    Transfer::Resume,
    Transfer::ResumeThenReenterThunk,
    Transfer::JumpThenReenterBefore,
    Transfer::EscapeThenReenterAfter,
    Transfer::AbortThenReenterAfter,
    Transfer::ResumeThenReenterAfter,
    Transfer::AbortFromBefore,
    Transfer::AbortFromAfter,
    Transfer::ResumeFromBefore,
    Transfer::ResumeFromAfter,
    Transfer::ResumeUnderOtherHandler,
    Transfer::EscapeHandlerTail,
    Transfer::ReenterHandlerTail,
    Transfer::ResumeHandlerTail,
    Transfer::RaiseInPrompt,
    Transfer::AbortFromHandler,
    Transfer::AbortThenAbortInside,
];

/// One point in the space.
struct Shape {
    extent: Extent,
    position: Position,
    transfer: Transfer,
    /// What the reference implementations answer.
    correct: &'static str,
    /// What the VM answers today.
    vm: &'static str,
    /// What the tree-walker answers today.
    tw: &'static str,
    /// The external implementations that answer `correct` for **this** row.
    ///
    /// Per row, not per file: the header records both unsupported programs
    /// and the Chibi disagreement. A single number across the table
    /// would let a row backed by one implementation borrow the confidence of
    /// a row backed by four.
    oracles: &'static str,
    /// The issue a wrong row is a face of, or `""` when the row is correct.
    issue: &'static str,
}

impl Shape {
    fn name(&self) -> String {
        format!(
            "{}/{}/{}",
            self.extent.name(),
            self.position.name(),
            self.transfer.name()
        )
    }
}

/// The extent, with `body` as its body thunk and `after` as its after-thunk.
fn extent(shape: &Shape, before: &str, body: &str, after: &str) -> String {
    format!(
        "({} (lambda () {before}) (lambda () {body}) (lambda () {after}))",
        shape.extent.operator()
    )
}

/// Put `expr` in tail position of a lambda body, or not.
///
/// The axis moves one thing: both spellings call a thunk, and only the
/// extent's position inside it differs. Issue #158's body-abort row failed
/// only in the non-tail spelling — the tail one pops the frame first and
/// happened to survive — so a matrix with just one of them would have scored
/// that defect green.
///
/// The thunk is bound to a name and called by it: the VM compiles
/// `((lambda () …))` in place (#1410), where nothing is in tail position but
/// what the form around it has there.
fn positioned(shape: &Shape, expr: &str) -> String {
    match shape.position {
        Position::Tail => format!("(let ((thunk (lambda () {expr}))) (thunk))"),
        Position::NonTail => format!("(let ((thunk (lambda () (list 'w {expr})))) (thunk))"),
    }
}

/// What Patina needs in front of every program: `abort/k`, the abort a row
/// uses where its handler takes the continuation (#1029).
///
/// A prompt handler takes the abort's values alone, as Racket's does
/// (#1029), so `abort/k` captures the composable continuation up to the
/// prompt with `call-with-composable-continuation` and aborts carrying it as
/// a second value: the handler gets `(v k)`, captured where the abort is, as
/// it was when the abort captured `k` itself. That is the definition
/// Racket's shim has always given its abort. A row whose handler ignores `k`
/// aborts with `abort-current-continuation` itself and takes `(v . _)`.
///
/// A prelude rather than program text, as each oracle's shim is: Racket and
/// Guile define `abort/k` their own way (see [`dump_programs`]).
const PATINA_PRELUDE: &str = "(define (abort/k tag v)\n\
     \x20 (call-with-composable-continuation\n\
     \x20   (lambda (k) (abort-current-continuation tag v k))\n\
     \x20   tag))\n";

/// What Gauche needs in front of a prompt program it is an oracle of
/// ([`Transfer::prompt_shim`]): Patina's prompt API in terms of
/// `(gauche partcont)`'s `reset` and `shift`. The handler of an `abort/k`
/// goes in the tag, since `shift` takes the code to run in place of the
/// region where Patina's prompt names it.
const GAUCHE_PROMPT_SHIM: &str = "(import (scheme base) (scheme write) (gauche partcont))\n\
     (define (make-continuation-prompt-tag name) (vector name #f))\n\
     (define (call-with-continuation-prompt body tag handler)\n\
     \x20 (vector-set! tag 1 handler)\n\
     \x20 (reset (body)))\n\
     (define (abort/k tag v) (shift k ((vector-ref tag 1) v k)))\n";

/// Prompts for a program that only escapes to them: the prompt is a full
/// continuation, which the abort invokes with the call of the handler. A prompt
/// is there while its body runs, and not while a jump has left it.
const ESCAPE_PROMPT_SHIM: &str = "(import (scheme base) (scheme write))\n\
     (define (make-continuation-prompt-tag name) (vector name '()))\n\
     (define (call-with-continuation-prompt body tag handler)\n\
     \x20 (let ((outside (vector-ref tag 1)))\n\
     \x20   ((call/cc\n\
     \x20      (lambda (k)\n\
     \x20        (let ((inside (cons (lambda (v) (k (lambda () (handler v)))) outside)))\n\
     \x20          (dynamic-wind\n\
     \x20            (lambda () (vector-set! tag 1 inside))\n\
     \x20            (lambda () (let ((r (body))) (lambda () r)))\n\
     \x20            (lambda () (vector-set! tag 1 outside)))))))))\n\
     (define (abort-current-continuation tag v)\n\
     \x20 (if (null? (vector-ref tag 1)) (error \"no prompt\") ((car (vector-ref tag 1)) v)))\n";

/// The program for one shape, as Patina runs it: [`PATINA_PRELUDE`] in front
/// of [`program`]'s text.
fn patina_program(shape: &Shape) -> String {
    format!("{PATINA_PRELUDE}{}", program(shape))
}

/// The program for one shape.
///
/// Every program ends in `(list r (reverse log))`: the value the transfer
/// produced, and the thunks it ran, in order. Both halves are needed — the
/// defects in this area show up as a lost value with a correct log
/// (#157, #160) at least as often as a wrong log.
/// `when` rather than a one-armed `if`: both are R7RS, and Racket rejects the
/// latter. The point of the dump is that every oracle runs *this* text, so a
/// construct one of them cannot parse is a transcription difference smuggled
/// into the program.
fn program(shape: &Shape) -> String {
    let prelude = "(define (as-value procedure) procedure)\n\
                   (define log '())\n\
                   (define (note x) (set! log (cons x log)))";
    let inn = "(note 'in)";
    let out = "(note 'out)";
    let body = match shape.transfer {
        Transfer::None | Transfer::ReenterBefore | Transfer::ReenterAfter => "'body",
        Transfer::Escape | Transfer::EscapeThenReenterAfter | Transfer::EscapeHandlerTail => {
            "(k 'escaped)"
        }
        Transfer::Reenter | Transfer::JumpThenReenterBefore => {
            "(call/cc (lambda (c) (set! k c) 'first))"
        }
        Transfer::Abort | Transfer::AbortThenReenterAfter => "(abort-current-continuation t 'ab)",
        Transfer::AbortFromBefore
        | Transfer::AbortFromAfter
        | Transfer::ResumeFromBefore
        | Transfer::ResumeFromAfter => "'body",
        Transfer::Resume | Transfer::ResumeThenReenterThunk | Transfer::ResumeThenReenterAfter => {
            "(list 'got (abort/k t 'ab))"
        }
        Transfer::ResumeUnderOtherHandler => "(list 'got (abort/k t 'ab) (raise-continuable 'c))",
        Transfer::ReenterHandlerTail => {
            "(let ((v (with-exception-handler (lambda (c) 'inner) \
             (lambda () (call/cc (lambda (c) (set! k c) 'first)))))) (list v (raise-continuable 'c)))"
        }
        Transfer::ResumeHandlerTail => {
            "(let ((v (with-exception-handler (lambda (c) 'inner) \
             (lambda () (abort/k t 'ab))))) (list v (raise-continuable 'c)))"
        }
        Transfer::RaiseInPrompt => "(list 'got (raise-continuable 'b))",
        Transfer::AbortFromHandler => "(list 'got (raise 'b))",
        Transfer::AbortThenAbortInside => {
            "(list 'got (call-with-continuation-prompt \
             (lambda () (abort-current-continuation t 'ab)) ti (lambda (v . _) (list 'in v))))"
        }
    };
    // Thunk-capture transfers log both sides of the capture, distinguishing
    // resuming its remainder from incorrectly restarting the whole thunk.
    let capture = "(call/cc (lambda (c) (set! k c)))";
    let before = match shape.transfer {
        Transfer::JumpThenReenterBefore => {
            "(note 'in-1) (when (= n 1) (call/cc (lambda (c) (set! kt c)))) (note 'in-2)"
        }
        Transfer::AbortFromBefore => "(note 'in-1) (abort-current-continuation t 'ab) (note 'in-2)",
        Transfer::ResumeFromBefore => "(note 'in-1) (abort/k t 'ab) (note 'in-2)",
        Transfer::ReenterBefore => "(note 'in-1) (call/cc (lambda (c) (set! k c))) (note 'in-2)",
        Transfer::ResumeThenReenterThunk => {
            "(note 'in-1) (call/cc (lambda (c) (set! kt c))) (note 'in-2)"
        }
        _ => inn,
    };
    let after_capture = format!("(note 'out-1) {capture} (note 'out-2)");
    let after = match shape.transfer {
        Transfer::ReenterAfter => after_capture.as_str(),
        Transfer::EscapeThenReenterAfter | Transfer::AbortThenReenterAfter => {
            "(note 'out-1) (call/cc (lambda (c) (set! kt c))) (note 'out-2)"
        }
        Transfer::ResumeThenReenterAfter => {
            "(note 'out-1) (when (= n 1) (call/cc (lambda (c) (set! kt c)))) (note 'out-2)"
        }
        Transfer::AbortFromAfter => {
            "(note 'out-1) (abort-current-continuation t 'ab) (note 'out-2)"
        }
        Transfer::ResumeFromAfter => "(note 'out-1) (abort/k t 'ab) (note 'out-2)",
        Transfer::AbortThenAbortInside => {
            "(note 'out-1) (when (= n 0) (set! n 1) (abort-current-continuation ti 'back)) \
             (note 'out-2)"
        }
        _ => out,
    };
    let core = positioned(shape, &extent(shape, before, body, after));
    match shape.transfer {
        Transfer::None => format!("{prelude}\n(define r {core})\n(list r (reverse log))"),
        Transfer::Escape => {
            format!("{prelude}\n(define r (call/cc (lambda (k) {core})))\n(list r (reverse log))")
        }
        Transfer::Reenter | Transfer::ReenterBefore | Transfer::ReenterAfter => format!(
            "{prelude}\n(define k #f)\n(define n 0)\n(define r {core})\n\
             (when (< n 1) (set! n 1) (k 'again))\n(list r (reverse log))"
        ),
        Transfer::Abort | Transfer::AbortFromBefore | Transfer::AbortFromAfter => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n\
             (define r (call-with-continuation-prompt (lambda () {core}) t (lambda (v . _) (list 'h v))))\n\
             (list r (reverse log))"
        ),
        Transfer::Resume | Transfer::ResumeFromBefore | Transfer::ResumeFromAfter => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n(define k* #f)\n\
             (define cap (call-with-continuation-prompt (lambda () {core}) t (lambda (v k) (set! k* k) 'cap)))\n\
             (define r (k* 'resumed))\n(list r (reverse log))"
        ),
        Transfer::JumpThenReenterBefore => format!(
            "{prelude}\n(define k #f)\n(define kt #f)\n(define n 0)\n(define r {core})\n\
             (when (= n 0) (set! n 1) (k 'again))\n\
             (when (= n 1) (set! n 2) (kt 'thunk))\n(list r (reverse log))"
        ),
        Transfer::EscapeThenReenterAfter => format!(
            "{prelude}\n(define kt #f)\n(define n 0)\n\
             (define r (call/cc (lambda (k) {core})))\n\
             (when (= n 0) (set! n 1) (kt 'thunk))\n(list r (reverse log))"
        ),
        Transfer::AbortThenReenterAfter => format!(
            "{prelude}\n(define kt #f)\n(define n 0)\n\
             (define t (make-continuation-prompt-tag 'p))\n\
             (define r (call-with-continuation-prompt (lambda () {core}) t (lambda (v . _) (list 'h v))))\n\
             (when (= n 0) (set! n 1) (kt 'thunk))\n(list r (reverse log))"
        ),
        Transfer::ResumeThenReenterAfter => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n(define k* #f)\n\
             (define kt #f)\n(define n 0)\n\
             (define cap (call-with-continuation-prompt (lambda () {core}) t (lambda (v k) (set! k* k) 'cap)))\n\
             (set! n 1)\n(define r (k* 'resumed))\n\
             (when (= n 1) (set! n 2) (kt 'thunk))\n(list r (reverse log))"
        ),
        Transfer::ResumeUnderOtherHandler => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n(define k* #f)\n\
             (define cap (with-exception-handler (lambda (c) 'outer) (lambda () \
             (call-with-continuation-prompt (lambda () {core}) t (lambda (v k) (set! k* k) 'cap)))))\n\
             (define r (with-exception-handler (lambda (c) 'inner) (lambda () (k* 'resumed))))\n\
             (list r (reverse log))"
        ),
        Transfer::EscapeHandlerTail => format!(
            "{prelude}\n(define r (with-exception-handler (lambda (c) 'outer) (lambda () \
             (let ((v (with-exception-handler (lambda (c) 'inner) \
             (lambda () (call/cc (lambda (k) {core})))))) (list v (raise-continuable 'c))))))\n\
             (list r (reverse log))"
        ),
        Transfer::ReenterHandlerTail => format!(
            "{prelude}\n(define k #f)\n(define n 0)\n\
             (define r (with-exception-handler (lambda (c) 'outer) (lambda () {core})))\n\
             (when (< n 1) (set! n 1) (k 'again))\n(list r (reverse log))"
        ),
        Transfer::ResumeHandlerTail => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n(define k* #f)\n\
             (define r (with-exception-handler (lambda (c) 'outer) (lambda () \
             (call-with-continuation-prompt (lambda () {core}) t (lambda (v k) (set! k* k) 'cap)) \
             (k* 'resumed))))\n(list r (reverse log))"
        ),
        Transfer::RaiseInPrompt => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n\
             (define r (with-exception-handler (lambda (c) 'outer) (lambda () \
             (let ((v (call-with-continuation-prompt (lambda () {core}) t (lambda (v . _) (list 'h v))))) \
             (list v (raise-continuable 'c))))))\n(list r (reverse log))"
        ),
        Transfer::AbortFromHandler => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n\
             (define r (with-exception-handler \
             (lambda (c) (if (eq? c 'b) (abort-current-continuation t 'ab) (list 'outer c))) (lambda () \
             (let ((v (call-with-continuation-prompt (lambda () {core}) t \
             (lambda (v . _) (list 'h v (raise-continuable 'd)))))) \
             (list v (raise-continuable 'c))))))\n(list r (reverse log))"
        ),
        Transfer::AbortThenAbortInside => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n\
             (define ti (make-continuation-prompt-tag 'inside))\n(define n 0)\n\
             (define r (guard (e ((error-object? e) 'no-prompt)) \
             (call-with-continuation-prompt (lambda () {core}) t (lambda (v . _) (list 'h v)))))\n\
             (list r (reverse log))"
        ),
        Transfer::ResumeThenReenterThunk => format!(
            "{prelude}\n(define t (make-continuation-prompt-tag 'p))\n(define k* #f)\n\
             (define kt #f)\n(define n 0)\n\
             (define cap (call-with-continuation-prompt (lambda () {core}) t (lambda (v k) (set! k* k) 'cap)))\n\
             (define r (k* 'resumed))\n\
             (when (< n 1) (set! n 1) (kt 'again))\n(list r (reverse log))"
        ),
    }
}

/// Every shape, with both backends' current answers.
///
/// First measured 2026-09-03 on `b240d217`: four rows wrong, all of them
/// #167, and all on the one transfer that re-enters a continuation captured
/// inside a wind thunk.
#[rustfmt::skip]
const MATRIX: &[Shape] = &[
    // Full jump: capture only during re-entry, then replay the pending jump.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::JumpThenReenterBefore,
            correct: "(again (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "(again (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "(again (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::JumpThenReenterBefore,
            correct: "((w again) (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "((w again) (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "((w again) (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::JumpThenReenterBefore,
            correct: "(again (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "(again (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "(again (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::JumpThenReenterBefore,
            correct: "((w again) (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "((w again) (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "((w again) (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    // Full escape: replay the exiting thunk without re-entering its extent.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::EscapeThenReenterAfter,
            correct: "(escaped (in out-1 out-2 out-2))", vm: "(escaped (in out-1 out-2 out-2))", tw: "(escaped (in out-1 out-2 out-2))",
            oracles: "gauche, guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::EscapeThenReenterAfter,
            correct: "(escaped (in out-1 out-2 out-2))", vm: "(escaped (in out-1 out-2 out-2))", tw: "(escaped (in out-1 out-2 out-2))",
            oracles: "gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::EscapeThenReenterAfter,
            correct: "(escaped (in out-1 out-2 out-2))", vm: "(escaped (in out-1 out-2 out-2))", tw: "(escaped (in out-1 out-2 out-2))",
            oracles: "gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::EscapeThenReenterAfter,
            correct: "(escaped (in out-1 out-2 out-2))", vm: "(escaped (in out-1 out-2 out-2))", tw: "(escaped (in out-1 out-2 out-2))",
            oracles: "gauche, guile", issue: "" },
    // Abort travel: replay the exiting thunk and still deliver the abort value.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::AbortThenReenterAfter,
            correct: "((h ab) (in out-1 out-2 out-2))", vm: "((h ab) (in out-1 out-2 out-2))", tw: "((h ab) (in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::AbortThenReenterAfter,
            correct: "((h ab) (in out-1 out-2 out-2))", vm: "((h ab) (in out-1 out-2 out-2))", tw: "((h ab) (in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::AbortThenReenterAfter,
            correct: "((h ab) (in out-1 out-2 out-2))", vm: "((h ab) (in out-1 out-2 out-2))", tw: "((h ab) (in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::AbortThenReenterAfter,
            correct: "((h ab) (in out-1 out-2 out-2))", vm: "((h ab) (in out-1 out-2 out-2))", tw: "((h ab) (in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    // Resumed region: replay its after-thunk, preserving the resumed result.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ResumeThenReenterAfter,
            correct: "((got resumed) (in out-1 out-2 in out-1 out-2 out-2))", vm: "((got resumed) (in out-1 out-2 in out-1 out-2 out-2))", tw: "((got resumed) (in out-1 out-2 in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ResumeThenReenterAfter,
            correct: "((w (got resumed)) (in out-1 out-2 in out-1 out-2 out-2))", vm: "((w (got resumed)) (in out-1 out-2 in out-1 out-2 out-2))", tw: "((w (got resumed)) (in out-1 out-2 in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ResumeThenReenterAfter,
            correct: "((got resumed) (in out-1 out-2 in out-1 out-2 out-2))", vm: "((got resumed) (in out-1 out-2 in out-1 out-2 out-2))", tw: "((got resumed) (in out-1 out-2 in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ResumeThenReenterAfter,
            correct: "((w (got resumed)) (in out-1 out-2 in out-1 out-2 out-2))", vm: "((w (got resumed)) (in out-1 out-2 in out-1 out-2 out-2))", tw: "((w (got resumed)) (in out-1 out-2 in out-1 out-2 out-2))",
            oracles: "guile", issue: "" },
    // Abort from before: the extent has not been entered.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::AbortFromBefore,
            correct: "((h ab) (in-1))", vm: "((h ab) (in-1))", tw: "((h ab) (in-1))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::AbortFromBefore,
            correct: "((h ab) (in-1))", vm: "((h ab) (in-1))", tw: "((h ab) (in-1))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::AbortFromBefore,
            correct: "((h ab) (in-1))", vm: "((h ab) (in-1))", tw: "((h ab) (in-1))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::AbortFromBefore,
            correct: "((h ab) (in-1))", vm: "((h ab) (in-1))", tw: "((h ab) (in-1))",
            oracles: "guile, racket", issue: "" },
    // Abort from after: the extent has already been left.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::AbortFromAfter,
            correct: "((h ab) (in out-1))", vm: "((h ab) (in out-1))", tw: "((h ab) (in out-1))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::AbortFromAfter,
            correct: "((h ab) (in out-1))", vm: "((h ab) (in out-1))", tw: "((h ab) (in out-1))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::AbortFromAfter,
            correct: "((h ab) (in out-1))", vm: "((h ab) (in out-1))", tw: "((h ab) (in out-1))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::AbortFromAfter,
            correct: "((h ab) (in out-1))", vm: "((h ab) (in out-1))", tw: "((h ab) (in out-1))",
            oracles: "guile, racket", issue: "" },
    // Resume before: finish entry, then run the body and exit.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ResumeFromBefore,
            correct: "(body (in-1 in-2 out))", vm: "(body (in-1 in-2 out))", tw: "(body (in-1 in-2 out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ResumeFromBefore,
            correct: "((w body) (in-1 in-2 out))", vm: "((w body) (in-1 in-2 out))", tw: "((w body) (in-1 in-2 out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ResumeFromBefore,
            correct: "(body (in-1 in-2 out))", vm: "(body (in-1 in-2 out))", tw: "(body (in-1 in-2 out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ResumeFromBefore,
            correct: "((w body) (in-1 in-2 out))", vm: "((w body) (in-1 in-2 out))", tw: "((w body) (in-1 in-2 out))",
            oracles: "guile, racket", issue: "" },
    // Resume after: finish exit and return the saved body result.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ResumeFromAfter,
            correct: "(body (in out-1 out-2))", vm: "(body (in out-1 out-2))", tw: "(body (in out-1 out-2))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ResumeFromAfter,
            correct: "((w body) (in out-1 out-2))", vm: "((w body) (in out-1 out-2))", tw: "((w body) (in out-1 out-2))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ResumeFromAfter,
            correct: "(body (in out-1 out-2))", vm: "(body (in out-1 out-2))", tw: "(body (in out-1 out-2))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ResumeFromAfter,
            correct: "((w body) (in out-1 out-2))", vm: "((w body) (in out-1 out-2))", tw: "((w body) (in out-1 out-2))",
            oracles: "guile, racket", issue: "" },

    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ReenterBefore,
            correct: "(body (in-1 in-2 out in-2 out))", vm: "(body (in-1 in-2 out in-2 out))", tw: "(body (in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ReenterBefore,
            correct: "((w body) (in-1 in-2 out in-2 out))", vm: "((w body) (in-1 in-2 out in-2 out))", tw: "((w body) (in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ReenterBefore,
            correct: "(body (in-1 in-2 out in-2 out))", vm: "(body (in-1 in-2 out in-2 out))", tw: "(body (in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ReenterBefore,
            correct: "((w body) (in-1 in-2 out in-2 out))", vm: "((w body) (in-1 in-2 out in-2 out))", tw: "((w body) (in-1 in-2 out in-2 out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ReenterAfter,
            correct: "(body (in out-1 out-2 out-2))", vm: "(body (in out-1 out-2 out-2))", tw: "(body (in out-1 out-2 out-2))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ReenterAfter,
            correct: "((w body) (in out-1 out-2 out-2))", vm: "((w body) (in out-1 out-2 out-2))", tw: "((w body) (in out-1 out-2 out-2))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ReenterAfter,
            correct: "(body (in out-1 out-2 out-2))", vm: "(body (in out-1 out-2 out-2))", tw: "(body (in out-1 out-2 out-2))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ReenterAfter,
            correct: "((w body) (in out-1 out-2 out-2))", vm: "((w body) (in out-1 out-2 out-2))", tw: "((w body) (in out-1 out-2 out-2))",
            oracles: "chibi, gauche, guile", issue: "" },

    // ---- no transfer: the extent's own bookkeeping ---------------------
    // The baseline. Every other row adds a transfer to this one, so a change that
    // moves these four moves everything and is about the extent, not the transfer.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::None,
            correct: "(body (in out))", vm: "(body (in out))", tw: "(body (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::None,
            correct: "((w body) (in out))", vm: "((w body) (in out))", tw: "((w body) (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::None,
            correct: "(body (in out))", vm: "(body (in out))", tw: "(body (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::None,
            correct: "((w body) (in out))", vm: "((w body) (in out))", tw: "((w body) (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },

    // ---- escape: a jump OUT of the body --------------------------------
    // One entry, one exit, and the value the jump carries.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::Escape,
            correct: "(escaped (in out))", vm: "(escaped (in out))", tw: "(escaped (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::Escape,
            correct: "(escaped (in out))", vm: "(escaped (in out))", tw: "(escaped (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::Escape,
            correct: "(escaped (in out))", vm: "(escaped (in out))", tw: "(escaped (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::Escape,
            correct: "(escaped (in out))", vm: "(escaped (in out))", tw: "(escaped (in out))",
            oracles: "chibi, gauche, guile, racket", issue: "" },

    // ---- reenter: a jump back IN ---------------------------------------
    // Both thunks run twice. Racket cannot answer these: re-entering re-executes a
    // module-level `define`, which its module system forbids — a rule about
    // modules, not about control flow.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::Reenter,
            correct: "(again (in out in out))", vm: "(again (in out in out))", tw: "(again (in out in out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::Reenter,
            correct: "((w again) (in out in out))", vm: "((w again) (in out in out))", tw: "((w again) (in out in out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::Reenter,
            correct: "(again (in out in out))", vm: "(again (in out in out))", tw: "(again (in out in out))",
            oracles: "chibi, gauche, guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::Reenter,
            correct: "((w again) (in out in out))", vm: "((w again) (in out in out))", tw: "((w again) (in out in out))",
            oracles: "chibi, gauche, guile", issue: "" },

    // ---- abort: out to a prompt ----------------------------------------
    // PR #158 fixed a `no active frame` panic on exactly one of these four:
    // the *value* form in non-tail position. Head position was never affected,
    // and the tail spelling pops its frame first and survived — which is why
    // both axes are here rather than either alone.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::Abort,
            correct: "((h ab) (in out))", vm: "((h ab) (in out))", tw: "((h ab) (in out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::Abort,
            correct: "((h ab) (in out))", vm: "((h ab) (in out))", tw: "((h ab) (in out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::Abort,
            correct: "((h ab) (in out))", vm: "((h ab) (in out))", tw: "((h ab) (in out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::Abort,
            correct: "((h ab) (in out))", vm: "((h ab) (in out))", tw: "((h ab) (in out))",
            oracles: "guile, racket", issue: "" },

    // ---- resume: invoke the composable continuation --------------------
    // Issue #160's shape: the value has to reach the hole *and* come back out.
    // The captured extent is re-entered, so the log doubles.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::Resume,
            correct: "((got resumed) (in out in out))", vm: "((got resumed) (in out in out))", tw: "((got resumed) (in out in out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::Resume,
            correct: "((w (got resumed)) (in out in out))", vm: "((w (got resumed)) (in out in out))", tw: "((w (got resumed)) (in out in out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::Resume,
            correct: "((got resumed) (in out in out))", vm: "((got resumed) (in out in out))", tw: "((got resumed) (in out in out))",
            oracles: "guile, racket", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::Resume,
            correct: "((w (got resumed)) (in out in out))", vm: "((w (got resumed)) (in out in out))", tw: "((w (got resumed)) (in out in out))",
            oracles: "guile, racket", issue: "" },

    // ---- resume, then re-enter a continuation captured in a thunk ------
    // Issue #167, fixed. It was on all four spellings — one defect no spelling
    // avoided, which is what the enumeration added to the single filed repro.
    // The resumed value was lost (`()` for `(got resumed)`) and the extent left
    // unbalanced, the last `out` never running, because `invoke_delimited` ran
    // these thunks on a nested Rust loop and the re-entry had no pc to come
    // back to. Each now runs under a `ResumeComposableInvoke` stub — *not*
    // through `step_wind_jump`, which is what fixed the abort's thunks in #165
    // and which is wrong here: see `install_thunk_handlers`.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ResumeThenReenterThunk,
            correct: "((got resumed) (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "((got resumed) (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "((got resumed) (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ResumeThenReenterThunk,
            correct: "((w (got resumed)) (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "((w (got resumed)) (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "((w (got resumed)) (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ResumeThenReenterThunk,
            correct: "((got resumed) (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "((got resumed) (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "((got resumed) (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "guile", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ResumeThenReenterThunk,
            correct: "((w (got resumed)) (in-1 in-2 out in-1 in-2 out in-2 out))", vm: "((w (got resumed)) (in-1 in-2 out in-1 in-2 out in-2 out))", tw: "((w (got resumed)) (in-1 in-2 out in-1 in-2 out in-2 out))",
            oracles: "guile", issue: "" },
    // A delimited capture carries only the handlers inside its own extent
    // (D7 on #782, #944): resumed under another handler, the body's raise
    // reaches that one, not the handler outside the capture's prompt.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ResumeUnderOtherHandler,
            correct: "((got resumed inner) (in out in out))", vm: "((got resumed inner) (in out in out))", tw: "((got resumed inner) (in out in out))",
            oracles: "racket, guile (documented semantics; not run)", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ResumeUnderOtherHandler,
            correct: "((w (got resumed inner)) (in out in out))", vm: "((w (got resumed inner)) (in out in out))", tw: "((w (got resumed inner)) (in out in out))",
            oracles: "racket, guile (documented semantics; not run)", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ResumeUnderOtherHandler,
            correct: "((got resumed inner) (in out in out))", vm: "((got resumed inner) (in out in out))", tw: "((got resumed inner) (in out in out))",
            oracles: "racket, guile (documented semantics; not run)", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ResumeUnderOtherHandler,
            correct: "((w (got resumed inner)) (in out in out))", vm: "((w (got resumed inner)) (in out in out))", tw: "((w (got resumed inner)) (in out in out))",
            oracles: "racket, guile (documented semantics; not run)", issue: "" },

    // ---- a handler and a raise after the transfer (#1200, #1201) --------
    // All sixteen answered wrong on the VM until 2026-12-23. First, out of the
    // extent to a `call/cc` in the tail of a handler's thunk: the handler went
    // on answering, `inner`.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::EscapeHandlerTail,
            correct: "((escaped outer) (in out))", vm: "((escaped outer) (in out))", tw: "((escaped outer) (in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::EscapeHandlerTail,
            correct: "((escaped outer) (in out))", vm: "((escaped outer) (in out))", tw: "((escaped outer) (in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::EscapeHandlerTail,
            correct: "((escaped outer) (in out))", vm: "((escaped outer) (in out))", tw: "((escaped outer) (in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::EscapeHandlerTail,
            correct: "((escaped outer) (in out))", vm: "((escaped outer) (in out))", tw: "((escaped outer) (in out))",
            oracles: "chibi, gauche", issue: "" },
    // The same capture, inside the body, re-entered after its thunk returned.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ReenterHandlerTail,
            correct: "((again outer) (in out in out))", vm: "((again outer) (in out in out))", tw: "((again outer) (in out in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ReenterHandlerTail,
            correct: "((w (again outer)) (in out in out))", vm: "((w (again outer)) (in out in out))", tw: "((w (again outer)) (in out in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ReenterHandlerTail,
            correct: "((again outer) (in out in out))", vm: "((again outer) (in out in out))", tw: "((again outer) (in out in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ReenterHandlerTail,
            correct: "((w (again outer)) (in out in out))", vm: "((w (again outer)) (in out in out))", tw: "((w (again outer)) (in out in out))",
            oracles: "chibi, gauche", issue: "" },
    // And a composable one, resumed: again `inner`.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::ResumeHandlerTail,
            correct: "((resumed outer) (in out in out))", vm: "((resumed outer) (in out in out))", tw: "((resumed outer) (in out in out))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::ResumeHandlerTail,
            correct: "((w (resumed outer)) (in out in out))", vm: "((w (resumed outer)) (in out in out))", tw: "((w (resumed outer)) (in out in out))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::ResumeHandlerTail,
            correct: "((resumed outer) (in out in out))", vm: "((resumed outer) (in out in out))", tw: "((resumed outer) (in out in out))",
            oracles: "racket, guile (documented semantics; not run)", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::ResumeHandlerTail,
            correct: "((w (resumed outer)) (in out in out))", vm: "((w (resumed outer)) (in out in out))", tw: "((w (resumed outer)) (in out in out))",
            oracles: "gauche", issue: "" },
    // The handler outside a prompt was gone once it had answered a raise inside
    // it: the second raise here was an uncaught error.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::RaiseInPrompt,
            correct: "(((got outer) outer) (in out))", vm: "(((got outer) outer) (in out))", tw: "(((got outer) outer) (in out))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::RaiseInPrompt,
            correct: "(((w (got outer)) outer) (in out))", vm: "(((w (got outer)) outer) (in out))", tw: "(((w (got outer)) outer) (in out))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::RaiseInPrompt,
            correct: "(((got outer) outer) (in out))", vm: "(((got outer) outer) (in out))", tw: "(((got outer) outer) (in out))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::RaiseInPrompt,
            correct: "(((w (got outer)) outer) (in out))", vm: "(((w (got outer)) outer) (in out))", tw: "(((w (got outer)) outer) (in out))",
            oracles: "gauche", issue: "" },
    // A handler that aborted was gone, in the prompt's handler and after the
    // prompt: an uncaught error.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::AbortFromHandler,
            correct: "(((h ab (outer d)) (outer c)) (in out))", vm: "(((h ab (outer d)) (outer c)) (in out))", tw: "(((h ab (outer d)) (outer c)) (in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::AbortFromHandler,
            correct: "(((h ab (outer d)) (outer c)) (in out))", vm: "(((h ab (outer d)) (outer c)) (in out))", tw: "(((h ab (outer d)) (outer c)) (in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::AbortFromHandler,
            correct: "(((h ab (outer d)) (outer c)) (in out))", vm: "(((h ab (outer d)) (outer c)) (in out))", tw: "(((h ab (outer d)) (outer c)) (in out))",
            oracles: "chibi, gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::AbortFromHandler,
            correct: "(((h ab (outer d)) (outer c)) (in out))", vm: "(((h ab (outer d)) (outer c)) (in out))", tw: "(((h ab (outer d)) (outer c)) (in out))",
            oracles: "chibi, gauche", issue: "" },
    // The after thunk found the prompt inside the extent it was leaving, and
    // the body went on: `(got (in back))`, and `out-1` a second time.
    Shape { extent: Extent::Head, position: Position::Tail, transfer: Transfer::AbortThenAbortInside,
            correct: "(no-prompt (in out-1))", vm: "(no-prompt (in out-1))", tw: "(no-prompt (in out-1))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Head, position: Position::NonTail, transfer: Transfer::AbortThenAbortInside,
            correct: "(no-prompt (in out-1))", vm: "(no-prompt (in out-1))", tw: "(no-prompt (in out-1))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::Tail, transfer: Transfer::AbortThenAbortInside,
            correct: "(no-prompt (in out-1))", vm: "(no-prompt (in out-1))", tw: "(no-prompt (in out-1))",
            oracles: "gauche", issue: "" },
    Shape { extent: Extent::Value, position: Position::NonTail, transfer: Transfer::AbortThenAbortInside,
            correct: "(no-prompt (in out-1))", vm: "(no-prompt (in out-1))", tw: "(no-prompt (in out-1))",
            oracles: "gauche", issue: "" },
];

/// Write every program out, once per oracle, **ready to run**.
///
/// Ignored by default: it asserts nothing, it exists so the table can be
/// re-*measured* rather than re-derived. The programs an oracle is fed must be
/// the programs this test runs, and the only way to guarantee that is to take
/// them from the same generator.
///
/// Each file is the program plus two things it needs to be a script: the
/// oracle's import or `#lang` line, and a `write` around the final expression,
/// which every implementation here evaluates silently otherwise. Patina's,
/// Guile's and Racket's also define `abort/k`, which hands a handler that takes
/// the continuation `(v k)`: Patina's is [`PATINA_PRELUDE`], the one
/// `shapes_score_as_recorded` runs; Guile's is `abort-to-prompt`, under a shim
/// spelling Patina's prompt API in Guile's, whose handler takes `(k v)`; and
/// Racket's is its shimmed `abort-current-continuation`, which captures the
/// continuation with `call-with-composable-continuation` and passes it as a
/// second abort value, since Racket's abort passes the values only: the shim
/// its answers were measured with, used by every prompt row as before #1029.
/// Racket's `call-with-continuation-prompt` is its own. **The program text
/// itself is never edited**: a matrix whose oracle ran a different program
/// would be measuring the transcription.
///
/// ```text
/// CONTROL_FLOW_MATRIX_DUMP=/tmp/cfm cargo test -p patina-tests \
///     --test control_flow_matrix -- --ignored dump_programs
/// for f in /tmp/cfm/chibi/*.scm;  do chibi-scheme "$f"; done
/// for f in /tmp/cfm/gauche/*.scm; do gosh -r7 "$f"; done
/// for f in /tmp/cfm/guile/*.scm;  do guile --r7rs --no-auto-compile "$f"; done
/// for f in /tmp/cfm/racket/*.rkt; do racket "$f"; done
/// ```
///
/// chibi has no tagged prompt API and Gauche only part of one, so their
/// directories hold only the shapes that do not need it and those that
/// [`Transfer::prompt_shim`] has a prelude for.
#[test]
#[ignore]
fn dump_programs() {
    /// What each oracle needs in front of the program, and the file extension
    /// its runner expects.
    const ORACLES: &[(&str, &str, &str)] = &[
        ("patina", "scm", "(import (scheme base) (scheme write))\n"),
        ("chibi", "scm", "(import (scheme base) (scheme write))\n"),
        ("gauche", "scm", "(import (scheme base) (scheme write))\n"),
        (
            "guile",
            "scm",
            "(import (scheme base) (scheme write) (ice-9 control))\n\
             (define (make-continuation-prompt-tag . n) (apply make-prompt-tag n))\n\
             (define (call-with-continuation-prompt body tag handler)\n\
             \x20 (call-with-prompt tag body (lambda (k v) (handler v k))))\n\
             (define (abort-current-continuation tag . vals) (apply abort-to-prompt tag vals))\n\
             (define abort/k abort-to-prompt)\n",
        ),
        (
            "racket",
            "rkt",
            "#lang racket/base\n\
             (require (only-in racket/base [abort-current-continuation racket:abort]))\n\
             (define (abort-current-continuation tag v)\n\
             \x20 (call-with-composable-continuation (lambda (k) (racket:abort tag v k)) tag))\n\
             (define abort/k abort-current-continuation)\n",
        ),
    ];
    let dir = std::env::var("CONTROL_FLOW_MATRIX_DUMP")
        .expect("set CONTROL_FLOW_MATRIX_DUMP to a directory");
    for (oracle, ext, prelude) in ORACLES {
        let sub = format!("{dir}/{oracle}");
        std::fs::create_dir_all(&sub).expect("create dump directory");
        for shape in MATRIX {
            // chibi and Gauche cannot express these prompts, so a file for
            // them would only fail in a way that says nothing, but for the
            // shapes that a shim lets them run.
            let shim = shape.transfer.prompt_shim(oracle);
            if shape.transfer.needs_prompts()
                && matches!(*oracle, "chibi" | "gauche")
                && shim.is_none()
            {
                continue;
            }
            let prelude = shim.unwrap_or(prelude);
            // `racket/base` has no `with-exception-handler` or
            // `raise-continuable` (its handlers are
            // `call-with-exception-handler`'s), so a program that installs a
            // handler is not Racket's text; see the header.
            if shape.transfer.installs_a_handler() && *oracle == "racket" {
                continue;
            }
            // Patina's file is what `shapes_score_as_recorded` runs, its
            // `abort/k` included.
            let code = if *oracle == "patina" {
                patina_program(shape)
            } else {
                program(shape)
            };
            let (body, last) = code
                .rsplit_once('\n')
                .expect("every program has more than one line");
            let path = format!("{sub}/{}.{ext}", shape.name().replace('/', "_"));
            std::fs::write(&path, format!("{prelude}{body}\n(write {last})(newline)\n"))
                .expect("write program");
        }
    }
}

/// Run one shape on one backend, rendering a rejection as [`ERROR`].
fn answer(code: &str, vm: bool) -> String {
    let ok = if vm {
        try_eval_program_vm(code)
    } else {
        try_eval_program_tree_walker(code)
    };
    ok.unwrap_or_else(|e| {
        let first = e.lines().next().unwrap_or("").trim();
        format!("{ERROR}: {first}")
    })
}

/// Every shape answers what the table says it answers, on both backends.
///
/// The point is that this fails in *both* directions: fixing a defect turns
/// its row red just as breaking a working shape does. A red row is never
/// "just update the table" — read which direction it moved first.
#[test]
fn shapes_score_as_recorded() {
    let mut moved = Vec::new();
    for shape in MATRIX {
        let code = patina_program(shape);
        for (backend, recorded) in [("vm", shape.vm), ("tree-walker", shape.tw)] {
            let got = answer(&code, backend == "vm");
            if got != recorded {
                moved.push(common::describe_move(
                    &shape.name(),
                    backend,
                    recorded,
                    &got,
                    shape.correct,
                    &code,
                ));
            }
        }
    }
    assert!(
        moved.is_empty(),
        "{} control-flow shape(s) no longer answer what the matrix records.\n\n{}\n\n\
         Update the row(s) in MATRIX and the count in \
         `the_defect_count_is_what_it_says`.",
        moved.len(),
        moved.join("\n\n")
    );
}

/// How many shapes each backend gets wrong, asserted as a number.
///
/// A count is what the chibi suite cannot give: it has read 1226/1226 on both
/// backends through every defect this matrix exists for. These numbers can
/// only move deliberately, and there is one **per backend** — a tree-walker
/// regression has somewhere to be recorded, rather than colliding with an
/// assertion that it always matches.
#[test]
fn the_defect_count_is_what_it_says() {
    let wrong = |pick: fn(&Shape) -> &'static str, prompts: bool| {
        MATRIX
            .iter()
            .filter(|s| s.transfer.needs_prompts() == prompts && pick(s) != s.correct)
            .map(|s| s.name())
            .collect::<Vec<_>>()
    };
    let vm: Vec<String> = wrong(|s| s.vm, true)
        .into_iter()
        .chain(wrong(|s| s.vm, false))
        .collect();
    // Zero. It was four — issue #167, one defect on all four spellings — until
    // the composable invoke's re-entry thunks became frames. A row going red
    // now is a regression on a shape the reference implementations agree
    // about, whichever direction it moved.
    assert_eq!(vm.len(), 0, "VM shapes wrong: {vm:?}");

    // The tree-walker: zero as well. Its twelve prompt rows recorded
    // `UNSUPPORTED` until 2026-09-04 — an absent feature, not a wrong answer
    // — and went red together when the API landed, as the header promised.
    let tw: Vec<String> = wrong(|s| s.tw, true)
        .into_iter()
        .chain(wrong(|s| s.tw, false))
        .collect();
    assert_eq!(tw.len(), 0, "tree-walker shapes wrong: {tw:?}");

    // Every wrong row names its issue, so the table doubles as the index from
    // defect to surface count; and every row names the implementations behind
    // its `correct` value, so no row borrows another's confidence.
    for shape in MATRIX {
        let wrong_somewhere = shape.vm != shape.correct || shape.tw != shape.correct;
        assert_eq!(
            wrong_somewhere,
            !shape.issue.is_empty(),
            "{}: `issue` must be set exactly on rows a backend gets wrong",
            shape.name()
        );
        assert!(
            !shape.oracles.is_empty(),
            "{}: every row records which implementations answer its `correct`",
            shape.name()
        );
    }
}

/// The space is a full cross product, with no row written twice.
///
/// Derived from the axis lists rather than from a literal count: the header
/// recommends adding a transfer, and against a hardcoded `2 * 2 * 5` that
/// leaves four points silently unscored — the one failure mode this test is
/// for. Naming the missing rows is the point; a bare count would say only
/// that something is off.
#[test]
fn the_matrix_is_a_complete_cross_product() {
    let mut expected: Vec<String> = Vec::new();
    for extent in EXTENTS {
        for position in POSITIONS {
            for transfer in TRANSFERS {
                expected.push(format!(
                    "{}/{}/{}",
                    extent.name(),
                    position.name(),
                    transfer.name()
                ));
            }
        }
    }
    let mut present: Vec<String> = MATRIX.iter().map(|s| s.name()).collect();
    let total = present.len();
    present.sort();
    present.dedup();
    assert_eq!(present.len(), total, "duplicate rows in MATRIX");

    let missing: Vec<&String> = expected.iter().filter(|n| !present.contains(n)).collect();
    let extra: Vec<&String> = present.iter().filter(|n| !expected.contains(n)).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "MATRIX is not the cross product of the axes.\n  missing: {missing:?}\n  extra:   {extra:?}"
    );
}
