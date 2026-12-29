;; The delimited-continuation API — `make-continuation-prompt-tag`,
;; `call-with-continuation-prompt`, `abort-current-continuation` — on both
;; backends.
;;
;; This file has no oracle, and is registered `*` on both in `DIVERGENCES.tsv`:
;; measured 2026-09-07, all three procedures are absent from chibi and from
;; Gauche's R7RS environment, so the top-level tag below kills the file before
;; its first row on either. Gauche has them in `(gauche base)`, but not
;; `call-with-composable-continuation`; run with them imported, it gives the
;; handler-protocol section's answers (its row in the register).
;; That is deliberate. `control/cps-features.scm` keeps its prompt rows out for
;; exactly this reason — rows that can never be arbitrated do not belong beside
;; rows that can — and the same applies to the rows here, which came from
;; `crates/patina-tests/tests/backend_divergence.rs` (#193). Where an answer
;; is backed by another implementation the row's comment names it: Guile
;; 3.0.11 and Racket 9.3 have the API, and were consulted by hand.
;;
;; Every row here is a **both-backend** assertion, and most used to be a
;; divergence: the tree-walker had no prompt API until 2026-09-04 (issue #169),
;; and the review of the PR that added it filed four VM defects (#176–#179),
;; all since fixed; the tree-walker's last one, an abort out of a primitive's
;; callback, closed 2026-09-10.
;;
;; The 84-shape transfer matrix behind `docs/VM_RUNTIME.md` §5.6 is
;; `control_flow_matrix.rs`, which stays Rust: it is a scoreboard, read as a
;; table. The rest of `cps_features.rs`'s prompt half moved here in #193
;; Phase 2 — the section on aborts, composable continuations and the dynamic
;; state they carry.
;;
;; Every section makes its own tag. All rows share one interpreter, and the
;; "no live prompt remains" rows below abort to a tag expecting nobody to be
;; listening — a prompt leaked by an earlier row would be found, and the
;; failure would land on the wrong row. Those rows sequence the prompt call
;; and the probe with `let*`, never as two arguments of `list`: R7RS leaves
;; argument order unspecified, and a right-to-left evaluator would run the
;; probe first and prove nothing.
;;
;; A handler receives the abort's values alone, as Racket's and SRFI 226's do
;; (#1029); until then it was called as `(handler value k)`. The rows were
;; rewritten to pass under both protocols before the switch, so that it
;; changed no expected answer: a handler an abort reaches that ignores `k`
;; takes `(v . _)`, and one that uses `k` is reached by `abort/k`, defined
;; below, which captures `k` and aborts carrying it.

(import (scheme base) (scheme write) (scheme lazy) (srfi 64))

;; The rows that need a *Rust* primitive — a frameless prompt body, a callback
;; on the tree-walker's nested trampoline — call the test driver's `member` or
;; `assoc`: the standard two are Scheme since #471, and would reach no
;; primitive at all. See the same block in `cps-features.scm`.
(cond-expand
  ((library (test from-rust))
   (import (rename (only (test from-rust) member assoc)
                   (member prim-member) (assoc prim-assoc))))
  (else (define prim-member member)
        (define prim-assoc assoc)))

;; `abort/k` aborts to `tag` so that the handler receives `(v k)`, `k` the
;; composable continuation from the abort to the prompt: captured with
;; `call-with-composable-continuation` and carried as a second abort value.
;; Until #1029 the abort delivered `k` itself, and `abort/k` was
;; `abort-current-continuation`. Each row calls it where it called the abort,
;; so the capture point stays put.
(define (abort/k tag v)
  (call-with-composable-continuation
    (lambda (k) (abort-current-continuation tag v k))
    tag))

(test-begin "prompts")

;; ── The API, on both backends (issue #169, closed 2026-09-04) ──────────────
;;
;; Until 2026-09-04 only the VM had it, and four quarantines stood in the
;; `.rs` file: two pinning the tree-walker's deliberate not-implemented error
;; (#170), one asserting that error's wording, one that `guard` could catch
;; it. They failed together the moment the API landed, which is what a
;; quarantine is designed to do, and became this.

(define t-api (make-continuation-prompt-tag 'p))

(test-equal "a prompt body's value is the call's value" 42
  (call-with-continuation-prompt (lambda () 42) t-api (lambda (v k) v)))

(test-equal "an abort reaches the prompt's handler" '(handler ab)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation t-api 'ab))
    t-api (lambda (v . _) (list 'handler v))))

;; The default tag is one tag (#957): `(default-continuation-prompt-tag)`
;; answers the same tag on every call, and a prompt installed with no tag
;; uses it, as Racket 9's reference documents ("a constant prompt tag"). Until
;; #957 each call made a new tag, and an abort to the default tag found no
;; prompt. The handler takes `(v . _)`, written so before #1029 to read the
;; value under the old protocol's `(value k)` too.
(test-equal "the default tag is the same tag on every call" #t
  (eq? (default-continuation-prompt-tag) (default-continuation-prompt-tag)))

(test-equal "an abort to the default tag reaches a prompt installed with it"
  '(handled 42)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation (default-continuation-prompt-tag) 42))
    (default-continuation-prompt-tag)
    (lambda (v . _) (list 'handled v))))

;; A prompt installed with no tag is the default tag's, so the inner prompt
;; below, not the outer, receives the abort. It has no handler either, and
;; Patina has no default handler (Racket's calls a thunk), so the abort ends
;; in an error at the inner prompt; were the inner prompt's tag a fresh one,
;; the outer handler would answer `(outer 43)`.
(test-equal "a prompt installed with no tag is the default tag's" 'inner
  (guard (e (#t 'inner))
    (call-with-continuation-prompt
      (lambda ()
        (call-with-continuation-prompt
          (lambda () (abort-current-continuation (default-continuation-prompt-tag) 43))))
      (default-continuation-prompt-tag)
      (lambda (v k) (list 'outer v)))))

;; An abort with no prompt to go to is an ordinary raised error, so a program
;; can catch it — the property the #170 error had and its replacement had to
;; keep. The VM raises `NoMatchingPrompt` through the same route as any
;; runtime error.
(test-equal "an abort with no matching prompt is catchable" '(caught #t)
  (guard (e (#t (list 'caught (error-object? e))))
    (abort-current-continuation t-api 'nowhere)))

;; Two answers the review of #175 found the backends giving differently, both
;; fixed on the side that was wrong. Extra arguments to
;; `call-with-continuation-prompt` go to the body, which is Racket's signature
;; (`proc [prompt-tag handler] arg ...`); the tree-walker rejected them with an
;; arity error and the VM dropped them, so a one-argument body was called with
;; none. And `continuation?` answers #t for a continuation whichever backend
;; captured it: the VM's were `VmContinuationRef`s then, which the predicate
;; did not know.
(test-equal "extra arguments go to the body" '(body 1 2)
  (call-with-continuation-prompt (lambda (a b) (list 'body a b)) t-api (lambda (v k) v) 1 2))

(test-equal "the handler's k is a continuation" '(#t #t)
  (call-with-continuation-prompt
    (lambda () (abort/k t-api 'x))
    t-api (lambda (v k) (list (procedure? k) (continuation? k)))))

(test-equal "so is call/cc's" '(#t #t)
  (call/cc (lambda (c) (list (procedure? c) (continuation? c)))))

;; ── Aborts and composable continuations, and the dynamic state they carry ──
;;
;; Moved from `crates/patina-tests/tests/cps_features.rs` (#193 Phase 2), the
;; last of its prompt half. These are cells of the dynamic-state matrix in
;; `docs/VM_RUNTIME.md` §5.6 — of the five components of `VmState` that belong
;; to a dynamic extent rather than to the machine, which each transfer saves,
;; restores or truncates — and each row names the external implementation its
;; answer was measured against: Racket 9.3, Guile 3.0.11, or Gauche 0.9.15's
;; `gauche.partcont`.
;;
;; The Rust tests spelled most of these as several top-level forms, some of
;; them re-entering a continuation captured by an earlier form. Here each
;; scenario is one expression and re-enters at most once, so a wrong jump
;; re-runs the row's own `let` and delivers a wrong value to the row instead
;; of re-running some earlier form and taking the rest of the file with it.
;; Where a row's *depths* matter, capture and resume still happen at depths
;; that differ, which is the property the relocation rows exist for.

;; ─ An abort out of each of the value form's thunks (measured against Racket)
;;
;; Nothing covered the *value* form of `dynamic-wind` under a prompt before
;; 2026-09-02, which is how three defects survived on the VM:
;;
;;                          fixed                        main (7e696892)
;;   body, tail position    ((handler ab) (in b1 out))   same
;;   body, non-tail         ((handler ab) (in b1 out))   panic: "no active frame"
;;   before thunk           ((handler ab) (in))          (#<unspecified> (in body out))
;;   after thunk            ((handler ab) (in body out)) (#<unspecified> (in body out))
;;
;; The body case failed only when the `dynamic-wind` was *not* in tail
;; position of the prompt body — the tail shape tail-pops the frame first and
;; happened to survive — so the non-tail spelling is the one with the signal.
;; The other two `main` rows skipped the handler *and* ran thunks the abort
;; should have prevented. All three follow from the same change as #157/#159:
;; the abort truncates to the prompt's frame depth, and the value form's
;; bookkeeping is frames rather than a Rust call the truncation walked out
;; from under. On both backends since the tree-walker's prompt API (#169).
;;
;; `dw-vf` computes its operator, so the call reaches `dynamic-wind` only as a
;; value, where it was written. `(define dw-vf dynamic-wind)` stopped doing
;; that with #442: a global holding the procedure when a call through it is
;; compiled gets head position's sequence, as the name does.

(define (vf-value procedure) procedure)
(define-syntax dw-vf
  (syntax-rules () ((_ arg ...) ((vf-value dynamic-wind) arg ...))))
(define t-vf (make-continuation-prompt-tag 'value-form))
(define (vf-probe body)
  (let ((log '()))
    ;; `let*`, not `(list (run …) (reverse log))`: argument order is
    ;; unspecified, and reading the log first is a different program.
    (let* ((r (call-with-continuation-prompt
                (lambda () (body (lambda (x) (set! log (cons x log)))))
                t-vf
                (lambda (v . _) (list 'handler v))))
           (l (reverse log)))
      (list r l))))

;; From the body: the extent was entered, so `out` still runs.
(test-equal "an abort from the value form's body runs its after thunk: tail"
  '((handler ab) (in b1 out))
  (vf-probe (lambda (note)
              (dw-vf (lambda () (note 'in))
                     (lambda () (note 'b1) (abort-current-continuation t-vf 'ab) (note 'b2))
                     (lambda () (note 'out))))))

(test-equal "an abort from the value form's body runs its after thunk: non-tail"
  '((handler ab) (in b1 out))
  (vf-probe (lambda (note)
              (list 'body-result
                    (dw-vf (lambda () (note 'in))
                           (lambda () (note 'b1) (abort-current-continuation t-vf 'ab) (note 'b2))
                           (lambda () (note 'out)))))))

;; From the before thunk: the extent is not entered until it returns, so
;; neither the body nor the after thunk runs.
(test-equal "an abort from the value form's before thunk enters nothing"
  '((handler ab) (in))
  (vf-probe (lambda (note)
              (dw-vf (lambda () (note 'in) (abort-current-continuation t-vf 'ab))
                     (lambda () (note 'body))
                     (lambda () (note 'out))))))

;; From the after thunk: everything has already run.
(test-equal "an abort from the value form's after thunk"
  '((handler ab) (in body out))
  (vf-probe (lambda (note)
              (dw-vf (lambda () (note 'in))
                     (lambda () (note 'body))
                     (lambda () (note 'out) (abort-current-continuation t-vf 'ab))))))

;; ─ The handler's composable continuation resumes its computation (Racket)
;;
;; The abort rows above deliberately never resume `k`, which is how issue
;; #160 survived. Appending the captured frames was the whole of the invoke:
;; the value went into a register named by one frame's numbering and indexed
;; against another's base, and what the resumed computation returned went to
;; the register the prompt had been going to write — in a frame the abort had
;; already unwound. Neither delivery reached anybody:
;;
;;                                  fixed               main (4624b0e8)
;;   (list 'got ␣) resumed with 10  (got 10)            ()
;;   (+ 1 ␣) resumed with 10        11                  Type error: +
;;   k invoked twice                ((got 1) (got 2))   (() ())
;;
;; Racket gives the fixed column for every row here. Its spelling differs —
;; an abort there passes only values, so the continuation is captured with
;; `call-with-composable-continuation` and carried through the abort — but
;; the programs are otherwise these. The two halves of the fix are each
;; invisible without the other, and the first row separates them: delivering
;; into the hole while leaving the captured return where it was gives
;; `main`'s answer exactly; re-pointing the return without delivering gives
;; `(handler ab resumed-to (got ()))`.

(define t-ck (make-continuation-prompt-tag 'composable))
(define (ck-probe body handler)
  (call-with-continuation-prompt body t-ck handler))

(test-equal "a handler's k resumes the computation with the value in the hole"
  '(handler ab resumed-to (got 10))
  (ck-probe (lambda () (list 'got (abort/k t-ck 'ab)))
            (lambda (v k) (list 'handler v 'resumed-to (k 10)))))

;; The delivered value is read, not merely dropped: this used to reach `+`
;; with the NULL an untouched register holds.
(test-equal "the value delivered to the hole is the value the computation reads"
  '(ab 11)
  (ck-probe (lambda () (+ 1 (abort/k t-ck 'ab)))
            (lambda (v k) (list v (k 10)))))

(test-equal "a composable continuation invoked twice runs twice" '((got 1) (got 2))
  (ck-probe (lambda () (list 'got (abort/k t-ck 'ab)))
            (lambda (v k) (let* ((a (k 1)) (b (k 2))) (list a b)))))

;; More than one frame between the prompt and the abort: the relocation has
;; to keep the appended frames' return chain pointing at each other, and only
;; its outermost frame at the invoke.
(test-equal "a capture of several frames resumes all of them"
  '(handler ab (a (b zz 10)))
  (ck-probe (lambda ()
              (list 'a ((lambda (z) (list 'b z (abort/k t-ck 'ab))) 'zz)))
            (lambda (v k) (list 'handler v (k 10)))))

;; `k` in tail position of the handler: the invoking frame is popped before
;; the append, so the resumed computation returns past it.
(test-equal "k in tail position of the handler" '(got 10)
  (ck-probe (lambda () (list 'got (abort/k t-ck 'ab)))
            (lambda (v k) (k 10))))

;; Nothing between the abort and its prompt — the abort is in tail position
;; of the body, so that frame is already popped when the capture happens —
;; makes `k` the identity. Both positions, because the tail one returns
;; through the handler's own frame.
(test-equal "an empty capture is the identity" '((ab 10) 10)
  (list (ck-probe (lambda () (abort/k t-ck 'ab))
                  (lambda (v k) (list v (k 10))))
        (ck-probe (lambda () (abort/k t-ck 'ab))
                  (lambda (v k) (k 10)))))

;; Reached through `call_any` rather than an instruction. The value form of
;; `call-with-values` runs its producer across a nested Rust boundary that
;; still owes the consumer a call, and reporting the resumed frames as a
;; continuation *escape* told it to abandon that: the two spellings of one
;; program disagreed, `(handler ())` against the head form's answer. A
;; composable continuation returns, so its invoke reports a pushed frame.
;; `(k)` with no arguments delivers a `#<values>` object exactly as
;; `(values)` would — Patina's printed spelling, compared as written.
(test-equal "call-with-values takes k as its producer in head and value form alike"
  '("(handler ((got #<values>)))" "(handler ((got #<values>)))")
  (let ((written (lambda (x)
                   (let ((port (open-output-string)))
                     (write x port)
                     (get-output-string port))))
        (cwv call-with-values))
    (list (written (ck-probe (lambda () (list 'got (abort/k t-ck 'ab)))
                             (lambda (v k) (list 'handler (call-with-values k list)))))
          (written (ck-probe (lambda () (list 'got (abort/k t-ck 'ab)))
                             (lambda (v k) (list 'handler (cwv k list))))))))

;; `k` as the exception handler itself, with *two* frames captured: the raise
;; runs the handler down to the depth it started at, which stops being
;; `frames.len() - 1` as soon as an invoke can push more than one frame.
;; Reading it after the call gave `(handler (a ()))` — the resumed
;; computation cut in half.
(test-equal "k can be the exception handler, over a capture of two frames"
  '(handler (a (b zz boom)))
  (ck-probe (lambda ()
              (list 'a ((lambda (z) (list 'b z (abort/k t-ck 'ab))) 'zz)))
            (lambda (v k)
              (list 'handler (with-exception-handler k (lambda () (raise-continuable 'boom)))))))

;; A `dynamic-wind` extent inside the captured region is entered again by the
;; invoke — composable invokes do not travel, so this happens whether or not
;; the live stack already shares the extent — and left when the resumed
;; computation returns through it.
(test-equal "an extent inside the capture is re-entered and left by the invoke"
  '((handler ab (got 10)) (in out in out))
  (let ((log '()))
    (let* ((r (ck-probe (lambda ()
                          (dynamic-wind
                            (lambda () (set! log (cons 'in log)))
                            (lambda () (list 'got (abort/k t-ck 'ab)))
                            (lambda () (set! log (cons 'out log)))))
                        (lambda (v k) (list 'handler v (k 10)))))
           (l (reverse log)))
      (list r l))))

;; ─ Transfers carry the dynamic environment (Racket; Gauche for the handlers)
;;
;; The abort was unwinding four of the five components and the delimited
;; capture was saving three:
;;
;;                                            fixed            main (62a47df9)
;;   abort uninstalls the region's handlers   ESCAPED-TO-TOP   INNER
;;   composable k carries its handler stack   (got (INNER …))  unhandled exception
;;   composable k carries an inner prompt     (outer (inner…)) no matching prompt tag
;;
;; Racket answers the abort and inner-prompt rows directly, and Gauche answers
;; the handler row through `gauche.partcont`'s `shift`/`reset` with real
;; `with-exception-handler` and `raise-continuable` — which matters, because
;; Racket's handlers *are* continuation marks, so Racket alone could not tell
;; "carries the dynamic environment" from an artifact of that representation.
;;
;; Why the boundary is a recorded depth and not a frame depth: the first
;; version of the fix inferred it, and the first two rows are the shapes that
;; killed that. A `with-exception-handler` in tail position of the prompt body
;; installs at the prompt's own frame depth, because the body frame is already
;; popped — and so does a handler whose thunk tail-calls
;; `call-with-continuation-prompt`. One is inside the prompt and must go, the
;; other encloses it and must stay, and by depth they are indistinguishable.

(define t-env (make-continuation-prompt-tag 'environment))

;; The abort leaves the extents it unwinds, so the handler installed inside
;; the prompt body must not catch a raise made from the prompt handler. The
;; enclosing handler reaches the prompt by a *tail* call, so it shares the
;; prompt's frame depth and must survive anyway.
(test-equal "an abort uninstalls the handlers of the region it abandons"
  '(ESCAPED-TO-TOP boom)
  (with-exception-handler
    (lambda (e) (list 'ESCAPED-TO-TOP e))
    (lambda ()
      (call-with-continuation-prompt
        (lambda ()
          (with-exception-handler
            (lambda (e) (list 'INNER e))
            (lambda () (list 'got (abort-current-continuation t-env 'ab)))))
        t-env
        (lambda (v . _) (raise-continuable 'boom))))))

;; The mirror shape: the enclosing handler has a depth of its own, and the
;; *inner* one shares the prompt's. Same answer, for the opposite reason —
;; the row a depth test gets wrong in whichever direction the other gets
;; right.
(test-equal "and does so when it is the inner handler that shares the prompt's depth"
  '(r (TOP boom))
  (with-exception-handler
    (lambda (e) (list 'TOP e))
    (lambda ()
      (list 'r
        (call-with-continuation-prompt
          (lambda ()
            (with-exception-handler
              (lambda (e) (list 'INNER e))
              (lambda () (list 'got (abort-current-continuation t-env 'ab)))))
          t-env
          (lambda (v . _) (raise-continuable 'boom)))))))

;; A composable continuation carries the handlers it was captured under.
;; Escaping it out of the prompt first is what makes this independent of the
;; rows above: the handler the abort used to leak has been swept before the
;; resume, so a wrong answer here cannot be rescued by a wrong answer there.
;; The two used to mask each other. And they do not outlive the resumed
;; frames: the sweep that pops any other handler pops these, because their
;; recorded depths were relocated with the frames.
(test-equal "a composable continuation carries its handlers, and only while it runs"
  '(captured (got (INNER boom)) (OUTER again))
  (let* ((k* #f)
         (captured (call-with-continuation-prompt
                     (lambda ()
                       (with-exception-handler
                         (lambda (e) (list 'INNER e))
                         (lambda ()
                           (list 'got (raise-continuable
                                        (abort/k t-env 'ab))))))
                     t-env
                     (lambda (v k) (set! k* k) 'captured)))
         (resumed (k* 'boom))
         (after (with-exception-handler
                  (lambda (e) (list 'OUTER e))
                  (lambda () (raise-continuable 'again)))))
    (list captured resumed after)))

;; And it carries a prompt established inside the captured region: the
;; resumed frames abort to a delimiter their own code set up.
(define u-env (make-continuation-prompt-tag 'environment-inner))
(test-equal "a composable continuation carries a prompt established inside it"
  '(handler ab (outer (inner-handler ab2)))
  (call-with-continuation-prompt
    (lambda ()
      (list 'outer
        (call-with-continuation-prompt
          (lambda () (list 'inner (abort/k t-env 'ab)
                                  (abort-current-continuation u-env 'ab2)))
          u-env
          (lambda (v2 . _) (list 'inner-handler v2)))))
    t-env
    (lambda (v k) (list 'handler v (k 10)))))

;; ─ A composable continuation relocates the depths it carries (Guile)
;;
;; The rows above pin the *semantics*, but every one resumes at the depths it
;; was captured at, so every relocation in the invoke cancels to zero and they
;; pass with the arithmetic deleted. These do not. A `PromptFrame` records a
;; position in **three** stacks — frames, winds, handlers — and a carried
;; prompt needs all three moved onto the live ones. Relocating only the frame
;; depth gave, in order below: an enclosing after thunk run early, handlers
;; enclosing the invoke uninstalled, and a panic. The last two rows cover the
;; abort itself: its handler truncation runs before the after thunks rather
;; than after (#162, in the one window the first fix missed), and a capture
;; whose recorded depth has outrun the live stack clamps instead of slicing.
;;
;; Guile is the oracle rather than Racket: `(ice-9 control)`'s
;; `call-with-prompt`/`abort-to-prompt` are tagged like Patina's *and* it has
;; R7RS `with-exception-handler` and `raise-continuable`, so all five programs
;; transcribe one for one. It agrees on every row. The tree-walker's carried
;; prompts record two depths rather than three (a CPS continuation is not a
;; stack) and relocate them the same way; these rows hold it to the same
;; answers.

(define t-rel (make-continuation-prompt-tag 'relocate))
(define u-rel (make-continuation-prompt-tag 'relocate-inner))
(define k-rel #f)
;; Capture a continuation whose region contains an inner prompt, so the
;; carried `PromptFrame` has depths of its own to relocate.
(define (capture-rel!)
  (call-with-continuation-prompt
    (lambda ()
      (list 'outer
        (call-with-continuation-prompt
          (lambda () (list 'inner (abort/k t-rel 'ab)
                                  (abort-current-continuation u-rel 'ab2)))
          u-rel (lambda (v2 . _) (list 'inner-handler v2)))))
    t-rel (lambda (v k) (set! k-rel k) 'captured)))

;; Resumed inside a `dynamic-wind`: the abort to the carried prompt must
;; truncate the live wind stack at *its* extent, not at the depth it recorded
;; against another stack. Unrelocated, OUT ran twice.
(test-equal "resumed inside a dynamic-wind, the carried prompt truncates at its own extent"
  '((outer (inner-handler ab2)) (IN OUT))
  (let ((log '()))
    (capture-rel!)
    (let* ((r (dynamic-wind (lambda () (set! log (cons 'IN log)))
                            (lambda () (k-rel 10))
                            (lambda () (set! log (cons 'OUT log)))))
           (l (reverse log)))
      (list r l))))

;; Resumed under a handler: the abort to the carried prompt must not
;; uninstall handlers that enclose the invoke. Unrelocated, the raise after it
;; was unhandled.
(test-equal "resumed under a handler, the carried prompt leaves it installed"
  '((outer (inner-handler ab2)) (H ping))
  (begin
    (capture-rel!)
    (with-exception-handler
      (lambda (e) (list 'H e))
      (lambda () (let ((r (k-rel 10))) (list r (raise-continuable 'ping)))))))

;; Captured inside a `dynamic-wind` and resumed outside every one: the
;; carried prompt records a wind depth the live stack cannot reach, and
;; slicing at it panicked.
(test-equal "captured inside a dynamic-wind, resumed outside it"
  '(captured (outer (inner-handler ab2)))
  (let ((captured (dynamic-wind (lambda () #f)
                                (lambda () (capture-rel!))
                                (lambda () #f))))
    (list captured (k-rel 10))))

;; A raise from an after thunk the abort itself runs. The handler installed
;; inside the region being abandoned must already be gone — the answer the
;; `call/cc` path gives for the same shape, because a jump runs each thunk
;; under its own record's handler stack.
(test-equal "an abort's after thunk does not see the handlers it abandoned"
  '((prompt-handler ab) ((TOP from-after)))
  (let ((log '()))
    (let* ((r (with-exception-handler
                (lambda (e) (set! log (cons (list 'TOP e) log)) 'top)
                (lambda ()
                  (call-with-continuation-prompt
                    (lambda ()
                      (dynamic-wind
                        (lambda () #f)
                        (lambda ()
                          (with-exception-handler
                            (lambda (e) (set! log (cons (list 'INNER e) log)) 'inner)
                            (lambda () (abort-current-continuation t-rel 'ab))))
                        (lambda () (raise-continuable 'from-after))))
                    t-rel
                    (lambda (v . _) (list 'prompt-handler v))))))
           (l (reverse log)))
      (list r l))))

;; A handler aborting to a prompt established inside its own thunk: the raise
;; has already popped the entry it is running, so the live handler stack is
;; shorter than the prompt recorded. Slicing at the recorded length panicked.
(test-equal "a handler may abort to a prompt inside its own thunk"
  '(handler (aborted x))
  (with-exception-handler
    (lambda (e) (abort-current-continuation t-rel (list 'aborted e)))
    (lambda ()
      (call-with-continuation-prompt
        (lambda () (raise-continuable 'x))
        t-rel
        (lambda (v . _) (list 'handler v))))))

;; ─ An abort's after thunks run as frames (Guile)
;;
;; A jump has run each wind thunk under its own record's handler stack, in a
;; frame of its own, since #156; the value form of `dynamic-wind` since #158.
;; The abort ran its after thunks on a nested Rust loop instead:
;;
;;                                   fixed               main (7ebfed1f)
;;   after thunk's raise, handler    (MID from-after)    (TOP from-after)
;;     captured by the record
;;   re-enter an after thunk         after-1 once,       after-1 twice,
;;                                   value kept          value lost
;;
;; It is a jump now: it travels to a continuation whose top frame calls the
;; prompt handler, because leaving every extent between here and a target is
;; what a travel *is*. A composable invoke's re-entry thunks deliberately do
;; **not** go through the travel — the next group pins why.

(define t-aft (make-continuation-prompt-tag 'after-thunks))

;; The handler sits *between* the prompt and the `dynamic-wind`, so the
;; record captured it and its after thunk must run under it. The same program
;; left by a jump instead of an abort answers MID on both backends, chibi,
;; Gauche and Guile.
(test-equal "an abort's after thunk runs under the handler its record captured"
  '((prompt-handler ab) ((MID from-after)))
  (let ((log '()))
    (let* ((r (with-exception-handler
                (lambda (e) (set! log (cons (list 'TOP e) log)) 'top)
                (lambda ()
                  (call-with-continuation-prompt
                    (lambda ()
                      (with-exception-handler
                        (lambda (e) (set! log (cons (list 'MID e) log)) 'mid)
                        (lambda ()
                          (dynamic-wind
                            (lambda () #f)
                            (lambda () (abort-current-continuation t-aft 'ab))
                            (lambda () (raise-continuable 'from-after))))))
                    t-aft
                    (lambda (v . _) (list 'prompt-handler v))))))
           (l (reverse log)))
      (list r l))))

;; Re-entering a continuation captured inside an after thunk the abort is
;; running resumes *after* the capture — after-1 once — and the abort still
;; delivers its value. On `main` the thunk restarted from the top and `r`
;; came out #<unspecified>: #157's signature, on the abort.
(test-equal "re-entering an abort's after thunk resumes it and keeps the abort's value"
  '((prompt-handler ab) (before after-1 after-2 after-2))
  (let ((k #f) (n 0) (log '()))
    (let ((r (call-with-continuation-prompt
               (lambda ()
                 (dynamic-wind (lambda () (set! log (cons 'before log)))
                               (lambda () (abort-current-continuation t-aft 'ab))
                               (lambda ()
                                 (set! log (cons 'after-1 log))
                                 (call/cc (lambda (c) (set! k c)))
                                 (set! log (cons 'after-2 log)))))
               t-aft (lambda (v . _) (list 'prompt-handler v)))))
      (if (< n 1) (begin (set! n 1) (k 'again)))
      (list r (reverse log)))))

;; Escaping *out* of an after thunk the abort is running already worked and
;; has to keep working: the travel reports the escape like any other, rather
;; than swallowing it.
(test-equal "escaping out of an abort's after thunk still escapes"
  'escaped-from-after
  (let ((esc #f))
    (let ((r (call/cc (lambda (c) (set! esc c) 'first))))
      (if (eq? r 'first)
          (call-with-continuation-prompt
            (lambda ()
              (dynamic-wind (lambda () #f)
                            (lambda () (abort-current-continuation t-aft 'ab))
                            (lambda () (esc 'escaped-from-after))))
            t-aft (lambda (v k) (list 'prompt-handler v))))
      r)))

;; ─ A composable invoke's re-entry thunks (Guile)
;;
;; They run under the **invoke site's** handler stack, which is why the
;; abort's fix does not generalise. Routing the abort through the travel is
;; right: its target *replaces* the machine, so installing the record's own
;; captured stack is exactly R7RS 6.10. A composable invoke's target would
;; *extend* the machine, and there the same call is wrong — the invoke site's
;; handlers disappear and capture-site ones whose extent is long over come
;; back. That shipped for one review cycle; under the travel the first row
;; died with `unhandled exception: boom-in` and the second answered
;; CAPTURE-SITE. The thunks *are* frames now — issue #167 gave them a stub of
;; their own — which is a different thing from routing them through the
;; travel, and the reason it is a separate mechanism.

(define t-re (make-continuation-prompt-tag 're-entry))
(define t2-re (make-continuation-prompt-tag 're-entry-outer))

;; A `guard` around the invoke must see a raise from the re-entered extent's
;; before thunk.
(test-equal "a re-entry before thunk's raise reaches the guard around the invoke"
  '(cap guarded (in out in (G boom-in)))
  (let* ((log '())
         (note (lambda (x) (set! log (cons x log))))
         (k* #f)
         (cap (call-with-continuation-prompt
                (lambda ()
                  (dynamic-wind (lambda () (note 'in) (if k* (raise 'boom-in)))
                                (lambda () (list 'got (abort/k t-re 'ab)))
                                (lambda () (note 'out))))
                t-re (lambda (v k) (set! k* k) 'cap)))
         (r (guard (e (#t (note (list 'G e)) 'guarded)) (k* 5))))
    (list cap r (reverse log))))

;; And a handler at the invoke site wins over one whose extent ended when the
;; continuation was captured.
(test-equal "a re-entry thunk runs under the invoke site's handler"
  '(cap (got 5) INVOKE-SITE)
  (let* ((k* #f)
         (seen #f)
         (cap (with-exception-handler
                (lambda (e) (set! seen 'CAPTURE-SITE) 'c)
                (lambda ()
                  (call-with-continuation-prompt
                    (lambda ()
                      (dynamic-wind (lambda () (if k* (raise-continuable 'boom-in)))
                                    (lambda () (list 'got (abort/k t-re 'ab)))
                                    (lambda () #f)))
                    t-re (lambda (v k) (set! k* k) 'cap)))))
         (r (with-exception-handler
              (lambda (e) (set! seen 'INVOKE-SITE) 'i)
              (lambda () (k* 5)))))
    (list cap r seen)))

;; Two shapes the same change fixed that `control_flow_matrix.rs`'s axes do
;; not reach — a *transfer out of* a re-entry thunk, and *nested* captured
;; extents. Guile answers both as here.
;;
;;                              fixed                      main (a18d7ae1)
;;   abort out of a re-entry    (outer esc), (in out in)   swallowed: (got 5),
;;     before thunk                                        (in out in out)
;;   nested captured extents,   (got 5), B re-entered      value lost, B never
;;     inner thunk jumps out                               re-entered
;;
;; The re-entered extent's before thunk aborts to a prompt outside the invoke.
;; The abort must win — the resumed computation never runs, and the extent it
;; was entering is left without running its after thunk, because a before
;; thunk that does not return never entered.
(test-equal "an abort out of a re-entry before thunk wins"
  '(cap (outer esc) (in out in))
  (let* ((log '())
         (note (lambda (x) (set! log (cons x log))))
         (k* #f)
         (cap (call-with-continuation-prompt
                (lambda ()
                  (dynamic-wind
                    (lambda () (note 'in) (if k* (abort-current-continuation t2-re 'esc) #f))
                    (lambda () (list 'got (abort/k t-re 'ab)))
                    (lambda () (note 'out))))
                t-re (lambda (v k) (set! k* k) 'cap)))
         (r (call-with-continuation-prompt
              (lambda () (k* 5)) t2-re (lambda (v . _) (list 'outer v)))))
    (list cap r (reverse log))))

;; Two nested captured extents, with the *outer* before thunk capturing a
;; continuation that is re-entered later. Resuming it has to finish entering
;; the inner extent too — on `main` the inner one was never re-entered and the
;; resumed value was lost.
(test-equal "re-entering nested captured extents finishes entering both"
  '(cap (got 5) (A-in1 A-in2 B-in B-out A-out A-in1 A-in2 B-in B-out A-out A-in2 B-in B-out A-out))
  (let* ((log '())
         (note (lambda (x) (set! log (cons x log))))
         (k* #f)
         (kt #f)
         (n 0)
         (cap (call-with-continuation-prompt
                (lambda ()
                  (dynamic-wind
                    (lambda () (note 'A-in1) (call/cc (lambda (c) (set! kt c))) (note 'A-in2))
                    (lambda () (dynamic-wind (lambda () (note 'B-in))
                                             (lambda () (list 'got (abort/k t-re 'ab)))
                                             (lambda () (note 'B-out))))
                    (lambda () (note 'A-out))))
                t-re (lambda (v k) (set! k* k) 'cap))))
    (let ((r (k* 5)))
      (when (< n 1) (set! n 1) (kt 'again))
      (list cap r (reverse log)))))

;; ─ The remainder of a raise is a frame (issue #178; Guile)
;;
;; So a continuation captured inside the handler carries it. The rows that
;; changed when this landed are elsewhere in this file and in
;; `cps-features.scm`; what is here is the property none of them pins: **when
;; the reinstated handler goes away again.** R7RS 6.11 puts it back for the
;; rest of the thunk's extent, so a replay of that debt has to end where the
;; replayed region does — otherwise a handler answers a raise long after its
;; `with-exception-handler` returned, and which one answers depends on frame
;; counts nobody wrote down. Since #922 there is nothing to put back: a raise
;; leaves its handler where it is, and marks it as running until its frame
;; returns. A delimited capture takes the handlers and marks made inside its
;; prompt, so a handler from outside does not come along, running or not.
;;
;; Finding programs that can see this is most of the work, and the ones that
;; cannot are worth naming, because each looks like it tests the property:
;; `(raise-continuable (abort-current-continuation …))` captures at the abort,
;; which runs first, so no raise frame is in the region; resuming at the
;; capture's depth makes every relocation cancel; a `guard` around the later
;; raise installs its own handler on top and answers either way; and invoking
;; the continuation twice while reading only the two values cannot tell a
;; handler pushed per invoke and never popped. The trailing raise in each row
;; is what makes it bite.

;; `k*` resumes a body whose handler aborted, with `nest` frames between the
;; `with-exception-handler` and the prompt. INSIDE puts the handler within
;; the captured region, OUTSIDE beyond the region's floor — the case whose
;; depth no region contains. Each call builds its own tag and continuation.
(define (raise-remainder nest inside use)
  (let* ((t (make-continuation-prompt-tag 'raise-remainder))
         (k* #f)
         (handler (lambda (e) (if (eq? e 'rc)
                                  (abort/k t 'ab)
                                  (list 'INNER e))))
         (nested (lambda (n thunk)
                   (let loop ((n n))
                     (if (= n 0) (thunk) (list 'L (loop (- n 1)))))))
         (body (lambda ()
                 (call-with-continuation-prompt
                   (lambda () (list 'body (raise-continuable 'rc)))
                   t (lambda (v k) (set! k* k) 'cap))))
         (cap (if inside
                  (call-with-continuation-prompt
                    (lambda () (with-exception-handler handler
                                 (lambda () (list 'body (raise-continuable 'rc)))))
                    t (lambda (v k) (set! k* k) 'cap))
                  (with-exception-handler handler (lambda () (nested nest body))))))
    (use k* nested)))

;; The handler is installed *inside* the prompt, so the region contains its
;; extent. Resuming replays the re-push; once the resumed body has returned,
;; the next raise must reach OUTER. Nesting the resume puts the replay at a
;; depth the capture never saw.
(test-equal "a replayed handler goes away with the region that replayed it"
  '(L (L (L (L (L (L ((body resumed) (OUTER after))))))))
  (raise-remainder 0 #t
    (lambda (k* nested)
      (with-exception-handler (lambda (e) (list 'OUTER e))
        (lambda ()
          (nested 6 (lambda ()
                      (let ((r (k* 'resumed))) (list r (raise-continuable 'after))))))))))

;; The handler is installed *outside* the prompt, so its own depth names a
;; frame below anything the region owns. Reinstating there on a replay put
;; the entry where nothing sweeps it, and the answer flipped to INNER as soon
;; as one frame separated the handler from the prompt — the VM was right at 0
;; and wrong from 1, the tree-walker wrong at every count. Guile answers OUTER
;; throughout.
(test-equal "a handler outside the region is not reinstated by a replay, at any depth"
  '(((body resumed) (OUTER after)) ((body resumed) (OUTER after))
    ((body resumed) (OUTER after)) ((body resumed) (OUTER after))
    ((body resumed) (OUTER after)))
  (map (lambda (n)
         (raise-remainder n #f
           (lambda (k* nested)
             (with-exception-handler (lambda (e) (list 'OUTER e))
               (lambda () (let ((r (k* 'resumed))) (list r (raise-continuable 'after))))))))
       '(0 1 2 5 20)))

;; Nor for the rest of the region. It was installed outside the prompt, so it is
;; not in the continuation, whether it was running at the capture or not; the
;; rows `resume+outer-handler` of `control_flow_matrix.rs` have the case where it
;; was not. Until #1212 both backends brought it along here. By its source
;; Racket, whose handler is a mark on the frame that installed it, answers as
;; here; no reference was run for it.
(test-equal "nor does it answer the rest of the region's raises"
  '(cap ((body resumed (OUTER rc2)) (OUTER after)))
  (let* ((t (make-continuation-prompt-tag 'raise-remainder))
         (k* #f)
         (cap (with-exception-handler
                (lambda (e) (if (eq? e 'rc) (abort/k t 'ab) (list 'INNER e)))
                (lambda ()
                  (car (list
                    (call-with-continuation-prompt
                      (lambda ()
                        (let* ((a (raise-continuable 'rc)) (b (raise-continuable 'rc2)))
                          (list 'body a b)))
                      t (lambda (v k) (set! k* k) 'cap))))))))
    (list cap
          (with-exception-handler (lambda (e) (list 'OUTER e))
            (lambda () (let ((r (k* 'resumed))) (list r (raise-continuable 'after))))))))

;; Invoking the same continuation twice reinstalls once per resumption and
;; leaves nothing behind: the trailing raise reaches OUTER, which it would not
;; if the two re-pushes had accumulated.
(test-equal "two resumptions reinstall once each and leave nothing behind"
  '((body one) (body two) (OUTER after))
  (raise-remainder 0 #t
    (lambda (k* nested)
      (with-exception-handler (lambda (e) (list 'OUTER e))
        (lambda () (let* ((a (k* 'one)) (b (k* 'two)))
                     (list a b (raise-continuable 'after))))))))

;; The same with two raises in the region, the first handler having raised to
;; a second. Both are owed back at its floor.
(define (replay-under-outer handlers)
  (let* ((t (make-continuation-prompt-tag 'raise-remainder))
         (k* #f)
         (cap (handlers t
                (lambda ()
                  (list 'L (call-with-continuation-prompt
                             (lambda () (list 'body (raise-continuable 'rc)))
                             t (lambda (v k) (set! k* k) 'cap)))))))
    (with-exception-handler (lambda (e) (list 'OUTER e))
      (lambda () (let ((r (k* 'resumed))) (list r (raise-continuable 'after)))))))

(test-equal "nor are the two handlers of nested raises"
  '((body (first (second resumed))) (OUTER after))
  (replay-under-outer
    (lambda (t thunk)
      (with-exception-handler
        (lambda (e) (if (eq? e 'again) (list 'second (abort/k t 'ab)) (list 'INNER2 e)))
        (lambda ()
          (with-exception-handler
            (lambda (e) (if (eq? e 'rc) (list 'first (raise-continuable 'again)) (list 'INNER1 e)))
            thunk))))))

;; Here the running handler has installed one of its own. Both backends told what
;; is the region's by a count of the handlers until #1212, and the running one
;; was off the stack, so the count was right and the handler in that place was
;; not: on the tree-walker the resumed region took OUTER with it and left INNER.
(test-equal "nor is one whose body had installed another"
  '((body (own resumed)) (OUTER after))
  (replay-under-outer
    (lambda (t thunk)
      (with-exception-handler
        (lambda (e)
          (if (eq? e 'rc)
              (with-exception-handler (lambda (e) (list 'OWN e))
                (lambda () (list 'own (abort/k t 'ab))))
              (list 'INNER e)))
        thunk))))

;; What the running handler installed is inside the region, so it goes with the
;; capture and answers there. Gauche 0.9.15, with `reset` and `call/pc` from
;; `(gauche partcont)`, answers `in` with `own` too; both backends counted it as
;; the prompt's and left it out until #1212 was fixed.
(test-equal "and the one it installed is the region's own"
  '(((region (body (own in))) (invoker after)))
  (let* ((t (make-continuation-prompt-tag 'raise-own))
         (saved #f)
         (first (with-exception-handler
                  (lambda (e)
                    (if (eq? e 'start)
                        (with-exception-handler (lambda (e) (list 'own e))
                          (lambda ()
                            (call-with-composable-continuation (lambda (k) (set! saved k)) t)
                            (list 'body (raise-continuable 'in))))
                        (list 'first e)))
                  (lambda ()
                    (list (call-with-continuation-prompt
                            (lambda () (list 'region (raise-continuable 'start))) t))))))
    (with-exception-handler (lambda (e) (list 'invoker e))
      (lambda ()
        (list (let ((v (saved #f))) (list v (raise-continuable 'after))))))))

;; The region carries prompts. A second raise in a replay goes to the same handler
;; as the first, which is inside the region, and what is captured while it runs,
;; up to the prompt carried, is without it again. The nesting gives the first run
;; more frames than the replays have.
(test-equal "nor by a capture made in a replay of such a region"
  '((((o r1) (b r2)) (OUTER after)))
  (let* ((t (make-continuation-prompt-tag 'outer))
         (u (make-continuation-prompt-tag 'inner))
         (k1 #f)
         (k2 #f)
         (first
           (letrec ((nest (lambda (n f) (if (= n 0) (f) (list (nest (- n 1) f))))))
             (nest 8
               (lambda ()
                 (call-with-continuation-prompt
                   (lambda ()
                     (with-exception-handler
                       (lambda (e)
                         (cond ((eq? e 'a)
                                (with-exception-handler (lambda (e) (list 'own e))
                                  (lambda ()
                                    (list 'o (call-with-composable-continuation
                                               (lambda (k) (set! k1 k) 'one) t)))))
                               ((eq? e 'b)
                                (list 'b (call-with-composable-continuation
                                           (lambda (k) (set! k2 k) 'two) u)))
                               (else (list 'h e))))
                       (lambda ()
                         (list 'L (call-with-continuation-prompt
                                    (lambda ()
                                      (let* ((x (raise-continuable 'a)) (y (raise-continuable 'b)))
                                        (list x y)))
                                    u)))))
                   t)))))
         (second (with-exception-handler (lambda (e) (list 'other e))
                   (lambda () (list (k1 'r1))))))
    (with-exception-handler (lambda (e) (list 'OUTER e))
      (lambda ()
        (list (let* ((v (k2 'r2)) (w (raise-continuable 'after))) (list v w)))))))

;; And an abort to the prompt carried leaves the running handler's extent, so
;; what that installed does not answer for the prompt's handler: in the first run
;; the handler that ran does, which is installed there (#922).
(test-equal "nor does it answer once an abort has left it, in a replay either"
  '(((L (ab one (h in-ab)))) (((L (ab r1 (OUTER in-ab))) (OUTER after))))
  (let* ((t (make-continuation-prompt-tag 'outer))
         (u (make-continuation-prompt-tag 'inner))
         (saved #f)
         (first (with-exception-handler
                  (lambda (e)
                    (if (eq? e 'a)
                        (with-exception-handler (lambda (e) (list 'own e))
                          (lambda ()
                            (list (let ((v (call-with-composable-continuation
                                             (lambda (k) (set! saved k) 'one) t)))
                                    (abort-current-continuation u v)))))
                        (list 'h e)))
                  (lambda ()
                    (list (call-with-continuation-prompt
                            (lambda ()
                              (list 'L (call-with-continuation-prompt
                                         (lambda () (list 'body (raise-continuable 'a)))
                                         u (lambda (x)
                                             (list 'ab x (raise-continuable 'in-ab))))))
                            t))))))
    (list first
      (with-exception-handler (lambda (e) (list 'OUTER e))
        (lambda ()
          (list (let* ((v (saved 'r1)) (w (raise-continuable 'after))) (list v w))))))))

;; A replay captured again, to a prompt it carries. The handler is inside the
;; first region and outside the second.
(test-equal "nor by a replay of part of a replay"
  '(cap1 (L cap2) ((body (h 1 2)) (OUTER after)))
  (let* ((outer (make-continuation-prompt-tag 'outer))
         (inner (make-continuation-prompt-tag 'inner))
         (k1 #f)
         (k2 #f)
         (cap1 (call-with-continuation-prompt
                 (lambda ()
                   (with-exception-handler
                     (lambda (e)
                       (if (eq? e 'rc)
                           (let* ((a (abort/k outer 'one)) (b (abort/k inner 'two))) (list 'h a b))
                           (list 'INNER e)))
                     (lambda ()
                       (list 'L (call-with-continuation-prompt
                                  (lambda () (list 'body (raise-continuable 'rc)))
                                  inner (lambda (v k) (set! k2 k) 'cap2))))))
                 outer (lambda (v k) (set! k1 k) 'cap1)))
         (cap2 (k1 1)))
    (list cap1 cap2
          (with-exception-handler (lambda (e) (list 'OUTER e))
            (lambda () (let ((r (k2 2))) (list r (raise-continuable 'after))))))))

;; ─ …and where the raise happened, the handler outlives the prompt (issue #1201)
;;
;; The other half of the property. The handler is installed outside the prompt
;; and its thunk goes on after the prompt's body has returned, so the next
;; raise is its own too. Until 2026-12-23 the VM put it back at the innermost
;; prompt's depth here as well, and it went with the prompt: each row answered
;; `lost`, but for the last, and for five whose comments say what they did. The
;; tree-walker answered them all.
;; `control_flow_matrix.rs` has the plain shape, its `raise-in-prompt` rows.
;; Gauche 0.9.15, with `reset` from `(gauche partcont)` for the prompt, gives
;; the same answers except where a comment says otherwise.

(define t-1201 (make-continuation-prompt-tag 'p))
(define u-1201 (make-continuation-prompt-tag 'q))

;; Runs `thunk` under `handler`, and answers `lost` where a raise finds it
;; gone: a number raised to nobody would end the file in SRFI 64's own
;; handler instead of failing the row.
(define (or-lost handler thunk)
  (guard (e (#t (list 'lost e))) (with-exception-handler handler thunk)))

(test-equal "a handler outside two prompts outlives both" '((((h 1)) (h 2)) (h 3))
  (or-lost (lambda (e) (list 'h e))
    (lambda ()
      (let* ((a (call-with-continuation-prompt
                  (lambda ()
                    (let ((x (call-with-continuation-prompt
                               (lambda () (list (raise-continuable 1))) u-1201)))
                      (list x (raise-continuable 2))))
                  t-1201))
             (b (raise-continuable 3)))
        (list a b)))))

(test-equal "…also where the raise is the tail of the prompt's body" '((h 1) (h 2))
  (or-lost (lambda (e) (list 'h e))
    (lambda ()
      (let* ((a (call-with-continuation-prompt (lambda () (raise-continuable 1)) t-1201))
             (b (raise-continuable 2)))
        (list a b)))))

;; `guard` raises again, with `raise-continuable`, what its clauses decline.
(test-equal "…where a guard inside the prompt declined it first" '(((h 1)) (h 2))
  (or-lost (lambda (e) (list 'h e))
    (lambda ()
      (let* ((a (call-with-continuation-prompt
                  (lambda () (list (guard (e ((string? e) 'str)) (raise-continuable 1))))
                  t-1201))
             (b (raise-continuable 2)))
        (list a b)))))

;; A full continuation captured in the handler carries the raise's frame with
;; the whole stack below it, so the entry keeps its own depth: left through at
;; once, and then re-entered when the prompt has returned. The second is the
;; one Gauche does not answer, its `reset` refusing the return.
(test-equal "…where the handler left through a continuation of its own"
  '((((h 1)) (h 2)) ((again) (h 2) (h 3)))
  (list
    (or-lost
      (lambda (e) (call/cc (lambda (k) (list 'x (k (list 'h e))))))
      (lambda ()
        (let* ((a (call-with-continuation-prompt (lambda () (list (raise-continuable 1))) t-1201))
               (b (raise-continuable 2)))
          (list a b))))
    (let ((saved #f) (n 0))
      (or-lost
        (lambda (e) (call/cc (lambda (k) (if (eqv? e 1) (set! saved k)) (list 'h e))))
        (lambda ()
          (let* ((a (call-with-continuation-prompt (lambda () (list (raise-continuable 1))) t-1201))
                 (b (raise-continuable 2)))
            (set! n (+ n 1))
            (if (= n 1) (saved 'again) (list a b (raise-continuable 3)))))))))

;; Where this defect and #1200 met: the body ends in a tail `call/cc`, whose
;; arrival closes the handlers that are finished. The old VM closed none, so it
;; answered the first and the third row right by accident, and the cure for
;; #1200 alone takes this handler there, at the prompt's depth as it was. In the
;; second row the body has a handler of its own, finished there: it goes, where
;; the old VM let it answer, and the outer one stays. In the third the outer
;; one's thunk is left in the same way, and it goes too.
(test-equal "…where the body then left through a continuation of its own" '((h 1) (h 2))
  (or-lost (lambda (e) (list 'h e))
    (lambda ()
      (let* ((a (call-with-continuation-prompt
                  (lambda () (let ((x (raise-continuable 1))) (call/cc (lambda (k) (k x)))))
                  t-1201))
             (b (raise-continuable 2)))
        (list a b)))))

(test-equal "…and took a handler of its own along" '(((h 1) (in 2)) (h 3))
  (or-lost (lambda (e) (list 'h e))
    (lambda ()
      (let* ((a (call-with-continuation-prompt
                  (lambda ()
                    (let ((x (raise-continuable 1)))
                      (with-exception-handler (lambda (e) (list 'in e))
                        (lambda ()
                          (let ((y (raise-continuable 2))) (call/cc (lambda (k) (k (list x y)))))))))
                  t-1201))
             (b (raise-continuable 3)))
        (list a b)))))

(test-equal "…until its own thunk is left so" '((((h 1) (h 2)) (outer 3)))
  (with-exception-handler (lambda (e) (list 'outer e))
    (lambda ()
      (list
        (let* ((v (with-exception-handler (lambda (e) (list 'h e))
                    (lambda ()
                      (let* ((a (call-with-continuation-prompt
                                  (lambda ()
                                    (let ((x (raise-continuable 1))) (call/cc (lambda (k) (k x)))))
                                  t-1201))
                             (b (raise-continuable 2)))
                        (call/cc (lambda (k) (k (list a b))))))))
               (r (raise-continuable 3)))
          (list v r))))))

;; Both halves at once: the handler is inside the region captured to the outer
;; prompt and outside the inner prompt that region carries. A replay puts it
;; back where its own copy of the handler's thunk goes on. Gauche cannot say
;; this one: its `reset` has no tags. (`or-lost` would not do: its `guard`,
;; left from a replay, goes back to the first run.)
(test-equal "…and in a replay that holds the handler's own thunk"
  '((o (((h 1)) (h 2))) ((o ((resumed) (h 2))) (other 3)))
  (let* ((saved #f)
         (first (call-with-continuation-prompt
                  (lambda ()
                    (list 'o
                      (with-exception-handler (lambda (e) (list 'lost e))
                        (lambda ()
                          (car (list
                            (with-exception-handler
                              (lambda (e)
                                (call-with-composable-continuation
                                  (lambda (k) (if (not saved) (set! saved k)) (list 'h e))
                                  t-1201))
                              (lambda ()
                                (let* ((a (call-with-continuation-prompt
                                            (lambda () (list (raise-continuable 1))) u-1201))
                                       (b (raise-continuable 2)))
                                  (list a b))))))))))
                  t-1201))
         (second (with-exception-handler (lambda (e) (list 'other e))
                   (lambda ()
                     (let* ((a (call-with-continuation-prompt (lambda () (saved 'resumed)) t-1201))
                            (b (raise-continuable 3)))
                       (list a b))))))
    (list first second)))

;; The same in an after thunk that a jump runs, `leave`'s. Its handlers are those
;; of its `dynamic-wind` call, not what is live where the jump is made. The old
;; VM answered `outer` for the second raise.
(define (raises-in-an-after-thunk leave)
  (let ((seen #f))
    (or-lost (lambda (e) (list 'outer e))
      (lambda ()
        (list (call/cc
          (lambda (k)
            (with-exception-handler (lambda (e) (if (eq? e 'go) (k #f) (list 'h e)))
              (lambda ()
                (list (dynamic-wind
                        (lambda () #f)
                        (lambda () (list (leave k)))
                        (lambda ()
                          (let* ((a (call-with-continuation-prompt
                                      (lambda () (list (raise-continuable 1))) t-1201))
                                 (b (raise-continuable 2)))
                            (set! seen (list a b)))))))))))))
    seen))

(test-equal "…also in an after thunk that a jump runs" '(((h 1)) (h 2))
  (raises-in-an-after-thunk (lambda (k) (k #f))))

;; Where the handler itself jumps, it is the running one, and it is not in the
;; thunk (#922).
(test-equal "…and where the handler made the jump" '(((h 1)) (h 2))
  (raises-in-an-after-thunk (lambda (k) (raise-continuable 'go))))

;; The handler's thunk ends in a prompt, and once the body has aborted in that
;; prompt's own handler, whose raises are the thunk's as well. (Gauche answers so
;; with the procedures from `(gauche base)`.)
(test-equal "…and in the handler of a prompt that ends its thunk" '(((h 1)) (h 2))
  (or-lost (lambda (e) (list 'h e))
    (lambda ()
      (call-with-continuation-prompt (lambda () (abort-current-continuation t-1201 'x)) t-1201
        (lambda (x)
          (let* ((a (call-with-continuation-prompt (lambda () (list (raise-continuable 1))) u-1201))
                 (b (raise-continuable 2)))
            (list a b)))))))

;; The control: the prompt is the tail of the handler's thunk, so the thunk
;; is over when the prompt is, and the handler with it.
(test-equal "a handler whose thunk ends in the prompt goes with it"
  '((((inner 1) (inner 2)) (outer 3)))
  (with-exception-handler (lambda (e) (list 'outer e))
    (lambda ()
      (let ((test (lambda ()
              (let* ((v (with-exception-handler (lambda (e) (list 'inner e))
                          (lambda ()
                            (call-with-continuation-prompt
                              (lambda ()
                                (let* ((a (raise-continuable 1)) (b (raise-continuable 2))) (list a b)))
                              t-1201))))
                     (r (raise-continuable 3)))
                (list v r)))))
        (list (test))))))

;; ─ An abort lands with its prompt's own handlers (#1201, #922)
;;
;; They are what was in effect where the prompt was made, whatever is in effect
;; where the abort is made. A wind thunk that a jump runs has the handlers of its
;; `dynamic-wind` call. A handler runs with itself taken off, and may have
;; installed another. Until #922 both backends kept a *count* of handlers in the
;; prompt, and an abort kept that many of the ones there were: a handler that
;; aborted stayed off, inside its own extent, and one that did not belong there
;; could take its place, for good.
;;
;; Each raise is owed to the handler of the thunk it is made in: 1 in the
;; prompt's handler, 2 after the prompt in the same thunk, 3 after that thunk.
;; Gauche 0.9.15, with the three procedures from `(gauche base)` and each row in
;; a process of its own, answers as here (all run again 2026-12-28), except in
;; the rows with a composable continuation, for which it has no procedure, and
;; in two that say so.

(define t-kept (make-continuation-prompt-tag 'kept))
(define u-kept (make-continuation-prompt-tag 'kept-too))

(define (under n f) (if (= n 0) (f) (car (list (under (- n 1) f)))))

;; Resumes, `site` frames deep, a continuation made `made` frames deep. `make`
;; answers it, and once it is resumed something in it aborts to `t-kept`.
(define (abort-and-raise make made site)
  (let ((handler (lambda (e) (list 'h e))))
    (or-lost (lambda (e) (list 'outer e))
      (lambda ()
        (let* ((k (under made (lambda () (make handler))))
               (in (under site
                     (lambda ()
                       (with-exception-handler handler
                         (lambda ()
                           (let* ((a (call-with-continuation-prompt (lambda () (list (k 'resumed)))
                                       t-kept (lambda (x) (list x (raise-continuable 1)))))
                                  (b (raise-continuable 2)))
                             (list a b)))))))
               (after (raise-continuable 3)))
          (list in after))))))

;; A before thunk that a full continuation's re-entry runs.
(define (left-before in-thunk)
  (lambda (handler)
    (let ((armed #f))
      (with-exception-handler handler
        (lambda ()
          (let ((k (dynamic-wind
                     (lambda () (if armed (begin (in-thunk) (abort-current-continuation t-kept 'x))))
                     (lambda () (call/cc (lambda (k) k)))
                     (lambda () #f))))
            (set! armed #t)
            k))))))

(define (raises-to-a-thunks-handler)
  (raise-continuable 0))

;; The answers with the continuation made deeper than it is resumed, about as
;; deep, and less deep.
(define (at-three-depths make)
  (map (lambda (made site) (abort-and-raise make made site)) '(9 3 0) '(0 3 9)))

(test-equal "an abort out of a before thunk that a jump runs keeps the handler"
  '((x (h 1)) (x (h 1)) (x (h 1)))
  (map caar (at-three-depths (left-before (lambda () #f)))))

(test-equal "…also once the thunk has raised to it"
  '((x (h 1)) (x (h 1)) (x (h 1)))
  (map caar (at-three-depths (left-before raises-to-a-thunks-handler))))

;; The same where a running handler makes the jump.
(test-equal "…and it does not outlive its thunk where a running handler jumped"
  '(((x (h 2)) (outer 3)) ((x (h 2)) (outer 3)) ((x (h 2)) (outer 3)))
  (map
    (lambda (made site)
      (let* ((k #f)
             (armed #f)
             (handler (lambda (e) (if (eq? e 'go) (k #f) (list 'h e))))
             (before (lambda ()
                       (if armed
                           (begin (raise-continuable 0) (abort-current-continuation t-kept 'x)))))
             (in-thunk (lambda ()
                         (let* ((a (call-with-continuation-prompt
                                     (lambda () (list (raise-continuable 'go)))
                                     t-kept (lambda (x) (call/cc (lambda (q) (q x))))))
                                (b (raise-continuable 2)))
                           (list a b)))))
        (or-lost (lambda (e) (list 'outer e))
          (lambda ()
            (under made
              (lambda ()
                (with-exception-handler handler
                  (lambda ()
                    (list (dynamic-wind before
                            (lambda () (call/cc (lambda (c) (set! k c))))
                            (lambda () #f)))))))
            (set! armed #t)
            (under site
              (lambda ()
                (let* ((in (car (list (with-exception-handler handler in-thunk))))
                       (after (raise-continuable 3)))
                  (list in after))))))))
    '(0 3 9) '(9 3 0)))

;; The extent has another procedure above the program's handler, nine frames up,
;; where the prompt was made under that handler twice. An abort that kept two of
;; the thunk's had this one for the second.
(test-equal "…and one that only the thunk has does not take the place of the prompt's"
  '((x) (h 2))
  (let ((handler (lambda (e) (list 'h e))))
    (define (under-handler f)
      (with-exception-handler handler (lambda () (car (list (f))))))
    (or-lost (lambda (e) (list 'outer e))
      (lambda ()
        (let ((k (under-handler
                   (lambda ()
                     (under 9
                       (lambda ()
                         ((left-before (lambda () #f)) (lambda (e) (list 'other e)))))))))
          (under-handler
            (lambda ()
              (under-handler
                (lambda ()
                  (let* ((a (call-with-continuation-prompt (lambda () (list (k 'resumed)))
                              t-kept (lambda (x) (list x))))
                         (b (raise-continuable 2)))
                    (list a b)))))))))))

;; An after thunk, of an extent a composable continuation brought along.
(define (left-after handler)
  (let ((saved #f) (armed #f))
    (with-exception-handler handler
      (lambda ()
        (list (call-with-continuation-prompt
                (lambda ()
                  (dynamic-wind
                    (lambda () #f)
                    (lambda ()
                      (call-with-composable-continuation (lambda (k) (set! saved k)) u-kept)
                      (if armed (abort-current-continuation t-kept 'body)))
                    (lambda () (if armed (abort-current-continuation t-kept 'x)))))
                u-kept))))
    (set! armed #t)
    saved))

(test-equal "an abort out of a resumed extent's after thunk keeps the handler"
  '((x (h 1)) (x (h 1)) (x (h 1)))
  (map caar (at-three-depths left-after)))

(test-equal "…for as long as the prompt's own would have stayed"
  (let ((right '(((x (h 1)) (h 2)) (outer 3))))
    (make-list 3 (make-list 3 right)))
  (map at-three-depths
       (list (left-before (lambda () #f)) (left-before raises-to-a-thunks-handler) left-after)))

;; The running handler installs the program's one handler again. In the second
;; the prompt's own handler leaves through a continuation, with no return.
(define (again-and-abort e)
  (if (eq? e 'go)
      (with-exception-handler again-and-abort (lambda () (abort-current-continuation t-kept 'x)))
      (list 'h e)))

(test-equal "an abort out of a handler that installed itself keeps it"
  '((x (h 1)) (x (h 2)))
  (list
    (or-lost again-and-abort
      (lambda ()
        (car (list (call-with-continuation-prompt (lambda () (list (raise-continuable 'go)))
                     t-kept (lambda (x) (list x (raise-continuable 1))))))))
    (or-lost again-and-abort
      (lambda ()
        (let* ((a (call-with-continuation-prompt (lambda () (list (raise-continuable 'go)))
                    t-kept (lambda (x) (call/cc (lambda (k) (k x))))))
               (b (raise-continuable 2)))
          (list a b))))))

;; The program's handler can also be lost to an abort inside the prompt's body, and
;; installed again at the depth where the next one lands: by the handler of a
;; prompt nested there, or by the body in its tail. It then has the place of one
;; from further down, and is not over when the prompt's handler is, as one that
;; ended in the prompt would be. In the last, one did, and that place is taken too.
(define (to-u e)
  (case e
    ((go) (abort-current-continuation u-kept 'x))
    ((go-by) (raise-continuable 'go))
    (else (list 'h e))))
(define (lose-by e then)
  (call-with-continuation-prompt (lambda () (list (raise-continuable e))) u-kept then))
(define (install-and-abort n)
  (if (= n 0)
      (abort-current-continuation t-kept 'y)
      (with-exception-handler to-u (lambda () (install-and-abort (- n 1))))))
(define (and-raise f) (let* ((a (f)) (b (raise-continuable 1))) (list a b)))
(define (kept-where-it-lands within body)
  (or-lost to-u
    (lambda ()
      (and-raise
        (lambda ()
          (within
            (lambda ()
              (call-with-continuation-prompt body
                t-kept (lambda (x) (call/cc (lambda (k) (k x))))))))))))

(test-equal "…also one installed where the abort lands" '((y (h 1)) (y (h 1)) (y (h 1)))
  (list
    (kept-where-it-lands (lambda (f) (f))
      (lambda () (lose-by 'go (lambda (x) (install-and-abort 1)))))
    (kept-where-it-lands (lambda (f) (f))
      (lambda () (lose-by 'go (lambda (x) x)) (install-and-abort 1)))
    (kept-where-it-lands (lambda (f) (with-exception-handler to-u f))
      (lambda () (lose-by 'go-by (lambda (x) (install-and-abort 2)))))))

;; A prompt that a composable continuation brings along is then under the handlers of
;; the place where that one is resumed. Here the capture is made where the prompt
;; ends a handler's thunk, and is resumed where it ends none. In the second an
;; abort out of that handler came before the capture.
(define s-kept (make-continuation-prompt-tag 'kept-outside))
(define (resumed-in-a-prompt region site)
  (let ((saved #f))
    (define (once-resumed)
      (call-with-continuation-prompt
        (lambda ()
          (when (call-with-composable-continuation (lambda (k) (set! saved k) #f) s-kept)
            (lose-by 'go (lambda (x) x))
            (install-and-abort 1)))
        t-kept (lambda (x) (call/cc (lambda (k) (k x))))))
    (or-lost to-u
      (lambda () (call-with-continuation-prompt (lambda () (region once-resumed)) s-kept)))
    (or-lost to-u (lambda () (site (lambda () (saved #t)))))))

(test-equal "…also in a prompt of a composable continuation" '(y (h 1))
  (resumed-in-a-prompt (lambda (f) (f)) and-raise))
(test-equal "…where the capture has left a handler out" '(y (h 1))
  (resumed-in-a-prompt
    (lambda (f)
      (lose-by 'go (lambda (x) x))
      (and-raise (lambda () (with-exception-handler to-u f))))
    (lambda (f) (f))))

;; A wind thunk is captured in, and the handler it runs under is brought along to
;; where it is not installed. It goes with the region.
(test-equal "…and one brought along from a wind thunk is not there for good" '((x) (outer 2))
  (let* ((saved #f)
         (in-thunk (lambda ()
                     (when (call-with-composable-continuation (lambda (k) (set! saved k) #f) t-kept)
                       (call-with-continuation-prompt (lambda () (list (raise-continuable 0)))
                         s-kept))))
         (k ((left-before in-thunk) (lambda (e) (list 'other e)))))
    (under 40
      (lambda ()
        (call-with-continuation-prompt (lambda () (list (k 'resumed))) t-kept (lambda (x) x))))
    (or-lost (lambda (e) (list 'outer e))
      (lambda ()
        (let* ((a (with-exception-handler to-u
                    (lambda ()
                      (list (call-with-continuation-prompt
                              (lambda () (lose-by 'go (lambda (x) x)) (list (saved #t)))
                              t-kept (lambda (x) x))))))
               (b (raise-continuable 2)))
          (list a b))))))

;; One kept so can have been installed further up than the frames that are left. A
;; wind thunk that has it keeps it to its end all the same, whatever returns
;; there.
(test-equal "…and a wind thunk that runs further down keeps it to its end"
  '((h 1) (h 2))
  (let ((seen #f))
    (define (far-up e)
      (if (eq? e 'go) (under 40 (lambda () (again-and-abort e))) (list 'h e)))
    (or-lost far-up
      (lambda ()
        (list (call/cc
          (lambda (k)
            (call-with-continuation-prompt (lambda () (list (raise-continuable 'go)))
              t-kept
              (lambda (x)
                (dynamic-wind list (lambda () (k x))
                  (lambda ()
                    (let* ((a (raise-continuable 1)) (b (raise-continuable 2)))
                      (set! seen (list a b))))))))))))
    seen))

;; The same where that continuation is a composable one, resumed later.
(test-equal "…in a composable continuation captured there" '((y (h 2)) (outer 3))
  (let ((saved #f))
    (or-lost again-and-abort
      (lambda ()
        (car (list
          (call-with-continuation-prompt
            (lambda ()
              (car (list
                (with-exception-handler again-and-abort
                  (lambda ()
                    (let* ((a (call-with-continuation-prompt
                                (lambda () (list (raise-continuable 'go))) t-kept
                                (lambda (x)
                                  (call-with-composable-continuation (lambda (k) (set! saved k))
                                    u-kept))))
                           (b (raise-continuable 2)))
                      (list a b)))))))
            u-kept)))))
    (or-lost (lambda (e) (list 'outer e))
      (lambda () (let* ((a (saved 'y)) (b (raise-continuable 3))) (list a b))))))

;; A handler that aborts with none of its own installed had no other to stand in
;; for it, and the raise after the prompt found the next one out. In the second
;; the prompt's handler leaves one through a continuation. While that one stayed
;; for good (#1200), it answered for the lost one.
(test-equal "an abort out of a handler leaves that handler installed" '((x (h 1)) (x (h 1)))
  (map
    (lambda (then)
      (or-lost (lambda (e) (list 'outer e))
        (lambda ()
          (car (list (with-exception-handler to-u
                       (lambda () (and-raise (lambda () (lose-by 'go then))))))))))
    (list (lambda (x) x)
          (lambda (x) (with-exception-handler to-u (lambda () (call/cc (lambda (k) (k x)))))))))

;; Until #922 the VM closed a handler by its frame's depth, and one kept as above
;; had the depth of another place, which could be the same one by chance. So these
;; try 17 depths, a register apart, and answer each different answer once. `f` runs under 17 frames, `k` of
;; them `wide`: that one holds `n` in a register during the call. (They call each
;; other with nothing between, since a tail call would keep the larger frame.)
(define (narrow k n f) (car (cons (if (= n 0) (f) ((if (< k n) narrow wide) k (- n 1) f)) n)))
(define (wide k n f) (cdr (cons n (if (= n 0) (f) ((if (< k n) narrow wide) k (- n 1) f)))))
(define (at-depth k f) (narrow k 16 f))

(define (at-each-depth answer)
  (let loop ((k 0) (seen '()))
    (if (> k 16)
        (reverse seen)
        (let ((a (answer k))) (loop (+ k 1) (if (member a seen) seen (cons a seen)))))))

(test-equal "a kept handler is not taken for a finished one: in the prompt's handler"
  '((x (h 1)))
  (at-each-depth
    (lambda (k)
      (or-lost again-and-abort
        (lambda ()
          (car (list
            (call-with-continuation-prompt
              (lambda () (at-depth 0 (lambda () (list (raise-continuable 'go)))))
              t-kept
              (lambda (x)
                (at-depth k
                  (lambda ()
                    (let* ((a (call/cc (lambda (q) (q x)))) (b (raise-continuable 1)))
                      (list a b)))))))))))))

;; `go`, raised by `site`, resumes a continuation whose inner before thunk
;; aborts. The continuation is made at each depth.
(define (resumed-from site)
  (let* ((k #f)
         (armed #f)
         (handler (lambda (e) (if (eq? e 'go) (k #f) (list 'h e))))
         (make (lambda ()
                 (with-exception-handler handler
                   (lambda ()
                     (list
                       (dynamic-wind (lambda () #f)
                         (lambda ()
                           (list
                             (dynamic-wind
                               (lambda () (if armed (abort-current-continuation t-kept 'x)))
                               (lambda () (call/cc (lambda (c) (set! k c))))
                               (lambda () #f))))
                         (lambda () #f))))))))
    (at-each-depth
      (lambda (d)
        (or-lost (lambda (e) (list 'outer e))
          (lambda ()
            (set! armed #f)
            (at-depth d make)
            (set! armed #t)
            (car (list (with-exception-handler handler (lambda () (at-depth 0 site)))))))))))

(test-equal "…where the abort lands" '((x (h 1)))
  (resumed-from
    (lambda ()
      (call-with-continuation-prompt (lambda () (list (raise-continuable 'go)))
        t-kept (lambda (x) (list x (raise-continuable 1)))))))

(test-equal "…after the prompt" '((x (h 2)))
  (resumed-from
    (lambda ()
      (let* ((a (call-with-continuation-prompt (lambda () (list (raise-continuable 'go)))
                  t-kept (lambda (x) (call/cc (lambda (k) (k x))))))
             (b (raise-continuable 2)))
        (list a b)))))

;; The issue's own program. It aborts twice, out of one handler: once to the
;; prompt inside its thunk and, from that prompt's handler, to the one outside.
;; Gauche's own prompts lose the handler as Patina's did. With a prompt that is a
;; `call/cc` whose continuation the abort invokes, which is all this program
;; needs (`ESCAPE_PROMPT_SHIM` in `control_flow_matrix.rs`), Gauche and chibi
;; 0.12 both answer as here, and so they do for the next two rows and the loop.
(test-equal "a handler that aborted answers a raise in the prompt's handler" '(outer second 2)
  (let* ((tag (make-continuation-prompt-tag 'p)) (calls 0))
    (define (inside raise)
      (call-with-continuation-prompt
        (lambda ()
          (with-exception-handler
            (lambda (e) (set! calls (+ calls 1)) (abort-current-continuation tag e))
            (lambda ()
              (call-with-continuation-prompt (lambda () (raise 'first))
                tag (lambda (v) (raise 'second))))))
        tag
        (lambda (v) (list 'outer v calls))))
    (let ((answer (inside raise)))
      (set! calls 0)
      (if (equal? answer (inside raise-continuable)) answer 'raise-continuable-differs))))

(test-equal "…and the one it had installed is gone" '((aborted x) (h c))
  (let ()
    (define (h e)
      (if (eq? e 'a)
          (with-exception-handler (lambda (e) (list 'own e))
            (lambda () (list (abort-current-continuation t-kept 'x))))
          (list 'h e)))
    (or-lost (lambda (e) (list 'outer e))
      (lambda ()
        (car (list (with-exception-handler h
                     (lambda ()
                       (let ((v (call-with-continuation-prompt
                                  (lambda () (list (raise-continuable 'a)))
                                  t-kept (lambda (x) (list 'aborted x)))))
                         (list v (raise-continuable 'c)))))))))))

(test-equal "…and the next one out is there when its thunk is over" '(x (top mid))
  (or-lost (lambda (e) (list 'top e))
    (lambda ()
      (let* ((a (with-exception-handler (lambda (e) (abort-current-continuation t-kept e))
                  (lambda ()
                    (call-with-continuation-prompt (lambda () (raise 'x)) t-kept (lambda (v) v)))))
             (b (raise-continuable 'mid)))
        (list a b)))))

;; The extent is captured under `h`, installed outside the prompt and inside it,
;; and resumed where `h` is installed nowhere. The after thunk that the abort runs
;; raises to the one inside, which aborts in its turn, and what is then in effect
;; is `g`.
(test-equal "an abort out of a resumed extent does not leave its handler" '((x (g 1)) (top 2))
  (let ((saved #f))
    (define (h e) (if (eq? e 'go) (abort-current-continuation t-kept 'x) (list 'h e)))
    (define (region)
      (dynamic-wind
        (lambda () #f)
        (lambda ()
          (call-with-composable-continuation (lambda (k) (if (not saved) (set! saved k))) t-kept)
          (abort-current-continuation t-kept 'left))
        (lambda () (raise-continuable 'go))))
    (with-exception-handler h
      (lambda ()
        (list (call-with-continuation-prompt
                (lambda () (list (with-exception-handler h (lambda () (list (region))))))
                t-kept (lambda (x) x)))))
    (under 5
      (lambda ()
        (or-lost (lambda (e) (list 'top e))
          (lambda ()
            (let* ((a (with-exception-handler (lambda (e) (list 'g e))
                        (lambda ()
                          (let* ((x (call-with-continuation-prompt (lambda () (list (saved 1)))
                                      t-kept (lambda (x) x)))
                                 (y (raise-continuable 1)))
                            (list x y)))))
                   (b (raise-continuable 2)))
              (list a b))))))))

;; A loop whose handler installs itself again and aborts. Each abort left one more
;; handler behind, and passed over all that were there (#922). (Gauche's own
;; prompts end it in a failed assertion.)
(test-equal "an abort leaves nothing behind: a loop of 1,000" 'done
  (letrec ((h (lambda (e)
                (with-exception-handler h (lambda () (abort-current-continuation t-kept 'x)))))
           (rounds (lambda (n)
                     (if (> n 0)
                         (with-exception-handler h
                           (lambda ()
                             (call-with-continuation-prompt (lambda () (list (raise-continuable 'go)))
                               t-kept (lambda (x) (rounds (- n 1))))))
                         'done))))
    (car (list (rounds 1000)))))

;; ─ The handlers of a wind thunk that a composable continuation brings along
;;
;; A `before` or `after` thunk is called in the dynamic environment of its
;; `dynamic-wind` call (R7RS 6.10). Of the handlers there, the continuation holds
;; those installed inside its prompt. What was outside is the invoke site's now.

;; Resumes, under `invoker`, an extent captured under `region` inside the prompt
;; and `outside` around it. Its thunks note what a raise in them is answered.
(define (resumed-thunks in-region leave)
  (let* ((saved #f) (armed #f) (log '())
         (thunk (lambda (which)
                  (lambda () (if armed (set! log (cons (raise-continuable which) log))))))
         (extent (lambda ()
                   (list (dynamic-wind (thunk 'before)
                           (lambda ()
                             (call-with-composable-continuation (lambda (k) (set! saved k)) u-kept)
                             (if armed (leave 'left)))
                           (thunk 'after))))))
    (or-lost (lambda (e) (list 'outside e))
      (lambda ()
        (list (call-with-continuation-prompt (lambda () (in-region extent)) u-kept))))
    (set! armed #t)
    (or-lost (lambda (e) (list 'invoker e))
      (lambda () (list (call-with-continuation-prompt (lambda () (saved #f)) t-kept list))))
    (reverse log)))

;; Gauche 0.9.15, with `reset` and `call/pc` for the prompt and the capture,
;; answers as here. The before thunk had the invoke site's until #1212.
(define (in-its-own-handler f)
  (list (with-exception-handler (lambda (e) (list 'region e)) f)))
(test-equal "a resumed extent's thunks raise to the handler inside the region"
  '(((region before) (region after)) ((region before) (region after)))
  (list (resumed-thunks in-its-own-handler (lambda (x) x))
        (resumed-thunks in-its-own-handler
          (lambda (x) (abort-current-continuation t-kept x)))))

;; With none there, the raise goes to the invoke site's handler, whether the after
;; thunk runs because the region returned or because an abort left it. In the
;; second it had the handler outside the capture's prompt, whose extent may be
;; over (#945 asked). Gauche answers `outside` for all four, its partial
;; continuations carrying every handler; by its source Racket answers as here.
(test-equal "…and with none there to the invoke site's"
  '(((invoker before) (invoker after)) ((invoker before) (invoker after)))
  (list (resumed-thunks (lambda (f) (f)) (lambda (x) x))
        (resumed-thunks (lambda (f) (f)) (lambda (x) (abort-current-continuation t-kept x)))))

;; A continuation captured in the before thunk has the extent still to enter, and
;; enters it where it is resumed. The tree-walker had made the extent's record at
;; the `dynamic-wind` call, and answered `outside` where an abort left it.
(define (captured-in-the-before-thunk leave)
  (let ((saved #f) (armed #f) (log '()))
    (define (region)
      (list (dynamic-wind
              (lambda ()
                (call-with-composable-continuation (lambda (k) (if (not saved) (set! saved k)))
                  u-kept))
              (lambda () (if armed (leave 'left)))
              (lambda () (if armed (set! log (cons (raise-continuable 'after) log)))))))
    (or-lost (lambda (e) (list 'outside e))
      (lambda () (list (call-with-continuation-prompt region u-kept))))
    (set! armed #t)
    (or-lost (lambda (e) (list 'invoker e))
      (lambda () (list (call-with-continuation-prompt (lambda () (saved #f)) t-kept list))))
    log))
(test-equal "…and so where the capture was made in the before thunk"
  '(((invoker after)) ((invoker after)))
  (list (captured-in-the-before-thunk (lambda (x) x))
        (captured-in-the-before-thunk (lambda (x) (abort-current-continuation t-kept x)))))

;; ─ A prompt inside an extent goes when the extent is left (issue #1273)
;;
;; An after thunk that a transfer runs could abort to a prompt made inside the
;; extent, and the body it had just left went on from there. The prompt is not in
;; the environment of the `dynamic-wind` call, and when the body returns by itself
;; it is gone. Gauche 0.9.15 and chibi 0.12 answer as here with the prompts of
;; `ESCAPE_PROMPT_SHIM`; with its own, Gauche ends the third in a failed
;; assertion.
(define (abort-from-the-after-thunk leave)
  (let ((inner (make-continuation-prompt-tag 'inner)) (left #f) (seen '()))
    (define (note x) (set! seen (cons x seen)) x)
    (let ((answer
            (guard (e ((error-object? e) 'no-prompt))
              (call-with-continuation-prompt
                (lambda ()
                  (call/cc
                    (lambda (k)
                      (dynamic-wind
                        (lambda () #f)
                        (lambda ()
                          (list 'body
                            (call-with-continuation-prompt (lambda () (leave k))
                              inner (lambda (v) (note (list 'in-inner v))))))
                        (lambda ()
                          (if (not left)
                              (begin (set! left #t) (abort-current-continuation inner 'second))))))))
                t-kept (lambda (v) (list 'landed v))))))
      (list answer seen))))

(test-equal "an after thunk cannot abort to a prompt inside its extent"
  '((no-prompt ()) (no-prompt ()) (no-prompt ()))
  (map abort-from-the-after-thunk
    (list (lambda (k) 'returned)
          (lambda (k) (abort-current-continuation t-kept 'first))
          (lambda (k) (k 'first)))))

;; The same in a resumed region, whose prompts are at another place in the invoke
;; site's stack: one outside the extent is still there, and one inside is not.
(test-equal "…in a resumed region either, where one outside it is found"
  '((site (in-outer again)) (at-the-site again))
  (map
    (lambda (which)
      (let ((outer (make-continuation-prompt-tag 'outer))
            (inner (make-continuation-prompt-tag 'inner))
            (saved #f) (armed #f))
        (call-with-continuation-prompt
          (lambda ()
            (call-with-continuation-prompt
              (lambda ()
                (list (dynamic-wind
                        (lambda () #f)
                        (lambda ()
                          (list (call-with-continuation-prompt
                                  (lambda ()
                                    (call-with-composable-continuation
                                      (lambda (k) (set! saved k)) u-kept)
                                    (if armed (abort-current-continuation t-kept 'first)))
                                  inner (lambda (v) (list 'in-the-extent v)))))
                        (lambda ()
                          (if armed
                              (begin (set! armed #f)
                                     (abort-current-continuation (if (eq? which 'outer) outer inner)
                                       'again)))))))
              outer (lambda (v) (list 'in-outer v))))
          u-kept)
        (set! armed #t)
        (call-with-continuation-prompt
          (lambda ()
            (call-with-continuation-prompt (lambda () (list 'site (saved #f)))
              inner (lambda (v) (list 'at-the-site v))))
          t-kept (lambda (v) (list 'landed v)))))
    '(outer inner)))

;; Nor in one captured in the before thunk, inside more prompts than there are
;; where it is resumed.
(test-equal "…nor where the capture was made in the before thunk" '(no-prompt ())
  (let ((inner (make-continuation-prompt-tag 'inner)) (saved #f) (armed #f) (seen '()))
    (define (region)
      (list (dynamic-wind
              (lambda ()
                (call-with-composable-continuation (lambda (k) (if (not saved) (set! saved k)))
                  u-kept))
              (lambda ()
                (if armed
                    (call-with-continuation-prompt
                      (lambda () (abort-current-continuation t-kept 'first))
                      inner (lambda (v) (set! seen (cons v seen)) v))))
              (lambda ()
                (if armed
                    (begin (set! armed #f) (abort-current-continuation inner 'again)))))))
    (define (inside n)
      (if (= n 0)
          (call-with-continuation-prompt region u-kept)
          (call-with-continuation-prompt (lambda () (list (inside (- n 1)))) t-kept list)))
    (inside 5)
    (set! armed #t)
    (let ((answer
            (guard (e ((error-object? e) 'no-prompt))
              (call-with-continuation-prompt (lambda () (list 'site (saved #f)))
                t-kept (lambda (v) (list 'landed v))))))
      (list answer seen))))

;; A before thunk is still at the place the jump comes from, as in Gauche: nothing
;; there has been left yet, and the place the jump goes to is not there yet.
(test-equal "a before thunk can abort to a prompt where the jump was made" '(site (landed x))
  (let* ((armed #f)
         (k (dynamic-wind
              (lambda () (if armed (abort-current-continuation t-kept 'x)))
              (lambda () (call/cc (lambda (k) k)))
              (lambda () #f))))
    (set! armed #t)
    (list 'site (call-with-continuation-prompt (lambda () (list (k 'resumed)))
                  t-kept (lambda (v) (list 'landed v))))))

;; ── VM defects found by the review of #175 (issues #176–#179) ──────────────
;;
;; Guile 3.0.11 backs the tree-walker's answer wherever it is cited.

;; A prompt does not outlive its body when a continuation captured inside the
;; body is re-entered — issue #176, fixed 2026-09-05.
;;
;; The body's value has been delivered twice, once normally and once through
;; the re-entered continuation, so no prompt is live when the abort runs and
;; `guard` catches it. The tree-walker and Guile 3.0.11 always answered this;
;; the VM died with `expected a procedure, got null`, aborting to a prompt
;; whose body had returned in an earlier top-level form.
;;
;; `(call/cc …)` is in **tail position** of the prompt body, which is what
;; made it reachable: the body's frame is popped before the capture, so the
;; prompt's `stack_depth` already equals `frames.len()` while the body is
;; still running. An abort at that moment must still find the prompt — the
;; tail-position row below, which **Guile 3.0.11 and Racket 9.3** both answer
;; (h x) — and the same depth reading holds once the body is finished. No
;; comparison of depths tells the two apart.
;;
;; So the prompt rides into the continuation's snapshot, and no later sweep
;; reaches it: the frames that would have crossed its depth are gone. The
;; arrival of a full continuation is the one moment the reading *is* exact —
;; the value is being delivered right then, so a prompt with no frame above
;; it has already delivered its own — and that is where the snapshot's
;; resolved prompts are dropped (`step_wind_jump`).
;;
;; Both spellings are asserted: the top-level-forms version from the issue,
;; which re-enters a continuation captured in one top-level form from a later
;; one, and the same sequence inside a single `let` body. The first fix tried
;; closed only the first — it truncated the prompt stack when a dispatch loop
;; returned, and inside one loop no loop returns between the re-entry and the
;; abort.

(define t-176 (make-continuation-prompt-tag 'p))
(define saved-176 #f)
(define n-176 0)
(define r-176 (call-with-continuation-prompt
                (lambda () (call/cc (lambda (c) (set! saved-176 c) 'first)))
                t-176 (lambda (v k) (list 'h v))))
(set! n-176 (+ n-176 1))
(if (= n-176 1) (saved-176 'second))

(test-equal "a prompt does not outlive a re-entered body: top-level forms"
  '(r second no-prompt)
  (list 'r r-176 (guard (e (#t 'no-prompt)) (abort-current-continuation t-176 'stale))))

(test-equal "a prompt does not outlive a re-entered body: one let body"
  '(r second no-prompt)
  (let ((saved #f) (n 0))
    (let ((r (call-with-continuation-prompt
               (lambda () (call/cc (lambda (c) (set! saved c) 'first)))
               t-176 (lambda (v k) (list 'h v)))))
      (set! n (+ n 1))
      (if (= n 1) (saved 'second))
      (list 'r r (guard (e (#t 'no-prompt)) (abort-current-continuation t-176 'stale))))))

;; The window the #176 fix must not close: a prompt whose body has
;; **tail-called** away is still the prompt an abort belongs to, even though
;; its `stack_depth` already equals `frames.len()`.
;;
;; Its own row rather than a second assertion in the one above, so that a
;; regression in either direction is reported on its own. **Guile 3.0.11 and
;; Racket 9.3** both answer (h x).
(test-equal "a tail-position prompt is still live" '(h x)
  (call-with-continuation-prompt
    (lambda () (call/cc (lambda (c) (abort-current-continuation t-176 'x))))
    t-176 (lambda (v . _) (list 'h v))))

;; A handler goes on arrival as a prompt does (issue #1200, fixed 2026-12-23;
;; `guard.scm` has the rows with no prompt). Here the two are over at once: the
;; prompt is the tail of the handler's thunk, and its body leaves through a
;; continuation captured in its own tail. The VM kept the handler, `inner`;
;; Gauche 0.9.15, with `reset` for the prompt, answers as here.
(test-equal "a handler does not outlive a prompt that ends its thunk" '(1 outer)
  (with-exception-handler (lambda (e) 'outer)
    (lambda ()
      (let ((v (with-exception-handler (lambda (e) 'inner)
                 (lambda ()
                   (call-with-continuation-prompt
                     (lambda () (call/cc (lambda (k) (k 1)))) t-176)))))
        (list v (raise-continuable 'x))))))

;; Nor one whose body is left by an abort: the prompt's handler is then the end
;; of the thunk, and leaves through a continuation captured in its own tail.
;; Gauche, with the procedures from `(gauche base)`, answers as here.
(test-equal "…nor one that was aborted to" '(1 outer)
  (with-exception-handler (lambda (e) 'outer)
    (lambda ()
      (let ((v (with-exception-handler (lambda (e) 'inner)
                 (lambda ()
                   (call-with-continuation-prompt
                     (lambda () (abort-current-continuation t-176 1))
                     t-176 (lambda (x) (call/cc (lambda (k) (k x)))))))))
        (list v (raise-continuable 'x))))))

;; Nor where the thunk ends in a composable continuation that brought the prompt
;; along.
(test-equal "…also where that prompt was brought along" '(1 outer)
  (let ((saved #f))
    (call-with-continuation-prompt
      (lambda ()
        (call-with-continuation-prompt
          (lambda ()
            (if (call-with-composable-continuation (lambda (k) (set! saved k) #f))
                (abort-current-continuation t-176 1)))
          t-176 (lambda (x) (call/cc (lambda (k) (k x)))))))
    (with-exception-handler (lambda (e) 'outer)
      (lambda ()
        (let ((v (with-exception-handler (lambda (e) 'inner) (lambda () (saved #t)))))
          (list v (raise-continuable 'x)))))))

;; An abort out of a Rust primitive's callback reaches its prompt — issue
;; #177, fixed 2026-09-05.
;;
;; `force` ran its thunk through `ApplyContext::apply_proc` until #476, a
;; re-entry boundary with a nested dispatch loop under it. An abort there is
;; not a return: it cuts every stack back to its prompt and pushes one stub
;; frame that has yet to run, so the primitive must be abandoned rather than
;; handed a value.
;;
;; The **tail** spelling is the one that broke. The tail call pops the prompt
;; body's frame before `force` runs, so the abort's landing sits at exactly
;; the depth a callback returning normally would leave — and every check on
;; the way out was a frame-depth comparison. `force` cached the abort's value
;; as its thunk's result and ran on, over the registers the landing was about
;; to use: `expected a procedure, got object`. The non-tail spelling leaves a
;; frame behind and always worked, which is what made the depth reading look
;; sufficient.

(define t-177 (make-continuation-prompt-tag 'p))

(test-equal "an abort out of a promise's thunk reaches its prompt: tail" '(h a1)
  (call-with-continuation-prompt
    (lambda () (force (delay (abort-current-continuation t-177 'a1))))
    t-177 (lambda (v . _) (list 'h v))))

(test-equal "an abort out of a promise's thunk reaches its prompt: non-tail" '(h a3)
  (call-with-continuation-prompt
    (lambda () (list 'y (force (delay (abort-current-continuation t-177 'a3)))))
    t-177 (lambda (v . _) (list 'h v))))

;; `force` is not that primitive on the VM since #476: a delayed promise's
;; thunk runs in a stub frame of the machine (`force_stub`), so the two rows
;; above test the abort's landing through that frame. The boundary they were
;; written for is still there under a Rust primitive's callback, so the same
;; two shapes again through `member`'s:
(test-equal "an abort out of a Rust primitive's callback reaches its prompt: tail" '(h a1)
  (call-with-continuation-prompt
    (lambda () (prim-member 1 '(1) (lambda (a b) (abort-current-continuation t-177 'a1))))
    t-177 (lambda (v . _) (list 'h v))))

(test-equal "an abort out of a Rust primitive's callback reaches its prompt: non-tail" '(h a3)
  (call-with-continuation-prompt
    (lambda ()
      (list 'y (prim-member 1 '(1) (lambda (a b) (abort-current-continuation t-177 'a3)))))
    t-177 (lambda (v . _) (list 'h v))))

;; An abort out of a callback reached through a *nested trampoline* — the
;; one a Rust primitive's callback runs on, on the tree-walker — finds its
;; prompt. Both backends since 2026-09-10; the VM since #177. The
;; tree-walker's callback trampoline used to start with every stack empty,
;; so the abort searched a prompt stack holding none of the caller's prompts
;; and raised "no matching prompt tag", which the wrapper `guard` then
;; caught: (caught #t). The callback now runs under the caller's stacks, and
;; the landing belongs to the prompt's own trampoline, so the abort unwinds
;; through `assoc` to it (`cps_eval/prompts.rs`).
;;
;; `force` is not the probe here: the tree-walker routes it through the CPS
;; evaluator rather than the trampoline, so it answered (h a1) throughout. A
;; comparator passed to `assoc` does go through the trampoline.
(test-equal "an abort out of a nested trampoline callback reaches its prompt" '(h x)
  (guard (e (#t (list 'caught (error-object? e))))
    (call-with-continuation-prompt
      (lambda () (prim-assoc 1 '((1 . a)) (lambda (a b) (abort-current-continuation t-177 'x))))
      t-177 (lambda (v . _) (list 'h v)))))

;; A composable continuation captured from inside an exception handler
;; carries the handler with it — issue #178, fixed 2026-09-05.
;;
;; Resuming `k` returns from the handler. R7RS 6.11 then reinstalls the
;; handler after a continuable raise, so the second `raise-continuable` must
;; reach it; and raises a secondary exception after a non-continuable one.
;; The VM did neither: both were Rust after a nested dispatch loop, which the
;; resumed frames returned straight past. Guile 3.0.11 answers as both
;; backends now do.

(define t-178 (make-continuation-prompt-tag 'p))

(test-equal "a composable continuation captured inside a handler carries it: continuable"
  '(h (body resumed (handled-again rc2)))
  (guard (e (#t (list 'caught e)))
    (call-with-continuation-prompt
      (lambda ()
        (with-exception-handler
          (lambda (e) (if (eq? e 'rc)
                          (abort/k t-178 (list 'aborted e))
                          (list 'handled-again e)))
          (lambda () (list 'body (raise-continuable 'rc) (raise-continuable 'rc2)))))
      t-178 (lambda (v k) (list 'h (k 'resumed))))))

(test-equal "a composable continuation captured inside a handler carries it: non-continuable"
  '(caught #t)
  (guard (e (#t (list 'caught (error-object? e))))
    (call-with-continuation-prompt
      (lambda ()
        (with-exception-handler
          (lambda (e) (abort/k t-178 (list 'aborted e)))
          (lambda () (list 'body (raise 'nc)))))
      t-178 (lambda (v k) (list 'h (k 'resumed))))))

;; A prompt is closed by *identity*, not by taking the top of the stack, and
;; a dispatch loop closes the prompts it did not open.
;;
;; Both are crashes the review of #179 found, and both need a body that
;; finishes **without a frame** — the case that made
;; `call-with-continuation-prompt` close its own prompt at all.
;;
;; The first: such a body can still re-enter the VM and leave a prompt above
;; this call's. `pop()` then took *that* one, leaving this call's live for the
;; next abort to land on — `expected a procedure, got null`, reading a handler
;; out of a frame that had been cut away. `truncate(prompt_idx)` closes the
;; frame this call pushed and anything the body stranded on top of it.
;;
;; The second is older and independent of the body: a prompt opened inside a
;; nested dispatch loop outlives it, because the sweep at a loop's own exit
;; depth deliberately pops nothing. The handler half of that backstop has
;; always been there; the prompt half was not, and a parameter converter that
;; opens a prompt is enough to reach it with no prompt body in sight.

(define t-179 (make-continuation-prompt-tag 'p))
(define t-179b (make-continuation-prompt-tag 'q))

;; The body is the primitive `assoc`, whose comparator opens a prompt of its
;; own — so when `assoc` returns, the stack top is not this call's.
(test-equal "a no-frame body closes this call's prompt and no other" '((2 b) no-prompt)
  (let ()
    (define (cmp a b)
      (call-with-continuation-prompt (lambda () (equal? a b)) t-179b (lambda (v k) 'h2)))
    (let ((r (call-with-continuation-prompt prim-assoc t-179 (lambda (v k) (list 'H v))
                                            2 '((1 a) (2 b)) cmp)))
      (list r (guard (e (#t 'no-prompt)) (abort-current-continuation t-179 'stale))))))

;; No prompt body at all: a parameter converter opens one inside the nested
;; loop its call runs on, and the loop must close it on the way out.
(test-equal "a prompt opened by a parameter converter is closed by the loop that ran it"
  '(420 no-prompt)
  (let ((q (make-parameter 1
             (lambda (v) (call-with-continuation-prompt (lambda () (* v 10)) t-179b
                                                        (lambda (a k) 'h2))))))
    (q 42)
    (list (q) (guard (e (#t 'no-prompt)) (abort-current-continuation t-179b 'stale)))))

;; The prompts a composable continuation carries are re-established on
;; whatever run invokes it. Both prompts here are pushed *inside* a
;; callback; the abort to the outer one hands its handler `kk`, whose region
;; still holds the inner prompt; `kk` is invoked after `member` has
;; returned, and the abort inside the resumed region must find that inner
;; prompt on the *current* run. The first cut of the tree-walker fix copied
;; the capture-site trampoline onto the relocated frame and refused the
;; abort as belonging to a run that had ended.
(define t-reloc-outer (make-continuation-prompt-tag 'reloc-outer))
(define t-reloc-inner (make-continuation-prompt-tag 'reloc-inner))
(test-equal "a carried prompt is re-established on the invoking run"
  '((1) (inner (resumed-with 42)))
  (let ((kk #f))
    (let ((first (prim-member 1 '(1) (lambda (a b)
                   (call-with-continuation-prompt
                     (lambda ()
                       (call-with-continuation-prompt
                         (lambda ()
                           (+ 100 (let ((v (abort/k t-reloc-outer 'up)))
                                    (abort-current-continuation t-reloc-inner
                                                                (list 'resumed-with v)))))
                         t-reloc-inner (lambda (v . _) (list 'inner v))))
                     t-reloc-outer (lambda (v k) (set! kk k) v))))))
      (list first (kk 42)))))

;; …unless its body is over once the value is in: captured in tail position
;; of the inner prompt's body, the region holds the prompt and nothing left to
;; run under it, so an abort to that tag goes to the invoker's prompt. The VM
;; re-established it for good and landed the abort there, which panicked: the
;; composable half of #176 (issue #1210, fixed with #1200).
(test-equal "a carried prompt whose body the value finishes is not live" '(enclosing x)
  (let* ((outer (make-continuation-prompt-tag 'outer))
         (inner (make-continuation-prompt-tag 'inner))
         (saved #f)
         (resumed? #f)
         (body (lambda ()
                 (let ((v (call-with-continuation-prompt
                            (lambda ()
                              (call-with-composable-continuation (lambda (k) (set! saved k) 1) outer))
                            inner (lambda (x) (list 'stale x)))))
                   (list v (if resumed? (abort-current-continuation inner 'x) 'first)))))
         (first (call-with-continuation-prompt (lambda () (list (body))) outer)))
    (set! resumed? #t)
    (call-with-continuation-prompt
      (lambda () (list (saved 9))) inner (lambda (x) (list 'enclosing x)))))

;; The prompt body may be a primitive or a parameter object — issue #179,
;; fixed 2026-09-05.
;;
;; **Racket 9.3 and Guile 3.0.11** both take those, and so did the
;; tree-walker; the VM called the body through `call_closure`, which accepts
;; a compiled closure and nothing else. It goes through `call_any` now, the
;; same dispatcher that already served the prompt's *handler*.
;;
;; What the change costs is the one thing worth remembering here: a primitive
;; or a parameter object finishes without a frame, so no `Return` comes to
;; carry the prompt off by depth, and `call-with-continuation-prompt` closes
;; its own prompt in that case.

(test-equal "the prompt body may be a parameter object" 7
  (call-with-continuation-prompt (make-parameter 7)))

(test-equal "the prompt body may be a primitive, given the arguments after the handler" 6
  (call-with-continuation-prompt + t-179 (lambda (v k) v) 1 2 3))

;; …and the prompt does not outlive such a body: nothing is left for a later
;; abort to find, which is the half a depth sweep cannot do here.
(test-equal "and the prompt does not outlive a frameless body" '(9 no-prompt)
  (let* ((r (call-with-continuation-prompt (make-parameter 9) t-179 (lambda (v k) 'h)))
         (after (guard (e (#t 'no-prompt)) (abort-current-continuation t-179 'stale))))
    (list r after)))

;; A closure body still reaches its handler through an abort, which is the
;; path that does get a frame.
(test-equal "a closure body still reaches its handler through an abort" '(h ab)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation t-179 'ab)) t-179 (lambda (v . _) (list 'h v))))

;; A VM-intercepted **control** primitive as the prompt body — issue #186,
;; closed 2026-09-05.
;;
;;   (call-with-continuation-prompt apply t (lambda (v k) 'h) + '(1 2 3))
;;   tree-walker => 6
;;   VM          => Undefined variable: patina.internal.control/apply
;;
;; Not introduced by #179 and not its to fix: `call_any` probed primitive →
;; parameter → continuation → closure, and a control primitive is claimed by
;; name *before* any of that, so it matched nothing and fell through to a
;; registry lookup that missed. Every caller of that dispatcher had the same
;; hole — `call-with-values`' consumer already did, and #179 made the prompt
;; *body* a second. `call_any` holds no probe of its own now; it is
;; `call_value` plus a frame-depth test, so a callee is callable here exactly
;; when it is callable from a `Call` instruction. The sibling rows are
;; `callability.scm`'s "apply as call-with-values' consumer" rows.

(define t-186 (make-continuation-prompt-tag 'p))

;; `apply`, whose callee needs a frame the prompt must not close early.
(test-equal "a control primitive can be the prompt body: apply" 6
  (call-with-continuation-prompt apply t-186 (lambda (v k) 'h) + '(1 2 3)))

;; `dynamic-wind`, which pushes a stub frame of the VM's own.
(test-equal "a control primitive can be the prompt body: dynamic-wind" 2
  (call-with-continuation-prompt dynamic-wind t-186 (lambda (v k) 'h)
    (lambda () 1) (lambda () 2) (lambda () 3)))

;; `values`, which needs no frame at all — the case that makes
;; `call-with-continuation-prompt` close its own prompt.
(test-equal "a control primitive can be the prompt body: values" 5
  (call-with-continuation-prompt values t-186 (lambda (v k) 'h) 5))

;; …and that prompt is gone: nothing is left for a later abort to land on.
(test-equal "and the prompt a frameless control primitive ran under is gone"
  '(5 no-prompt)
  (let* ((r (call-with-continuation-prompt values t-186 (lambda (v k) 'h) 5))
         (after (guard (e (#t 'no-prompt)) (abort-current-continuation t-186 'stale))))
    (list r after)))

;; A body that aborts to the prompt this very call pushed.
(test-equal "a control primitive can be the prompt body: abort-current-continuation itself"
  '(h ab)
  (call-with-continuation-prompt abort-current-continuation t-186
    (lambda (v . _) (list 'h v)) t-186 'ab))

;; #469 — a primitive body whose callback escapes through a full continuation
;; captured outside the prompt. In tail position the calling frame is popped
;; before the prompt is pushed, so the primitive runs at exactly the depth the
;; continuation restores to, and the VM took the escape for the callback
;; returning: `member` carried on to `(1 2 3)`. The arrival is told by the
;; continuation now — captured outside the primitive's re-entry boundary, so
;; it leaves it — not by the depth. The tree-walker always answered `x`;
;; chibi has no prompts, and Gauche's are not this API (see the register).
(test-equal "a primitive prompt body's callback escaping, in tail position" 'x
  (call/cc (lambda (k)
    (call-with-continuation-prompt prim-member t-186 (lambda (v) v)
      2 '(1 2 3) (lambda (a b) (k 'x))))))

(test-equal "…and not in tail position" 'x
  (call/cc (lambda (k)
    (list (call-with-continuation-prompt prim-member t-186 (lambda (v) v)
            2 '(1 2 3) (lambda (a b) (k 'x)))))))

;; Such a body has no frame, so the prompt, and a handler whose thunk the
;; prompt ends, sit at the depth its callbacks return to, and both are live
;; until the *primitive* returns. A callback that returns through its own
;; continuation, captured in its tail, arrives at that depth: what an arrival
;; closes (#176, #1200) must not reach them. The first comparison does that,
;; and the second asks. The VM had closed the prompt since #176; the handler's
;; row holds the fix for #1200 off it.
(define (compare-after-own-return ask)
  (lambda (a b) (if (= b 1) (call/cc (lambda (k) (k #f))) (ask))))

(test-equal "the prompt a primitive runs under outlives a callback's own return" '(2)
  (call-with-continuation-prompt prim-member t-186 (lambda (v) v)
    0 '(1 2) (compare-after-own-return
               (lambda () (call-with-composable-continuation (lambda (k) #t) t-186)))))

(test-equal "…and so does the handler around it" '(2)
  (with-exception-handler (lambda (e) 'outer)
    (lambda ()
      (with-exception-handler (lambda (e) 'inner)
        (lambda ()
          (call-with-continuation-prompt prim-member t-186 (lambda (v) v)
            0 '(1 2) (compare-after-own-return
                       (lambda () (eq? 'inner (raise-continuable 'x))))))))))

;; What such a callback opened itself does close with it: the prompt whose
;; body leaves by the callback's continuation is over when the second
;; comparison aborts, which goes to the prompt outside.
(test-equal "a prompt a callback opened goes when it returns through its own continuation"
  '(enclosing x)
  (call-with-continuation-prompt
    (lambda ()
      (list (prim-member 0 '(1 2)
              (lambda (a b)
                (if (= b 1)
                    (call-with-continuation-prompt
                      (lambda () (call/cc (lambda (k) (k #f)))) t-186 (lambda (x) (list 'stale x)))
                    (abort-current-continuation t-186 'x))))))
    t-186 (lambda (x) (list 'enclosing x))))

;; A callback that leaves for a continuation captured outside the primitive
;; has not returned, and the prompt it finds there is live. The turns give the
;; jump the depth the callback would have returned to; the row for handlers in
;; `cps-features.scm` says how.
(test-equal "…but not the prompt of a continuation it leaves the primitive for"
  '(0 1 (aborted x))
  (let ((saved #f) (turn 0) (out '()))
    (define (g)
      (let ((v (if (= turn 2)
                   (prim-member 0 '(1) (lambda (a b) (saved 'again)))
                   (call/cc (lambda (k) (if (= turn 1) (set! saved k)) turn)))))
        (if (eq? v 'again) (abort-current-continuation t-186 'x) v)))
    (define (body) (car (list (g) 1 2 3 4 5 6 7)))
    (define (prompted f)
      (call-with-continuation-prompt f t-186 (lambda (x) (list 'aborted x))))
    (define (plain f) (f))
    (define (go)
      (let ((r ((if (= turn 1) prompted plain) body)))
        (set! out (cons r out))
        (set! turn (+ turn 1))
        (if (< turn 3) (go) (reverse out))))
    (call-with-continuation-prompt (lambda () (car (list (go))))
      t-186 (lambda (x) (list 'outer x)))))

;; ── guard, resumed through a composable continuation ───────────────────────
;;
;; `lib/scheme/base/exceptions.scm` defines `guard` by R7RS 7.3's expansion,
;; which captures `guard-k` — a *full* continuation — when the `guard` is
;; entered, and leaves through it. If a composable continuation captured the
;; guard's body and is resumed from somewhere else, a jump to `guard-k` goes
;; back to the *original* context rather than returning to the invoker.
;; Racket 9.3 (`with-handlers`) and Guile 3.0.11 (`--r7rs`'s `guard`) both
;; return to the invoker, for both rows below.
;;
;; Each row keeps the whole scenario inside its own expression, and resumes
;; `kk` at most once: a wrong jump then re-runs the row's own `let` and
;; delivers a wrong value to the row, instead of re-running an earlier
;; top-level form and taking the row with it.

(define t-guard (make-continuation-prompt-tag 'guard))

;; The success path. R7RS 7.3's reference line jumps to `guard-k` here as
;; well; ours returns, and this row is why. With the reference line — tried
;; and measured 2026-09-11 — both backends answered `((r x))`, the resumed
;; `(list 1 _)` lost to a jump back to the first evaluation.
(test-equal "a composable continuation resumed through a successful guard returns to its invoker"
  '((r x) (resumed (1 10)))
  (let ((kk #f) (log '()))
    (let ((r (call-with-continuation-prompt
               (lambda () (list 1 (guard (e (#t 'caught))
                                    (abort/k t-guard 'x)
                                    10)))
               t-guard (lambda (v k) (set! kk k) v))))
      (set! log (cons (list 'r r) log))
      (if (= (length log) 1)
          (set! log (cons (list 'resumed (kk 'resumed)) log)))
      (reverse log))))

;; The raise path, where the call/cc expansion has no alternative: a clause's
;; result goes out through `guard-k` whichever way the body left. Both
;; backends answer `((r x) (r (1 caught)))` — the resumed computation's
;; value arrives at the *first* evaluation's `r`, and the resume never
;; returns. An expected failure on both backends, so it announces itself
;; when a prompt-based `guard` lands (Track L §6).
(cond-expand (patina (test-expect-fail 1)) (else))
(test-equal "a composable continuation resumed through a guard whose body raises returns to its invoker"
  '((r x) (resumed (1 caught)))
  (let ((kk #f) (log '()))
    (let ((r (call-with-continuation-prompt
               (lambda () (list 1 (guard (e (#t 'caught))
                                    (abort/k t-guard 'x)
                                    (raise 'boom))))
               t-guard (lambda (v k) (set! kk k) v))))
      (set! log (cons (list 'r r) log))
      (if (= (length log) 1)
          (set! log (cons (list 'resumed (kk 'resumed)) log)))
      (reverse log))))

;; #190: even an empty composable continuation is a legal handler thunk.
;; It finishes without a frame on the VM, so its handler must close before
;; the next raise in this same expression. A nonempty capture exercises the
;; path that appends frames instead. Both must preserve the caller's handler.
;; Guile 3.0.11 agrees on both rows (same body, tagged-prompt API shim).
(for-each
  (lambda (tail?)
    (test-equal "composable continuation as exception-handler thunk" '(outer boom)
      (let ((tag (make-continuation-prompt-tag 'handler-thunk)) (saved #f))
        (call-with-continuation-prompt
          (lambda ()
            (if tail?
                (abort/k tag 'capture)
                (begin (abort/k tag 'capture) 7)))
          tag (lambda (v k) (set! saved k)))
        (with-exception-handler (lambda (e) (list 'outer e))
          (lambda ()
            (with-exception-handler (lambda (e) (list 'leaked e)) saved)
            (raise-continuable 'boom))))))
  '(#t #f))

;; ── call-with-composable-continuation (#1029) ─────────────────────────────
;;
;; `(call-with-composable-continuation proc [tag])` captures the continuation
;; up to the innermost prompt of `tag` — the default tag when none is given —
;; without aborting, and calls `proc` with it. Every expected answer here is
;; the one Racket 9's reference documents
;; (https://docs.racket-lang.org/reference/cont.html); both backends give it.

(define t-ccc (make-continuation-prompt-tag 'composable-capture))

;; Racket 9's reference: the capture does not abort, so `proc`'s value returns
;; to the capture point.
(test-equal "call-with-composable-continuation captures without aborting" 11
  (call-with-continuation-prompt
    (lambda () (+ 1 (call-with-composable-continuation (lambda (k) 10) t-ccc)))
    t-ccc (lambda (v . _) (list 'handler v))))

;; Racket 9's reference: applying a composable continuation extends the
;; caller's continuation with the captured one, so `(k 7)` returns `(* 2 7)`
;; to the `+`.
(test-equal "a captured k composes with its caller" '(2 114)
  (let ((k* #f))
    (let ((r (call-with-continuation-prompt
               (lambda ()
                 (* 2 (call-with-composable-continuation (lambda (k) (set! k* k) 1) t-ccc)))
               t-ccc (lambda (v . _) (list 'handler v)))))
      (list r (+ 100 (k* 7))))))

;; Racket 9's reference: the tag defaults to the default prompt tag, which a
;; prompt installed without one uses; and `k` applied inside its own prompt
;; runs the captured `(list 'a _)` and returns to the capture point.
(test-equal "the tag defaults to the default tag, and k applies inside its prompt"
  '(a (a b))
  (call-with-continuation-prompt
    (lambda () (list 'a (call-with-composable-continuation (lambda (k) (k 'b)))))))

;; Racket 9's reference: a capture in tail position of the prompt body has
;; nothing between it and the prompt, so `k` is the identity.
(test-equal "a capture in tail position of the prompt body is the identity" 5
  (let ((k* #f))
    (call-with-continuation-prompt
      (lambda () (call-with-composable-continuation (lambda (k) (set! k* k) 'cap) t-ccc))
      t-ccc (lambda (v . _) 'handler))
    (k* 5)))

;; Racket 9's reference: with no prompt of the tag in the continuation, the
;; capture raises an exception, which a program can catch.
(test-equal "call-with-composable-continuation with no matching prompt is catchable" 'caught
  (guard (e (#t 'caught))
    (call-with-composable-continuation (lambda (k) 'not-reached) t-ccc)))

;; Racket 9's reference: the capture is not a jump, so it leaves no
;; `dynamic-wind` extent; before and after each run once, around the body.
(test-equal "the capture does not leave a dynamic-wind extent"
  '((got v) (before after))
  (let ((log '()))
    (let* ((r (call-with-continuation-prompt
                (lambda ()
                  (dynamic-wind
                    (lambda () (set! log (cons 'before log)))
                    (lambda () (list 'got (call-with-composable-continuation (lambda (k) 'v) t-ccc)))
                    (lambda () (set! log (cons 'after log)))))
                t-ccc (lambda (v . _) 'handler)))
           (l (reverse log)))
      (list r l))))

;; Racket 9's reference: applying `k` re-enters the `dynamic-wind` extents it
;; captured, so before and after run again around the invocation.
(test-equal "invoking a captured k re-enters the extents it captured"
  '((got first) (got second) (before after invoke before after))
  (let ((log '()) (k* #f))
    (let* ((r (call-with-continuation-prompt
                (lambda ()
                  (dynamic-wind
                    (lambda () (set! log (cons 'before log)))
                    (lambda ()
                      (list 'got (call-with-composable-continuation
                                   (lambda (k) (set! k* k) 'first) t-ccc)))
                    (lambda () (set! log (cons 'after log)))))
                t-ccc (lambda (v . _) 'handler)))
           (r2 (begin (set! log (cons 'invoke log)) (k* 'second)))
           (l (reverse log)))
      (list r r2 l))))

;; Racket 9's reference: exception handlers are part of the continuation (as
;; continuation marks there), so one installed inside the captured region is
;; part of `k`, and a raise inside the resumed region reaches it rather than
;; the handler around the invocation.
(test-equal "an exception handler inside the captured region is part of k"
  '(first (INNER boom))
  (let ((k* #f))
    (let* ((r (call-with-continuation-prompt
                (lambda ()
                  (with-exception-handler
                    (lambda (e) (list 'INNER e))
                    (lambda ()
                      (let ((v (call-with-composable-continuation
                                 (lambda (k) (set! k* k) #f) t-ccc)))
                        (if v (raise-continuable v) 'first)))))
                t-ccc (lambda (v . _) 'handler)))
           (r2 (with-exception-handler (lambda (e) (list 'OUTER e))
                 (lambda () (k* 'boom)))))
      (list r r2))))

;; Racket 9's reference: the second argument must be a prompt tag; anything
;; else is a contract error, which a program can catch.
(test-equal "call-with-composable-continuation's tag must be a prompt tag" 'caught
  (guard (e (#t 'caught))
    (call-with-continuation-prompt
      (lambda () (call-with-composable-continuation (lambda (k) 'not-reached) 'not-a-tag))
      t-ccc (lambda (v . _) 'handler))))

;; ── The handler protocol (#1029) ──────────────────────────────────────────
;;
;; A handler receives the abort's values and nothing else, and a prompt
;; installed with no handler, or `#f`, has the default handler: it takes one
;; thunk and calls it under a prompt of the same tag whose handler is the
;; default again. Every expected answer is the one Racket 9's reference
;; documents (https://docs.racket-lang.org/reference/cont.html), which SRFI
;; 226 specifies too, and Gauche 0.9.15 gives each of them with its prompt
;; procedures imported from `(gauche base)` (measured 2026-12-06; see this
;; file's row in `DIVERGENCES.tsv`). Until #1029 both backends called a handler as
;; `(handler value k)` with the first value only, and had no default handler:
;; nine of these eleven rows failed on both, measured on the stage-4 exit
;; build (2026-12-06). The two arity rows passed there by accident: applying
;; `#f`, or a one-argument handler to a value and a continuation, failed once
;; the extents were left too.

(define t-hp (make-continuation-prompt-tag 'handler-protocol))

(test-equal "a handler of one argument receives the abort's value" '(handled 42)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation t-hp 42))
    t-hp (lambda (v) (list 'handled v))))

(test-equal "every abort value goes to the handler" '(1 2 3)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation t-hp 1 2 3))
    t-hp (lambda (a b c) (list a b c))))

(test-equal "an abort with no value calls the handler with none" '(none)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation t-hp))
    t-hp (lambda args (cons 'none args))))

(test-equal "a prompt with no handler calls the abort's thunk" 7
  (call-with-continuation-prompt
    (lambda () (+ 1 (abort-current-continuation t-hp (lambda () 7))))
    t-hp))

(test-equal "a #f handler is the default handler" 7
  (call-with-continuation-prompt
    (lambda () (+ 1 (abort-current-continuation t-hp (lambda () 7))))
    t-hp #f))

;; With no tag either: the default tag's prompt, and its default handler.
(test-equal "the default tag's prompt with no handler calls the thunk" 10
  (call-with-continuation-prompt
    (lambda ()
      (+ 1 (abort-current-continuation (default-continuation-prompt-tag)
                                       (lambda () 10))))))

;; Racket's default handler calls the thunk under
;; `(call-with-continuation-prompt thunk tag #f)`: the thunk can abort to the
;; same tag again, and the default handler takes that abort too.
(test-equal "the default handler's thunk runs under a prompt of the same tag" '(again 1)
  (let ((n 0))
    (call-with-continuation-prompt
      (lambda ()
        (abort-current-continuation t-hp
          (lambda ()
            (set! n (+ n 1))
            (abort-current-continuation t-hp (lambda () (list 'again n))))))
      t-hp)))

;; The default handler takes one thunk, so an abort with another count fails
;; on its arity: where the handler runs, once the abort has left every extent
;; — the after thunk has run — and as an error a program can catch.
(test-equal "the default handler given two values fails once the extents are left"
  '(caught (after))
  (let ((log '()))
    (guard (e ((error-object? e) (list 'caught (reverse log))))
      (call-with-continuation-prompt
        (lambda ()
          (dynamic-wind
            (lambda () #f)
            (lambda () (abort-current-continuation t-hp 1 2))
            (lambda () (set! log (cons 'after log)))))
        t-hp))))

;; Two values go to the handler as they are, by a call of their own on the
;; VM (#1029), so a handler of another arity fails there: once the extents are
;; left, as an error a program can catch, as the default handler's does.
(test-equal "a handler of one argument given two values fails once the extents are left"
  '(caught (after))
  (let ((log '()))
    (guard (e ((error-object? e) (list 'caught (reverse log))))
      (call-with-continuation-prompt
        (lambda ()
          (dynamic-wind
            (lambda () #f)
            (lambda () (abort-current-continuation t-hp 1 2))
            (lambda () (set! log (cons 'after log)))))
        t-hp (lambda (v) v)))))

(test-equal "a handler receives no continuation it was not given" '(v)
  (call-with-continuation-prompt
    (lambda () (abort-current-continuation t-hp 'v))
    t-hp (lambda args args)))

;; The values reach the handler under the prompt's own dynamic environment,
;; after the after thunks of the extents the abort left.
(test-equal "several values reach the handler after the after thunk" '(a b (out))
  (let ((log '()))
    (call-with-continuation-prompt
      (lambda ()
        (dynamic-wind
          (lambda () #f)
          (lambda () (abort-current-continuation t-hp 'a 'b))
          (lambda () (set! log (cons 'out log)))))
      t-hp (lambda (x y) (list x y log)))))

(test-end)
